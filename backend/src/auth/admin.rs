use std::collections::HashMap;

use axum::{
    Extension, Json, Router,
    extract::{Path, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post, put},
};
use rusqlite::{ErrorCode, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{bot, remote, trading};

use super::{ApiError, AppState, current_user, hash_password, internal};

const MAX_ROLE_NAME_CHARS: usize = 32;

/// Every route added here is admin-only.
pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/users", get(list_users))
        .route("/users/{user_id}", delete(delete_user))
        .route(
            "/users/{user_id}/admin",
            put(grant_admin).delete(revoke_admin),
        )
        .route("/users/{user_id}/sessions", delete(end_sessions))
        .route("/users/{user_id}/password-reset", post(reset_password))
        .route("/signup", put(set_signup))
        .route("/roles", post(create_role))
        .route("/roles/{role_id}", delete(delete_role))
        .route(
            "/users/{user_id}/roles/{role_id}",
            put(assign_role).delete(unassign_role),
        )
        .merge(bot::router())
        .merge(trading::router())
        .merge(remote::router(state.clone()))
        .route_layer(middleware::from_fn_with_state(state, require_admin))
}

/// The admin making the request.
#[derive(Clone)]
pub struct Actor {
    pub id: i64,
    pub username: String,
}

async fn require_admin(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let user = current_user(&state, req.headers()).await?;
    if !user.is_admin {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrator access required.",
        ));
    }
    if user.must_change_password {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Change your temporary password first.",
        ));
    }
    req.extensions_mut().insert(Actor {
        id: user.id,
        username: user.username,
    });
    Ok(next.run(req).await)
}

/// A descriptive label. Roles never grant access; only `users.is_admin` does.
#[derive(Serialize)]
struct Role {
    id: i64,
    name: String,
}

#[derive(Serialize)]
struct ListedUser {
    id: i64,
    username: String,
    is_admin: bool,
    created_at: i64,
    role_ids: Vec<i64>,
}

#[derive(Serialize)]
struct Directory {
    signup_open: bool,
    roles: Vec<Role>,
    users: Vec<ListedUser>,
}

async fn list_users(State(state): State<AppState>) -> Result<Json<Directory>, ApiError> {
    state
        .db(|db| {
            let roles = db
                .prepare("SELECT id, name FROM roles ORDER BY name")?
                .query_map([], |r| {
                    Ok(Role {
                        id: r.get(0)?,
                        name: r.get(1)?,
                    })
                })?
                .collect::<Result<_, _>>()?;

            let mut assigned: HashMap<i64, Vec<i64>> = HashMap::new();
            let mut stmt = db.prepare("SELECT user_id, role_id FROM user_roles")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                assigned.entry(row.get(0)?).or_default().push(row.get(1)?);
            }

            let users = db
                .prepare("SELECT id, username, is_admin, created_at FROM users ORDER BY username")?
                .query_map([], |r| {
                    let id = r.get(0)?;
                    Ok(ListedUser {
                        id,
                        username: r.get(1)?,
                        is_admin: r.get(2)?,
                        created_at: r.get(3)?,
                        role_ids: assigned.remove(&id).unwrap_or_default(),
                    })
                })?
                .collect::<Result<_, _>>()?;
            let signup_open = db.query_row("SELECT signup_open FROM settings", [], |r| r.get(0))?;
            Ok(Json(Directory {
                signup_open,
                roles,
                users,
            }))
        })
        .await
}

