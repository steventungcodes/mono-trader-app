pub mod admin;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

// The __Host- prefix makes browsers require Secure, Path=/ and no Domain, so
// sibling subdomains cannot overwrite the cookie.
const COOKIE_NAME: &str = "__Host-session";
const SESSION_SECS: i64 = 24 * 60 * 60;
const MAX_PASSWORD_CHARS: usize = 128;

use crate::{
    bot::{self, Bot},
    remote::Remote,
    trading::Trading,
};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

struct Inner {
    db: Mutex<Connection>,
    limits: Mutex<HashMap<String, (Instant, u32)>>,
    // Each Argon2 hash uses about 19 MiB, so cap how many run at once.
    hashing: Semaphore,
    dummy_hash: String,
    bot: Bot,
    remote: Remote,
    trading: Trading,
}

impl AppState {
    pub fn new(conn: Connection, env_file: PathBuf, remote: Remote) -> Result<Self, BoxError> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS users (
                 id INTEGER PRIMARY KEY,
                 username TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 password_hash TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             ) STRICT;
             CREATE TABLE IF NOT EXISTS sessions (
                 token_hash BLOB PRIMARY KEY,
                 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                 expires_at INTEGER NOT NULL
             ) STRICT;",
        )?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE users ADD COLUMN is_admin INTEGER NOT NULL DEFAULT 0
                     CHECK (is_admin IN (0, 1));
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        if version < 2 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE roles (
                     id INTEGER PRIMARY KEY,
                     name TEXT NOT NULL UNIQUE COLLATE NOCASE
                 ) STRICT;
                 CREATE TABLE user_roles (
                     user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                     role_id INTEGER NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
                     PRIMARY KEY (user_id, role_id)
                 ) STRICT, WITHOUT ROWID;
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        if version < 3 {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE users ADD COLUMN must_change_password INTEGER NOT NULL DEFAULT 0
                     CHECK (must_change_password IN (0, 1));
                 CREATE TABLE settings (
                     id INTEGER PRIMARY KEY CHECK (id = 1),
                     signup_open INTEGER NOT NULL CHECK (signup_open IN (0, 1))
                 ) STRICT;
                 INSERT INTO settings (id, signup_open) VALUES (1, 1);
                 PRAGMA user_version = 3;
                 COMMIT;",
            )?;
        }
        if version < 4 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE bot_settings (
                     id INTEGER PRIMARY KEY CHECK (id = 1),
                     enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
                     alert_channel_id TEXT,
                     alert_signups INTEGER NOT NULL CHECK (alert_signups IN (0, 1)),
                     alert_account_changes INTEGER NOT NULL
                         CHECK (alert_account_changes IN (0, 1))
                 ) STRICT;
                 INSERT INTO bot_settings VALUES (1, 0, NULL, 0, 0);
                 CREATE TABLE bot_disabled_commands (name TEXT PRIMARY KEY) STRICT;
                 CREATE TABLE bot_log (
                     id INTEGER PRIMARY KEY,
                     at INTEGER NOT NULL,
                     is_error INTEGER NOT NULL,
                     message TEXT NOT NULL
                 ) STRICT;
                 PRAGMA user_version = 4;
                 COMMIT;",
            )?;
        }
        Ok(Self(Arc::new(Inner {
            db: Mutex::new(conn),
            limits: Mutex::new(HashMap::new()),
            hashing: Semaphore::new(2),
            dummy_hash: hash_password("no account has this password")?,
            bot: Bot::new(env_file.clone()),
            remote,
            trading: Trading::new(env_file),
        })))
    }

    pub fn trading(&self) -> &Trading {
        &self.0.trading
    }

    pub fn remote(&self) -> &Remote {
        &self.0.remote
    }

    pub fn bot(&self) -> &Bot {
        &self.0.bot
    }

    pub async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, ApiError> {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            f(&state.0.db.lock().unwrap_or_else(PoisonError::into_inner))
        })
        .await
        .map_err(internal)?
        .map_err(internal)
    }

    async fn hash_task<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ApiError> {
        let _permit = self.0.hashing.acquire().await.map_err(internal)?;
        tokio::task::spawn_blocking(f).await.map_err(internal)
    }

    fn rate_limit(&self, key: String, max: u32, window: Duration) -> Result<(), ApiError> {
        let mut limits = self.0.limits.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        limits.retain(|_, (resets_at, _)| *resets_at > now);
        let (_, count) = limits.entry(key).or_insert((now + window, 0));
        if *count >= max {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many attempts. Please try again later.",
            ));
        }
        *count += 1;
        Ok(())
    }

    async fn signup_open(&self) -> Result<bool, ApiError> {
        self.db(|db| db.query_row("SELECT signup_open FROM settings", [], |r| r.get(0)))
            .await
    }

    /// Hashes a password chosen by a user, rejecting ones that are easy to guess.
    async fn hash_new_password(
        &self,
        username: String,
        password: String,
    ) -> Result<String, ApiError> {
        self.hash_task(move || {
            let strength = zxcvbn::zxcvbn(&password, &[&username]).score();
            (strength >= zxcvbn::Score::Three).then(|| hash_password(&password))
        })
        .await?
        .ok_or(ApiError(
            StatusCode::BAD_REQUEST,
            "Password is too easy to guess. Try several unrelated words.",
        ))?
        .map_err(internal)
    }

    async fn start_session(&self, user_id: i64) -> Result<HeaderValue, ApiError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(internal)?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let token_hash = hash_token(&token);
        self.db(move |db| {
            db.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now()])?;
            db.execute(
                "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?1, ?2, ?3)",
                params![token_hash, user_id, now() + SESSION_SECS],
            )
        })
        .await?;
        cookie(&token, SESSION_SECS)
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/api/signup", get(signup_status).post(signup))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/password", post(change_password))
        .nest("/api/admin", admin::router(state.clone()))
        .layer(DefaultBodyLimit::max(4 * 1024))
        .layer(middleware::from_fn(guard))
        .with_state(state)
}

