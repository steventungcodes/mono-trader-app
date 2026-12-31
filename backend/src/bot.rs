use std::{
    fmt::Write,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serenity::{
    all::{
        ChannelId, ChannelType, Command, ConnectionStage, Context, CreateAllowedMentions,
        CreateCommand, CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage,
        EventHandler, GatewayError, GatewayIntents, Interaction, Ready, ShardManager,
        ShardStageUpdateEvent,
    },
    async_trait,
    cache::Cache,
    http::Http,
};
use tokio::task::JoinHandle;

use crate::auth::{ApiError, AppState, admin::Actor, now};

const TOKEN_KEY: &str = "DISCORD_BOT_TOKEN";
const MAX_MESSAGE_CHARS: usize = 2000;
const RETRY_DELAY: Duration = Duration::from_secs(30);
/// View Channels and Send Messages.
const INVITE_PERMISSIONS: u32 = 1024 + 2048;

/// Slash commands the bot knows. New ones start enabled.
const COMMANDS: [(&str, &str); 2] = [
    ("ping", "Check that the bot is responding"),
    ("status", "Show whether Mono Trader is online"),
];

pub struct Bot {
    env_file: PathBuf,
    running: tokio::sync::Mutex<Option<Running>>,
    live: Mutex<Live>,
}

struct Running {
    stopped: Arc<AtomicBool>,
    shards: Arc<Mutex<Option<Arc<ShardManager>>>>,
    task: JoinHandle<()>,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    #[default]
    Off,
    Connecting,
    Online,
    Error,
}

#[derive(Default)]
struct Live {
    status: Status,
    detail: Option<String>,
    session: Option<Session>,
}

#[derive(Clone)]
struct Session {
    name: String,
    application_id: u64,
    connected_at: Instant,
    http: Arc<Http>,
    cache: Arc<Cache>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Bot {
    pub fn new(env_file: PathBuf) -> Self {
        Self {
            env_file,
            running: tokio::sync::Mutex::default(),
            live: Mutex::default(),
        }
    }

    /// Read on every start, so a new token applies when the bot is next turned on.
    fn token(&self) -> Option<String> {
        dotenvy::from_path_iter(&self.env_file)
            .ok()?
            .flatten()
            .find(|(key, _)| key == TOKEN_KEY)
            .map(|(_, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    }

    fn set_status(&self, status: Status, detail: Option<String>) {
        let mut live = lock(&self.live);
        live.status = status;
        live.detail = detail;
        if status != Status::Online {
            live.session = None;
        }
    }

    fn session(&self) -> Option<Session> {
        lock(&self.live).session.clone()
    }
}

/// Starts the bot at launch if it was on when the server last stopped.
pub async fn resume(state: AppState) {
    let enabled = state
        .db(|db| db.query_row("SELECT enabled FROM bot_settings", [], |r| r.get(0)))
        .await;
    if matches!(enabled, Ok(true)) {
        start(&state).await;
    }
}

async fn start(state: &AppState) {
    let bot = state.bot();
    let mut running = bot.running.lock().await;
    shut_down(running.take()).await;

    let Some(token) = bot.token() else {
        let detail = format!("{TOKEN_KEY} is not set in the env file.");
        log(state, true, detail.clone()).await;
        bot.set_status(Status::Error, Some(detail));
        return;
    };
    if serenity::utils::token::validate(&token).is_err() {
        let detail = format!("{TOKEN_KEY} does not look like a Discord bot token.");
        log(state, true, detail.clone()).await;
        bot.set_status(Status::Error, Some(detail));
        return;
    }
    bot.set_status(Status::Connecting, None);
    let stopped = Arc::new(AtomicBool::new(false));
    let shards = Arc::new(Mutex::new(None));
    let task = tokio::spawn(run(state.clone(), token, stopped.clone(), shards.clone()));
    *running = Some(Running {
        stopped,
        shards,
        task,
    });
}

async fn stop(state: &AppState) {
    let bot = state.bot();
    let mut running = bot.running.lock().await;
    shut_down(running.take()).await;
    bot.set_status(Status::Off, None);
}

async fn shut_down(running: Option<Running>) {
    let Some(running) = running else { return };
    running.stopped.store(true, Ordering::SeqCst);
    let shards = lock(&running.shards).take();
    if let Some(shards) = shards {
        shards.shutdown_all().await;
    }
    running.task.abort();
}

/// Keeps the bot connected until it is stopped or Discord rejects the token.
async fn run(
    state: AppState,
    token: String,
    stopped: Arc<AtomicBool>,
    shards: Arc<Mutex<Option<Arc<ShardManager>>>>,
) {
    loop {
        let handler = Handler {
            state: state.clone(),
            stopped: stopped.clone(),
        };
        let result = match serenity::Client::builder(&token, GatewayIntents::GUILDS)
            .event_handler(handler)
            .await
        {
            Ok(mut client) => {
                *lock(&shards) = Some(client.shard_manager.clone());
                client.start().await
            }
            Err(e) => Err(e),
        };
        if stopped.load(Ordering::SeqCst) {
            return;
        }
        if result.as_ref().is_err_and(is_rejected) {
            let detail = format!("Discord rejected the bot token. Check {TOKEN_KEY}.");
            log(&state, true, detail.clone()).await;
            state.bot().set_status(Status::Error, Some(detail));
            return;
        }
        let reason = result.map_or_else(|e| e.to_string(), |()| "Connection closed".into());
        log(&state, true, format!("Disconnected: {reason}. Retrying.")).await;
        state
            .bot()
            .set_status(Status::Connecting, Some("Retrying shortly.".into()));
        tokio::time::sleep(RETRY_DELAY).await;
    }
}

fn is_rejected(error: &serenity::Error) -> bool {
    match error {
        serenity::Error::Gateway(e) => matches!(
            e,
            GatewayError::InvalidAuthentication
                | GatewayError::InvalidGatewayIntents
                | GatewayError::DisallowedGatewayIntents
        ),
        serenity::Error::Http(e) => e.status_code().is_some_and(|code| code.as_u16() == 401),
        _ => false,
    }
}

struct Handler {
    state: AppState,
    stopped: Arc<AtomicBool>,
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        {
            let mut live = lock(&self.state.bot().live);
            live.status = Status::Online;
            live.detail = None;
            live.session = Some(Session {
                name: ready.user.name.clone(),
                application_id: ready.application.id.get(),
                connected_at: Instant::now(),
                http: ctx.http.clone(),
                cache: ctx.cache.clone(),
            });
        }
        log(
            &self.state,
            false,
            format!("Connected as {}.", ready.user.name),
        )
        .await;
        register_commands(&self.state, &ctx.http).await;
    }

    async fn shard_stage_update(&self, _: Context, event: ShardStageUpdateEvent) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let mut live = lock(&self.state.bot().live);
        // The session is kept through short drops, which resume without `ready`.
        if live.session.is_some() {
            live.status = if event.new == ConnectionStage::Connected {
                Status::Online
            } else {
                Status::Connecting
            };
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        let Interaction::Command(command) = interaction else {
            return;
        };
        let enabled = enabled_commands(&self.state).await.unwrap_or_default();
        let reply = if !enabled.contains(&command.data.name) {
            "This command is turned off.".to_owned()
        } else {
            match command.data.name.as_str() {
                "ping" => "Pong!".to_owned(),
                "status" => {
                    let uptime = self
                        .state
                        .bot()
                        .session()
                        .map_or(0, |s| s.connected_at.elapsed().as_secs());
                    format!(
                        "Mono Trader is online. Bot connected for {}h {}m.",
                        uptime / 3600,
                        uptime / 60 % 60
                    )
                }
                _ => "Unknown command.".to_owned(),
            }
        };
        let message = CreateInteractionResponseMessage::new()
            .content(reply)
            .ephemeral(true);
        if let Err(e) = command
            .create_response(&ctx.http, CreateInteractionResponse::Message(message))
            .await
        {
            log(
                &self.state,
                true,
                format!("Could not answer /{}: {e}", command.data.name),
            )
            .await;
        }
    }
}

async fn enabled_commands(state: &AppState) -> Result<Vec<String>, ApiError> {
    let disabled = state
        .db(|db| {
            db.prepare("SELECT name FROM bot_disabled_commands")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()
        })
        .await?;
    Ok(COMMANDS
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .filter(|name| !disabled.contains(name))
        .collect())
}

async fn register_commands(state: &AppState, http: &Http) {
    let Ok(enabled) = enabled_commands(state).await else {
        return;
    };
    let commands = COMMANDS
        .iter()
        .filter(|(name, _)| enabled.iter().any(|e| e == name))
        .map(|(name, description)| CreateCommand::new(*name).description(*description))
        .collect();
    if let Err(e) = Command::set_global_commands(http, commands).await {
        log(state, true, format!("Could not update slash commands: {e}")).await;
    }
}

async fn send(http: &Http, channel: ChannelId, text: &str) -> serenity::Result<()> {
    // Empty allowed mentions stop text from pinging @everyone, roles or users.
    let message = CreateMessage::new()
        .content(text)
        .allowed_mentions(CreateAllowedMentions::new());
    channel.send_message(http, message).await.map(|_| ())
}

#[derive(Clone, Copy)]
pub enum Alert {
    Signup,
    AccountChange,
}

/// Posts to the alert channel in the background, if that alert is turned on.
pub fn alert(state: &AppState, kind: Alert, text: String) {
    let Some(session) = state.bot().session() else {
        return;
    };
    let state = state.clone();
    tokio::spawn(async move {
        let Ok(alerts) = load_alerts(&state).await else {
            return;
        };
        let wanted = match kind {
            Alert::Signup => alerts.signups,
            Alert::AccountChange => alerts.account_changes,
        };
        let channel = alerts.channel_id.and_then(|id| id.parse().ok());
        let (true, Some(channel)) = (wanted, channel) else {
            return;
        };
        if let Err(e) = send(&session.http, channel, &text).await {
            log(&state, true, format!("Could not send an alert: {e}")).await;
        }
    });
}

async fn log(state: &AppState, is_error: bool, message: String) {
    // A failure to log is already reported by `db`.
    let _ = state
        .db(move |db| {
            db.execute(
                "INSERT INTO bot_log (at, is_error, message) VALUES (?1, ?2, ?3)",
                params![now(), is_error, message],
            )?;
            db.execute(
                "DELETE FROM bot_log WHERE id <= (SELECT max(id) FROM bot_log) - 200",
                [],
            )
        })
        .await;
}

/// Added to the admin router, which restricts these to admins.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/bot", get(overview).put(set_enabled))
        .route(
            "/bot/messages",
            // 2000 characters can exceed the default limit when they are emoji.
            post(send_message).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route("/bot/commands/{name}", put(set_command))
        .route("/bot/alerts", put(set_alerts))
}

#[derive(Serialize)]
struct Overview {
    enabled: bool,
    status: Status,
    detail: Option<String>,
    name: Option<String>,
    invite_url: Option<String>,
    channels: Vec<Channel>,
    commands: Vec<CommandInfo>,
    alerts: Alerts,
    log: Vec<LogEntry>,
}

/// Ids are strings because they do not fit in a JavaScript number.
#[derive(Serialize)]
struct Channel {
    id: String,
    name: String,
    server: String,
}

#[derive(Serialize)]
struct CommandInfo {
    name: &'static str,
    description: &'static str,
    enabled: bool,
}

#[derive(Serialize, Deserialize)]
struct Alerts {
    channel_id: Option<String>,
    signups: bool,
    account_changes: bool,
}

#[derive(Serialize)]
struct LogEntry {
    id: i64,
    at: i64,
    is_error: bool,
    message: String,
}

fn channels(session: &Session) -> Vec<Channel> {
    let mut found = Vec::new();
    for guild_id in session.cache.guilds() {
        let Some(guild) = session.cache.guild(guild_id) else {
            continue;
        };
        for channel in guild.channels.values() {
            if matches!(channel.kind, ChannelType::Text | ChannelType::News) {
                found.push(Channel {
                    id: channel.id.to_string(),
                    name: channel.name.clone(),
                    server: guild.name.clone(),
                });
            }
        }
    }
    found.sort_by(|a, b| (&a.server, &a.name).cmp(&(&b.server, &b.name)));
    found
}

async fn load_alerts(state: &AppState) -> Result<Alerts, ApiError> {
    state
        .db(|db| {
            db.query_row(
                "SELECT alert_channel_id, alert_signups, alert_account_changes FROM bot_settings",
                [],
                |r| {
                    Ok(Alerts {
                        channel_id: r.get(0)?,
                        signups: r.get(1)?,
                        account_changes: r.get(2)?,
                    })
                },
            )
        })
        .await
}

async fn overview(State(state): State<AppState>) -> Result<Json<Overview>, ApiError> {
    let alerts = load_alerts(&state).await?;
    let enabled_names = enabled_commands(&state).await?;
    let (enabled, log) = state
        .db(|db| {
            let enabled = db.query_row("SELECT enabled FROM bot_settings", [], |r| r.get(0))?;
            let log = db
                .prepare("SELECT id, at, is_error, message FROM bot_log ORDER BY id DESC LIMIT 50")?
                .query_map([], |r| {
                    Ok(LogEntry {
                        id: r.get(0)?,
                        at: r.get(1)?,
                        is_error: r.get(2)?,
                        message: r.get(3)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            Ok((enabled, log))
        })
        .await?;
    let (status, detail, session) = {
        let live = lock(&state.bot().live);
        (live.status, live.detail.clone(), live.session.clone())
    };
    Ok(Json(Overview {
        enabled,
        status,
        detail,
        invite_url: session.as_ref().map(|s| {
            format!(
                "https://discord.com/oauth2/authorize?client_id={}&scope=bot+applications.commands&permissions={INVITE_PERMISSIONS}",
                s.application_id
            )
        }),
        channels: session.as_ref().map(channels).unwrap_or_default(),
        name: session.map(|s| s.name),
        commands: COMMANDS
            .iter()
            .map(|(name, description)| CommandInfo {
                name,
                description,
                enabled: enabled_names.iter().any(|e| e == name),
            })
            .collect(),
        alerts,
        log,
    }))
}

#[derive(Deserialize)]
struct Toggle {
    enabled: bool,
}

async fn set_enabled(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Json(Toggle { enabled }): Json<Toggle>,
) -> Result<StatusCode, ApiError> {
    state
        .db(move |db| db.execute("UPDATE bot_settings SET enabled = ?1", [enabled]))
        .await?;
    let action = if enabled { "on" } else { "off" };
    log(
        &state,
        false,
        format!("Turned {action} by {}.", actor.username),
    )
    .await;
    if enabled {
        start(&state).await;
    } else {
        stop(&state).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct NewMessage {
    channel_id: String,
    content: String,
}

async fn send_message(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Json(input): Json<NewMessage>,
) -> Result<StatusCode, ApiError> {
    let content = input.content.trim();
    if !(1..=MAX_MESSAGE_CHARS).contains(&content.chars().count()) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Message must be 1-2000 characters.",
        ));
    }
    let session = state.bot().session().ok_or(ApiError(
        StatusCode::CONFLICT,
        "The bot is not connected to Discord.",
    ))?;
    let channel = channels(&session)
        .into_iter()
        .find(|c| c.id == input.channel_id)
        .ok_or(ApiError(
            StatusCode::NOT_FOUND,
            "The bot can no longer see that channel.",
        ))?;
    let id = channel.id.parse().map_err(crate::auth::internal)?;
    if let Err(e) = send(&session.http, id, content).await {
        log(
            &state,
            true,
            format!("Could not send to #{}: {e}", channel.name),
        )
        .await;
        return Err(ApiError(
            StatusCode::BAD_GATEWAY,
            "Discord did not accept the message. See the activity log.",
        ));
    }
    let mut entry = format!("{} sent a message to #{}", actor.username, channel.name);
    let _ = write!(entry, " in {}.", channel.server);
    log(&state, false, entry).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_command(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(Toggle { enabled }): Json<Toggle>,
) -> Result<StatusCode, ApiError> {
    if !COMMANDS.iter().any(|(known, _)| *known == name) {
        return Err(ApiError(StatusCode::NOT_FOUND, "Unknown command."));
    }
    state
        .db(move |db| {
            db.execute(
                if enabled {
                    "DELETE FROM bot_disabled_commands WHERE name = ?1"
                } else {
                    "INSERT INTO bot_disabled_commands (name) VALUES (?1) ON CONFLICT DO NOTHING"
                },
                [name],
            )
        })
        .await?;
    if let Some(session) = state.bot().session() {
        register_commands(&state, &session.http).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn set_alerts(
    State(state): State<AppState>,
    Json(input): Json<Alerts>,
) -> Result<StatusCode, ApiError> {
    // While the bot is off its channels are unknown, but the saved one is fine.
    if input.channel_id.is_some() && input.channel_id != load_alerts(&state).await?.channel_id {
        let visible = state.bot().session().is_some_and(|session| {
            channels(&session)
                .iter()
                .any(|c| Some(&c.id) == input.channel_id.as_ref())
        });
        if !visible {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "The bot can no longer see that channel.",
            ));
        }
    }
    state
        .db(move |db| {
            db.execute(
                "UPDATE bot_settings SET alert_channel_id = ?1, alert_signups = ?2,
                 alert_account_changes = ?3",
                params![input.channel_id, input.signups, input.account_changes],
            )
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