async fn delete_user(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Path(user_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    change_other_user(
        &state,
        actor,
        user_id,
        "DELETE FROM users",
        None,
        "deleted the account",
    )
    .await
}

async fn grant_admin(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Path(user_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    change_other_user(
        &state,
        actor,
        user_id,
        "UPDATE users SET is_admin = 1",
        None,
        "gave admin access to",
    )
    .await
}

async fn revoke_admin(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Path(user_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    change_other_user(
        &state,
        actor,
        user_id,
        "UPDATE users SET is_admin = 0",
        None,
        "removed admin access from",
    )
    .await
}

/// Runs `statement` on one user other than the actor. The actor must still be
/// an admin when it runs, so two admins removing each other at the same moment
/// cannot leave the site with none. A new password hash, if given, is applied in
/// the same transaction and ends the user's sessions.
async fn change_other_user(
    state: &AppState,
    actor: Actor,
    user_id: i64,
    statement: &'static str,
    new_password_hash: Option<String>,
    action: &'static str,
) -> Result<StatusCode, ApiError> {
    let actor_id = actor.id;
    if user_id == actor_id {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "You cannot do this to your own account.",
        ));
    }
    let username = state
        .db(move |db| {
            let tx = db.unchecked_transaction()?;
            let username: Option<String> = tx
                .query_row("SELECT username FROM users WHERE id = ?1", [user_id], |r| {
                    r.get(0)
                })
                .optional()?;
            let changed = tx.execute(
                &format!(
                    "{statement} WHERE id = ?1
                     AND EXISTS (SELECT 1 FROM users WHERE id = ?2 AND is_admin = 1)"
                ),
                [user_id, actor_id],
            )?;
            if let Some(hash) = new_password_hash.filter(|_| changed == 1) {
                tx.execute(
                    "UPDATE users SET password_hash = ?1 WHERE id = ?2",
                    params![hash, user_id],
                )?;
                tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
            }
            tx.commit()?;
            Ok(username.filter(|_| changed == 1))
        })
        .await?
        .ok_or(ApiError(
            StatusCode::NOT_FOUND,
            "That user no longer exists.",
        ))?;
    bot::alert(
        state,
        bot::Alert::AccountChange,
        format!("`{}` {action} `{username}`", actor.username),
    );
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct TemporaryPassword {
    password: String,
}

/// Replaces the user's password with a random one that they must change after
/// logging in. It is returned once and stored only as a hash.
async fn reset_password(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Path(user_id): Path<i64>,
) -> Result<Json<TemporaryPassword>, ApiError> {
    let password = temporary_password()?;
    let plain = password.clone();
    let hash = state
        .hash_task(move || hash_password(&plain))
        .await?
        .map_err(internal)?;
    change_other_user(
        &state,
        actor,
        user_id,
        "UPDATE users SET must_change_password = 1",
        Some(hash),
        "reset the password of",
    )
    .await?;
    Ok(Json(TemporaryPassword { password }))
}

/// 20 characters from a 32-character alphabet without lookalikes: 100 random bits.
fn temporary_password() -> Result<String, ApiError> {
    const ALPHABET: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz23456789#";
    let mut bytes = [0u8; 20];
    getrandom::fill(&mut bytes).map_err(internal)?;
    let chars: Vec<char> = bytes
        .iter()
        .map(|b| ALPHABET[usize::from(b % 32)] as char)
        .collect();
    let groups: Vec<String> = chars
        .chunks(5)
        .map(|group| group.iter().collect())
        .collect();
    Ok(groups.join("-"))
}

#[derive(Deserialize)]
struct SignupSetting {
    open: bool,
}

async fn set_signup(
    State(state): State<AppState>,
    Json(input): Json<SignupSetting>,
) -> Result<StatusCode, ApiError> {
    state
        .db(move |db| db.execute("UPDATE settings SET signup_open = ?1", [input.open]))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn end_sessions(
    State(state): State<AppState>,
    Path(user_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state
        .db(move |db| db.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id]))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct NewRole {
    name: String,
}

async fn create_role(
    State(state): State<AppState>,
    Json(input): Json<NewRole>,
) -> Result<(StatusCode, Json<Role>), ApiError> {
    let name = input.name.trim().to_owned();
    if !(1..=MAX_ROLE_NAME_CHARS).contains(&name.chars().count())
        || name.chars().any(char::is_control)
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Role name must be 1-32 characters.",
        ));
    }
    state
        .db(move |db| {
            unless_constraint(db.execute("INSERT INTO roles (name) VALUES (?1)", [&name])).map(
                |created| {
                    created.map(|_| Role {
                        id: db.last_insert_rowid(),
                        name,
                    })
                },
            )
        })
        .await?
        .map(|role| (StatusCode::CREATED, Json(role)))
        .ok_or(ApiError(
            StatusCode::CONFLICT,
            "A role with that name already exists.",
        ))
}