/// Rejects cross-origin writes and keeps responses out of caches.
async fn guard(req: Request, next: Next) -> Response {
    let mut res =
        if !matches!(*req.method(), Method::GET | Method::HEAD) && !is_same_origin(req.headers()) {
            ApiError(StatusCode::FORBIDDEN, "Cross-origin request blocked.").into_response()
        } else {
            next.run(req).await
        };
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn is_same_origin(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        return site == "same-origin";
    }
    // Clients that send neither header are not browsers, so CSRF does not apply.
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let origin_host = origin
        .to_str()
        .ok()
        .and_then(|o| o.split_once("://"))
        .map(|(_, host)| host);
    origin_host.is_some() && origin_host == host
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct User {
    username: String,
}

#[derive(Serialize)]
struct SignupStatus {
    open: bool,
}

async fn signup_status(State(state): State<AppState>) -> Result<Json<SignupStatus>, ApiError> {
    let open = state.signup_open().await?;
    Ok(Json(SignupStatus { open }))
}

async fn signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Response, ApiError> {
    if !state.signup_open().await? {
        return Err(ApiError(StatusCode::FORBIDDEN, "Sign up is closed."));
    }
    let Credentials { username, password } = input;
    if !valid_username(&username) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Username must be 3-32 letters, numbers, hyphens or underscores.",
        ));
    }
    check_password_length(&password)?;
    state.rate_limit(
        format!("signup:{}", client_ip(&headers)),
        10,
        Duration::from_secs(60 * 60),
    )?;

    let hash = state.hash_new_password(username.clone(), password).await?;

    let name = username.clone();
    let user_id = state
        .db(move |db| {
            match db.execute(
                "INSERT INTO users (username, password_hash, created_at) VALUES (?1, ?2, ?3)",
                params![name, hash, now()],
            ) {
                Ok(_) => Ok(Some(db.last_insert_rowid())),
                Err(e) if e.sqlite_error_code() == Some(ErrorCode::ConstraintViolation) => Ok(None),
                Err(e) => Err(e),
            }
        })
        .await?
        .ok_or(ApiError(StatusCode::CONFLICT, "Username is already taken."))?;
    bot::alert(
        &state,
        bot::Alert::Signup,
        format!("New sign up: `{username}`"),
    );

    let cookie = state.start_session(user_id).await?;
    Ok((
        StatusCode::CREATED,
        [(header::SET_COOKIE, cookie)],
        Json(User { username }),
    )
        .into_response())
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Response, ApiError> {
    const INVALID: ApiError = ApiError(StatusCode::UNAUTHORIZED, "Incorrect username or password.");
    const WINDOW: Duration = Duration::from_secs(15 * 60);

    let Credentials { username, password } = input;
    state.rate_limit(format!("login-ip:{}", client_ip(&headers)), 20, WINDOW)?;
    if !valid_username(&username) || password.chars().count() > MAX_PASSWORD_CHARS {
        return Err(INVALID);
    }
    // Also limit per account so guesses spread over many IPs are slowed down.
    let account = format!("login-user:{}", username.to_ascii_lowercase());
    state.rate_limit(account, 50, WINDOW)?;

    let user = state
        .db(move |db| {
            db.query_row(
                "SELECT id, username, password_hash FROM users WHERE username = ?1",
                [username],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .await?;
    // Unknown users still cost one verification, so timing does not reveal
    // which usernames exist.
    let (user_id, username, hash): (Option<i64>, String, String) = match user {
        Some((id, name, hash)) => (Some(id), name, hash),
        None => (None, String::new(), state.0.dummy_hash.clone()),
    };
    let matches = state
        .hash_task(move || verify_password(&password, &hash))
        .await?;
    let user_id = user_id.filter(|_| matches).ok_or(INVALID)?;

    let cookie = state.start_session(user_id).await?;
    Ok(([(header::SET_COOKIE, cookie)], Json(User { username })).into_response())
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    if let Some(token) = session_token(&headers) {
        let token_hash = hash_token(token);
        state
            .db(move |db| db.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash]))
            .await?;
    }
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, cookie("", 0)?)],
    )
        .into_response())
}

