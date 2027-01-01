mod auth;
mod bot;
mod remote;
mod trading;

use std::{env, io, path::Path};

#[tokio::main]
async fn main() -> io::Result<()> {
    let db_path = env::var("DATABASE_PATH").unwrap_or_else(|_| "data/app.db".into());
    let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:3000".into());

    let env_file = env::var("ENV_FILE").unwrap_or_else(|_| "../.env".into());

    if let Some(dir) = Path::new(&db_path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = rusqlite::Connection::open(&db_path).map_err(io::Error::other)?;
    let state = auth::AppState::new(conn, env_file.into(), remote::Remote::from_env())
        .map_err(io::Error::other)?;

    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    println!("listening on http://{}", listener.local_addr()?);
    tokio::spawn(bot::resume(state.clone()));
    axum::serve(listener, auth::router(state)).await
}