async fn delete_role(
    State(state): State<AppState>,
    Path(role_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state
        .db(move |db| db.execute("DELETE FROM roles WHERE id = ?1", [role_id]))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn assign_role(
    State(state): State<AppState>,
    Path((user_id, role_id)): Path<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    state
        .db(move |db| {
            unless_constraint(db.execute(
                "INSERT INTO user_roles (user_id, role_id) VALUES (?1, ?2)
                 ON CONFLICT DO NOTHING",
                params![user_id, role_id],
            ))
        })
        .await?
        .map(|_| StatusCode::NO_CONTENT)
        .ok_or(ApiError(
            StatusCode::NOT_FOUND,
            "That user or role no longer exists.",
        ))
}

async fn unassign_role(
    State(state): State<AppState>,
    Path((user_id, role_id)): Path<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    state
        .db(move |db| {
            db.execute(
                "DELETE FROM user_roles WHERE user_id = ?1 AND role_id = ?2",
                params![user_id, role_id],
            )
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Turns a unique or foreign key violation into `None`.
fn unless_constraint<T>(result: rusqlite::Result<T>) -> rusqlite::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::ConstraintViolation) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::Remote;
    use axum::{body::Body, http::header};
    use rusqlite::Connection;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Seeds admin `mario` (id 1) and regular user `luigi` (id 2).
    async fn setup() -> (AppState, String, String) {
        setup_with(Remote::default()).await
    }

    async fn setup_with(remote: Remote) -> (AppState, String, String) {
        let state = AppState::new(
            Connection::open_in_memory().unwrap(),
            "missing.env".into(),
            remote,
        )
        .unwrap();
        state
            .db(|db| {
                db.execute_batch(
                    "INSERT INTO users (id, username, password_hash, created_at, is_admin)
                     VALUES (1, 'mario', '', 0, 1), (2, 'luigi', '', 0, 0);",
                )
            })
            .await
            .unwrap();
        let admin = state.start_session(1).await.unwrap();
        let user = state.start_session(2).await.unwrap();
        let text = |v: axum::http::HeaderValue| v.to_str().unwrap().to_owned();
        (state, text(admin), text(user))
    }

    async fn call(
        state: &AppState,
        cookie: &str,
        method: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(format!("/api/admin{path}"))
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = super::super::router(state.clone())
            .oneshot(req)
            .await
            .unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn only_admins_get_in() {
        let (s, _, user) = setup().await;
        for (method, path) in [
            ("GET", "/users"),
            ("DELETE", "/users/1"),
            ("PUT", "/users/2/admin"),
            ("DELETE", "/users/1/admin"),
            ("DELETE", "/users/1/sessions"),
            ("POST", "/users/1/password-reset"),
            ("PUT", "/signup"),
            ("GET", "/bot"),
            ("PUT", "/bot"),
            ("POST", "/bot/messages"),
            ("PUT", "/bot/commands/ping"),
            ("PUT", "/bot/alerts"),
            ("GET", "/trading"),
            ("GET", "/remote/state"),
            ("POST", "/remote/unlock"),
            ("POST", "/remote/prompt"),
            ("POST", "/remote/auto"),
            ("POST", "/roles"),
            ("DELETE", "/roles/1"),
            ("PUT", "/users/2/roles/1"),
            ("DELETE", "/users/2/roles/1"),
        ] {
            let body = json!({ "name": "x" });
            let (status, _) = call(&s, "", method, path, body.clone()).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
            let (status, _) = call(&s, &user, method, path, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
        }
    }

    #[tokio::test]
    async fn admin_rights_and_account_removal_apply_immediately() {
        let (s, admin, user) = setup().await;
        let luigi_access = || async { call(&s, &user, "GET", "/users", Value::Null).await.0 };
        for (method, path, access) in [
            ("PUT", "/users/2/admin", StatusCode::OK),
            ("DELETE", "/users/2/admin", StatusCode::FORBIDDEN),
            ("DELETE", "/users/2/sessions", StatusCode::UNAUTHORIZED),
        ] {
            let (status, _) = call(&s, &admin, method, path, Value::Null).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{method} {path}");
            assert_eq!(luigi_access().await, access, "{method} {path}");
        }

        // Deletion must also remove the account's sessions and role assignments.
        s.start_session(2).await.unwrap();
        call(&s, &admin, "POST", "/roles", json!({ "name": "Trader" })).await;
        call(&s, &admin, "PUT", "/users/2/roles/1", Value::Null).await;
        let (status, _) = call(&s, &admin, "DELETE", "/users/2", Value::Null).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let left: i64 = s
            .db(|db| {
                db.query_row(
                    "SELECT (SELECT count(*) FROM users WHERE id = 2)
                          + (SELECT count(*) FROM sessions WHERE user_id = 2)
                          + (SELECT count(*) FROM user_roles)",
                    [],
                    |r| r.get(0),
                )
            })
            .await
            .unwrap();
        assert_eq!(left, 0);
        let (status, _) = call(&s, &admin, "DELETE", "/users/2", Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    async fn post_to(state: &AppState, cookie: &str, path: &str, body: Value) -> Response {
        let req = Request::builder()
            .method("POST")
            .uri(path)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        super::super::router(state.clone())
            .oneshot(req)
            .await
            .unwrap()
    }

    fn cookie_from(res: &Response) -> String {
        let value = &res.headers()[header::SET_COOKIE];
        value.to_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn reset_password_must_be_changed_before_admin_access() {
        let (s, admin, user) = setup().await;
        call(&s, &admin, "PUT", "/users/2/admin", Value::Null).await;
        let (status, body) = call(&s, &admin, "POST", "/users/2/password-reset", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(&s, &user, "GET", "/users", Value::Null).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "old session survived");

        let temporary = &body["password"];
        let login = json!({ "username": "luigi", "password": temporary });
        let first = cookie_from(&post_to(&s, "", "/api/login", login.clone()).await);
        let other_device = cookie_from(&post_to(&s, "", "/api/login", login.clone()).await);
        let (status, _) = call(&s, &first, "GET", "/users", Value::Null).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "temporary password was enough"
        );

        let new = "violet-tractor-mumbles-9";
        for (current, new, want) in [
            (&json!("wrong"), new, StatusCode::BAD_REQUEST),
            (temporary, "password12345", StatusCode::BAD_REQUEST),
            (temporary, new, StatusCode::NO_CONTENT),
        ] {
            let body = json!({ "current_password": current, "new_password": new });
            let res = post_to(&s, &first, "/api/password", body).await;
            assert_eq!(res.status(), want, "{new}");
            if want == StatusCode::NO_CONTENT {
                let (status, _) = call(&s, &cookie_from(&res), "GET", "/users", Value::Null).await;
                assert_eq!(status, StatusCode::OK);
            }
        }
        let (status, _) = call(&s, &other_device, "GET", "/users", Value::Null).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let res = post_to(&s, "", "/api/login", login).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn signup_can_be_closed_and_reopened() {
        let (s, admin, _) = setup().await;
        for (open, name, want) in [
            (false, "peach", StatusCode::FORBIDDEN),
            (true, "peach", StatusCode::CREATED),
        ] {
            let (status, _) = call(&s, &admin, "PUT", "/signup", json!({ "open": open })).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            let body = json!({ "username": name, "password": "violet-tractor-mumbles-9" });
            assert_eq!(post_to(&s, "", "/api/signup", body).await.status(), want);
        }
    }

    #[tokio::test]
    async fn bot_without_a_token_reports_why_and_keeps_settings() {
        let (s, admin, _) = setup().await;
        let bot = || async { call(&s, &admin, "GET", "/bot", Value::Null).await.1 };
        let on = json!({ "enabled": true });
        let off = json!({ "enabled": false });

        let (status, _) = call(&s, &admin, "PUT", "/bot", on).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let view = bot().await;
        assert_eq!(
            (&view["enabled"], &view["status"]),
            (&json!(true), &json!("error"))
        );
        assert!(
            view["detail"]
                .as_str()
                .unwrap()
                .contains("DISCORD_BOT_TOKEN")
        );

        call(&s, &admin, "PUT", "/bot/commands/ping", off.clone()).await;
        let view = bot().await;
        assert_eq!(view["commands"][0]["enabled"], false);
        assert_eq!(view["commands"][1]["enabled"], true);

        let message = json!({ "channel_id": "1", "content": "hi" });
        let empty = json!({ "channel_id": "1", "content": "  " });
        let alerts = json!({ "channel_id": "1", "signups": true, "account_changes": true });
        for (method, path, body, want) in [
            ("POST", "/bot/messages", message, StatusCode::CONFLICT),
            ("POST", "/bot/messages", empty, StatusCode::BAD_REQUEST),
            ("PUT", "/bot/alerts", alerts, StatusCode::NOT_FOUND),
            (
                "PUT",
                "/bot/commands/nope",
                off.clone(),
                StatusCode::NOT_FOUND,
            ),
        ] {
            let (status, _) = call(&s, &admin, method, path, body).await;
            assert_eq!(status, want, "{method} {path}");
        }

        call(&s, &admin, "PUT", "/bot", off).await;
        let view = bot().await;
        assert_eq!(view["status"], "off");
        assert_eq!(view["log"][0]["message"], "Turned off by mario.");
    }

    #[tokio::test]
    async fn remote_code_is_owner_only_and_relays_the_unlock_token() {
        // Stands in for the helper: echoes the headers it was sent.
        let helper = Router::new()
            .route("/unlock", post(|| async { r#"{"token":"abc"}"# }))
            .route(
                "/prompt",
                post(|headers: axum::http::HeaderMap| async move {
                    let get = |name| headers[name].to_str().unwrap().to_owned();
                    Json(json!([get("x-runner-key"), get("x-unlock-token")]))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async { axum::serve(listener, helper).await });
        let key_file = std::env::temp_dir().join(format!("remote-key-{}", std::process::id()));
        std::fs::write(&key_file, "secret").unwrap();
        let remote = |owner: Option<&str>| {
            let mut remote = Remote::default();
            remote.owner = owner.map(str::to_owned);
            remote.key_file = key_file.clone();
            remote.url = url.clone();
            remote
        };

        // An admin who is not the owner is refused, as is everyone by default.
        for owner in [None, Some("luigi")] {
            let (s, admin, _) = setup_with(remote(owner)).await;
            let (status, _) = call(&s, &admin, "POST", "/remote/prompt", Value::Null).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }

        let (s, admin, _) = setup_with(remote(Some("mario"))).await;
        let res = post_to(
            &s,
            &admin,
            "/api/admin/remote/unlock",
            json!({ "code": "1" }),
        )
        .await;
        let cookie = cookie_from(&res);
        assert!(cookie.starts_with("__Host-remote=abc;") && cookie.contains("HttpOnly"));
        let both = format!("{}; __Host-remote=abc", admin.split(';').next().unwrap());
        let (_, seen) = call(&s, &both, "POST", "/remote/prompt", Value::Null).await;
        assert_eq!(seen, json!(["secret", "abc"]));
        let (status, _) = call(&s, &both, "POST", "/remote/..%2Fx", Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        std::fs::remove_file(key_file).unwrap();
    }

    #[tokio::test]
    async fn admins_cannot_remove_themselves() {
        let (s, admin, _) = setup().await;
        for path in ["/users/1", "/users/1/admin"] {
            let (status, _) = call(&s, &admin, "DELETE", path, Value::Null).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        }
        let (status, _) = call(&s, &admin, "GET", "/users", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn roles_can_be_assigned_removed_and_deleted() {
        let (s, admin, _) = setup().await;
        let luigi_roles = || async {
            let (_, body) = call(&s, &admin, "GET", "/users", Value::Null).await;
            assert_eq!(body["users"][0]["username"], "luigi");
            body["users"][0]["role_ids"].clone()
        };
        let (status, role) =
            call(&s, &admin, "POST", "/roles", json!({ "name": " Trader " })).await;
        assert_eq!(
            (status, &role["name"]),
            (StatusCode::CREATED, &json!("Trader"))
        );
        let id = &role["id"];
        let path = format!("/users/2/roles/{id}");

        // Assigning twice is harmless.
        for _ in 0..2 {
            let (status, _) = call(&s, &admin, "PUT", &path, Value::Null).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
        assert_eq!(luigi_roles().await, json!([id]));
        call(&s, &admin, "DELETE", &path, Value::Null).await;
        assert_eq!(luigi_roles().await, json!([]));

        call(&s, &admin, "PUT", &path, Value::Null).await;
        call(&s, &admin, "DELETE", &format!("/roles/{id}"), Value::Null).await;
        assert_eq!(luigi_roles().await, json!([]));
    }

    #[tokio::test]
    async fn invalid_role_requests_are_rejected() {
        let (s, admin, _) = setup().await;
        call(&s, &admin, "POST", "/roles", json!({ "name": "Trader" })).await;
        for (method, path, name, want) in [
            ("POST", "/roles", "TRADER", StatusCode::CONFLICT),
            ("POST", "/roles", "  ", StatusCode::BAD_REQUEST),
            ("POST", "/roles", &"x".repeat(33), StatusCode::BAD_REQUEST),
            ("PUT", "/users/2/roles/99", "", StatusCode::NOT_FOUND),
            ("PUT", "/users/99/roles/1", "", StatusCode::NOT_FOUND),
        ] {
            let (status, _) = call(&s, &admin, method, path, json!({ "name": name })).await;
            assert_eq!(status, want, "{method} {path} {name:?}");
        }
    }
}