#[derive(Serialize)]
struct Me {
    id: i64,
    username: String,
    is_admin: bool,
    must_change_password: bool,
    /// Whether to show the Remote Code page.
    remote_code: bool,
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Me>, ApiError> {
    let mut user = current_user(&state, &headers).await?;
    user.remote_code = user.is_admin && state.remote().is_owner(&user.username);
    Ok(Json(user))
}

async fn current_user(state: &AppState, headers: &HeaderMap) -> Result<Me, ApiError> {
    const SIGNED_OUT: ApiError = ApiError(StatusCode::UNAUTHORIZED, "Not signed in.");
    let token_hash = hash_token(session_token(headers).ok_or(SIGNED_OUT)?);
    state
        .db(move |db| {
            db.query_row(
                "SELECT u.id, u.username, u.is_admin, u.must_change_password
                 FROM sessions s JOIN users u ON u.id = s.user_id
                 WHERE s.token_hash = ?1 AND s.expires_at > ?2",
                params![token_hash, now()],
                |r| {
                    Ok(Me {
                        id: r.get(0)?,
                        username: r.get(1)?,
                        is_admin: r.get(2)?,
                        must_change_password: r.get(3)?,
                        remote_code: false,
                    })
                },
            )
            .optional()
        })
        .await?
        .ok_or(SIGNED_OUT)
}

#[derive(Deserialize)]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

/// Changes the user's own password and signs out all their other sessions.
async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<PasswordChange>,
) -> Result<Response, ApiError> {
    let user = current_user(&state, &headers).await?;
    let PasswordChange {
        current_password,
        new_password,
    } = input;
    check_password_length(&new_password)?;
    if new_password == current_password {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Choose a password different from your current one.",
        ));
    }
    state.rate_limit(
        format!("password:{}", user.id),
        10,
        Duration::from_secs(15 * 60),
    )?;

    let user_id = user.id;
    let old_hash: String = state
        .db(move |db| {
            db.query_row(
                "SELECT password_hash FROM users WHERE id = ?1",
                [user_id],
                |r| r.get(0),
            )
        })
        .await?;
    let checked = old_hash.clone();
    if !state
        .hash_task(move || verify_password(&current_password, &checked))
        .await?
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Current password is incorrect.",
        ));
    }
    let new_hash = state.hash_new_password(user.username, new_password).await?;
    let changed = state
        .db(move |db| {
            let tx = db.unchecked_transaction()?;
            // Matching the old hash keeps this from undoing a reset made meanwhile.
            let changed = tx.execute(
                "UPDATE users SET password_hash = ?1, must_change_password = 0
                 WHERE id = ?2 AND password_hash = ?3",
                params![new_hash, user_id, old_hash],
            )?;
            if changed == 1 {
                tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
            }
            tx.commit()?;
            Ok(changed)
        })
        .await?;
    if changed == 0 {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Your password was changed elsewhere. Please log in again.",
        ));
    }
    let cookie = state.start_session(user_id).await?;
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response())
}

