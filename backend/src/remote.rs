//! Relays the Remote Code page to the helper in `remote/runner.mjs`.
//!
//! The helper runs with full access to the VM and checks the authenticator code
//! itself, so nothing here is trusted to decide whether it is unlocked.

use std::{env, path::PathBuf, time::Duration};

use axum::{
    Extension, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;

use crate::auth::{ApiError, AppState, admin::Actor, cookie_value, internal};

const COOKIE_NAME: &str = "__Host-remote";
const COOKIE_SECS: u32 = 8 * 60 * 60;

#[derive(Default)]
pub struct Remote {
    /// The only user who may use the page. Nobody can when this is unset.
    pub owner: Option<String>,
    pub key_file: PathBuf,
    pub url: String,
    client: reqwest::Client,
}

impl Remote {
    pub fn from_env() -> Self {
        Self {
            owner: env::var("REMOTE_OWNER").ok().filter(|o| !o.is_empty()),
            key_file: env::var("REMOTE_KEY_FILE").unwrap_or_default().into(),
            url: env::var("REMOTE_URL").unwrap_or_else(|_| "http://127.0.0.1:3003".into()),
            // A proxy would see the helper's key.
            client: reqwest::Client::builder()
                .no_proxy()
                .build()
                .expect("HTTP client"),
        }
    }

    pub fn is_owner(&self, username: &str) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|owner| owner.eq_ignore_ascii_case(username))
    }
}

/// Added to the admin router, so these need an admin who is also the owner.
pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/remote/state", get(read_state))
        .route("/remote/unlock", post(unlock))
        .route("/remote/{action}", post(act))
        .layer(DefaultBodyLimit::max(128 * 1024))
        .route_layer(middleware::from_fn_with_state(state, require_owner))
}

async fn require_owner(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if !state.remote().is_owner(&actor.username) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the site owner can use this page.",
        ));
    }
    Ok(next.run(req).await)
}

async fn forward(
    state: &AppState,
    method: Method,
    path: &str,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Bytes), ApiError> {
    let remote = state.remote();
    let key = tokio::fs::read_to_string(&remote.key_file)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "Remote Code is not set up yet. Run setup-remote.ps1 on the VM.",
            )
        })?;
    let response = remote
        .client
        .request(method, format!("{}{path}", remote.url))
        .timeout(Duration::from_secs(15))
        .header("x-runner-key", key.trim())
        .header(
            "x-unlock-token",
            cookie_value(headers, COOKIE_NAME).unwrap_or_default(),
        )
        .body(body)
        .send()
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "The helper is not running. Sign in to the VM to start it.",
            )
        })?;
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED {
        // Passed on, this would look like the user's own session had ended.
        return Err(internal("the remote helper rejected its key"));
    }
    Ok((status, response.bytes().await.map_err(internal)?))
}

fn relay((status, body): (StatusCode, Bytes)) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], body).into_response()
}

async fn read_state(
    State(state): State<AppState>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let path = format!("/state?{}", query.unwrap_or_default());
    forward(&state, Method::GET, &path, &headers, Bytes::new())
        .await
        .map(relay)
}

async fn act(
    State(state): State<AppState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    if !action.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err(ApiError(StatusCode::NOT_FOUND, "Not found."));
    }
    forward(&state, Method::POST, &format!("/{action}"), &headers, body)
        .await
        .map(relay)
}

#[derive(Deserialize)]
struct Unlocked {
    token: String,
}

/// Moves the unlock token into a cookie that page scripts cannot read.
async fn unlock(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let (status, body) = forward(&state, Method::POST, "/unlock", &headers, body).await?;
    if status != StatusCode::OK {
        return Ok(relay((status, body)));
    }
    let Unlocked { token } = serde_json::from_slice(&body).map_err(internal)?;
    let cookie = HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={token}; Path=/; Max-Age={COOKIE_SECS}; HttpOnly; Secure; SameSite=Strict"
    ))
    .map_err(internal)?;
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response())
}