fn check_password_length(password: &str) -> Result<(), ApiError> {
    if (12..=MAX_PASSWORD_CHARS).contains(&password.chars().count()) {
        return Ok(());
    }
    Err(ApiError(
        StatusCode::BAD_REQUEST,
        "Password must be 12-128 characters.",
    ))
}

fn valid_username(name: &str) -> bool {
    (3..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn hash_password(password: &str) -> Result<String, argon2::password_hash::Error> {
    // Defaults are Argon2id, 19 MiB, 2 iterations (OWASP's recommended minimum).
    Ok(Argon2::default()
        .hash_password(password.as_bytes())?
        .to_string())
}

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn cookie(value: &str, max_age: i64) -> Result<HeaderValue, ApiError> {
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={value}; Path=/; Max-Age={max_age}; HttpOnly; Secure; SameSite=Strict"
    ))
    .map_err(internal)
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    cookie_value(headers, COOKIE_NAME)
}

pub fn cookie_value<'a>(headers: &'a HeaderMap, wanted: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == wanted)
        .map(|(_, value)| value)
}

/// Trustworthy only because the server binds to loopback behind Caddy, which
/// replaces any X-Forwarded-For value sent by the client.
fn client_ip(headers: &HeaderMap) -> &str {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map_or("direct", str::trim)
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub &'static str);

#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(ErrorBody { error: self.1 })).into_response()
    }
}

pub fn internal(e: impl std::fmt::Display) -> ApiError {
    eprintln!("internal error: {e}");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong. Please try again.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    const PASSWORD: &str = "violet-tractor-mumbles-9";

    fn state() -> AppState {
        AppState::new(
            Connection::open_in_memory().unwrap(),
            "missing.env".into(),
            Remote::default(),
        )
        .unwrap()
    }

    async fn call(
        state: &AppState,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<(&str, &str)>,
    ) -> Response {
        let mut req = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let body = match body {
            Some((username, password)) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                let json = serde_json::json!({ "username": username, "password": password });
                Body::from(json.to_string())
            }
            None => Body::empty(),
        };
        router(state.clone())
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap()
    }

    fn session_pair(res: &Response) -> String {
        let cookie = res.headers()[header::SET_COOKIE].to_str().unwrap();
        cookie.split(';').next().unwrap().to_owned()
    }

    #[tokio::test]
    async fn session_lifecycle_stores_only_hashes() {
        let s = state();
        let res = call(&s, "POST", "/api/signup", &[], Some(("Mario", PASSWORD))).await;
        assert_eq!(res.status(), StatusCode::CREATED);
        let pair = session_pair(&res);

        let (hash, token_hash): (String, Vec<u8>) = s
            .db(|db| {
                db.query_row(
                    "SELECT password_hash, token_hash FROM users, sessions",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
            })
            .await
            .unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert_ne!(token_hash, pair.split_once('=').unwrap().1.as_bytes());

        let cookie = [("cookie", pair.as_str())];
        let me = || call(&s, "GET", "/api/me", &cookie, None);
        assert_eq!(me().await.status(), StatusCode::OK);
        let res = call(&s, "POST", "/api/logout", &cookie, None).await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        assert_eq!(me().await.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn upgrade_keeps_users_and_reports_admin_flag() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE users (
                 id INTEGER PRIMARY KEY,
                 username TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 password_hash TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             ) STRICT;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO users VALUES (1, 'mario', ?1, 0)",
            [hash_password(PASSWORD).unwrap()],
        )
        .unwrap();
        let s = AppState::new(conn, "missing.env".into(), Remote::default()).unwrap();

        let res = call(&s, "POST", "/api/login", &[], Some(("mario", PASSWORD))).await;
        let pair = session_pair(&res);
        let is_admin = || async {
            let res = call(&s, "GET", "/api/me", &[("cookie", &pair)], None).await;
            let body = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["is_admin"].clone()
        };
        assert_eq!(is_admin().await, false);
        s.db(|db| db.execute("UPDATE users SET is_admin = 1", []))
            .await
            .unwrap();
        assert_eq!(is_admin().await, true);
    }

    #[tokio::test]
    async fn expired_session_is_rejected() {
        let s = state();
        let res = call(&s, "POST", "/api/signup", &[], Some(("mario", PASSWORD))).await;
        let pair = session_pair(&res);
        s.db(|db| db.execute("UPDATE sessions SET expires_at = ?1", [now()]))
            .await
            .unwrap();
        let res = call(&s, "GET", "/api/me", &[("cookie", &pair)], None).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn login_checks_password_and_ignores_username_case() {
        let s = state();
        call(&s, "POST", "/api/signup", &[], Some(("Mario", PASSWORD))).await;
        for (user, password, want) in [
            ("mario", PASSWORD, StatusCode::OK),
            (
                "Mario",
                "violet-tractor-mumbles-8",
                StatusCode::UNAUTHORIZED,
            ),
            ("luigi", PASSWORD, StatusCode::UNAUTHORIZED),
        ] {
            let res = call(&s, "POST", "/api/login", &[], Some((user, password))).await;
            assert_eq!(res.status(), want, "{user}");
        }
    }

    #[tokio::test]
    async fn signup_rejects_bad_input() {
        let s = state();
        call(&s, "POST", "/api/signup", &[], Some(("mario", PASSWORD))).await;
        for (user, password, want) in [
            ("MARIO", PASSWORD, StatusCode::CONFLICT),
            ("a b", PASSWORD, StatusCode::BAD_REQUEST),
            ("luigi", "k7#Qz!m2", StatusCode::BAD_REQUEST),
            ("luigi", "password12345", StatusCode::BAD_REQUEST),
        ] {
            let res = call(&s, "POST", "/api/signup", &[], Some((user, password))).await;
            assert_eq!(res.status(), want, "{user} {password}");
        }
    }

    #[tokio::test]
    async fn cross_origin_writes_are_blocked() {
        let s = state();
        for (headers, want) in [
            (vec![("sec-fetch-site", "same-site")], StatusCode::FORBIDDEN),
            (
                vec![("host", "app.test"), ("origin", "https://evil.test")],
                StatusCode::FORBIDDEN,
            ),
            (
                vec![("host", "app.test"), ("origin", "https://app.test")],
                StatusCode::NO_CONTENT,
            ),
        ] {
            let res = call(&s, "POST", "/api/logout", &headers, None).await;
            assert_eq!(res.status(), want, "{headers:?}");
        }
    }

    #[tokio::test]
    async fn login_is_rate_limited_per_ip() {
        let s = state();
        let attempt = |ip| {
            let s = s.clone();
            async move {
                let headers = [("x-forwarded-for", ip)];
                call(&s, "POST", "/api/login", &headers, Some(("x", "y")))
                    .await
                    .status()
            }
        };
        for _ in 0..20 {
            assert_eq!(attempt("192.0.2.1").await, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(attempt("192.0.2.1").await, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(attempt("192.0.2.2").await, StatusCode::UNAUTHORIZED);
    }
}
