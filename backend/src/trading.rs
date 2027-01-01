//! Shows the Tradier brokerage account that the trading bot will trade with.
//!
//! Settings are read from the env file on every request, so a new key applies
//! without a restart. The key itself is never sent to the browser.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use axum::{Json, Router, extract::State, http::header, routing::get};
use serde::Serialize;
use serde_json::Value;

use crate::auth::AppState;

const KEY: &str = "TRADIER_API_KEY";
const ACCOUNT: &str = "TRADIER_ACCOUNT_ID";
const ENVIRONMENT: &str = "TRADIER_ENVIRONMENT";
/// Only for tests, which point this at a stand-in for Tradier.
const API_URL: &str = "TRADIER_API_URL";
const MAX_ORDERS: usize = 20;

pub struct Trading {
    env_file: PathBuf,
    client: reqwest::Client,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum Environment {
    Sandbox,
    Live,
}

impl Environment {
    fn url(self) -> &'static str {
        match self {
            Self::Sandbox => "https://sandbox.tradier.com/v1",
            Self::Live => "https://api.tradier.com/v1",
        }
    }
}

struct Config {
    key: String,
    account: Option<String>,
    environment: Environment,
    url: String,
}

#[derive(Default, Serialize)]
pub struct Overview {
    environment: Option<Environment>,
    problem: Option<String>,
    account: Option<Account>,
    balances: Option<Balances>,
    positions: Vec<Position>,
    orders: Vec<Order>,
}

#[derive(Serialize)]
struct Account {
    number: String,
    kind: String,
    status: String,
}

#[derive(Serialize)]
struct Balances {
    total_equity: Option<f64>,
    total_cash: Option<f64>,
    market_value: Option<f64>,
    buying_power: Option<f64>,
}

#[derive(Serialize)]
struct Position {
    symbol: String,
    quantity: Option<f64>,
    cost_basis: Option<f64>,
    acquired: String,
}

#[derive(Serialize)]
struct Order {
    id: String,
    created: String,
    symbol: String,
    side: String,
    kind: String,
    quantity: Option<f64>,
    price: Option<f64>,
    status: String,
}

impl Trading {
    pub fn new(env_file: PathBuf) -> Self {
        Self {
            env_file,
            // A proxy would see the API key.
            client: reqwest::Client::builder()
                .no_proxy()
                .build()
                .expect("HTTP client"),
        }
    }

    fn config(&self) -> (Option<Environment>, Result<Config, String>) {
        let vars: HashMap<String, String> = dotenvy::from_path_iter(&self.env_file)
            .map(|vars| {
                vars.flatten()
                    .map(|(k, v)| (k, v.trim().to_owned()))
                    .filter(|(_, v)| !v.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let environment = match vars.get(ENVIRONMENT).map(String::as_str) {
            None | Some("sandbox") => Environment::Sandbox,
            Some("live") => Environment::Live,
            Some(_) => {
                return (None, Err(format!("{ENVIRONMENT} must be sandbox or live.")));
            }
        };
        let Some(key) = vars.get(KEY).cloned() else {
            return (
                Some(environment),
                Err(format!("{KEY} is not set in the env file.")),
            );
        };
        let url = vars
            .get(API_URL)
            .cloned()
            .unwrap_or_else(|| environment.url().to_owned());
        let account = vars.get(ACCOUNT).cloned();
        (
            Some(environment),
            Ok(Config {
                key,
                account,
                environment,
                url,
            }),
        )
    }

    pub async fn overview(&self) -> Overview {
        let (environment, config) = self.config();
        let mut overview = Overview {
            environment,
            ..Overview::default()
        };
        let result = match config {
            Ok(config) => self.fill(&config, &mut overview).await,
            Err(problem) => Err(problem),
        };
        overview.problem = result.err();
        overview
    }

    async fn fill(&self, config: &Config, overview: &mut Overview) -> Result<(), String> {
        let profile = self.get(config, "/user/profile").await?;
        let accounts = list(&profile["profile"]["account"]);
        let chosen = match &config.account {
            Some(wanted) => accounts
                .into_iter()
                .find(|a| text(a, "account_number") == *wanted)
                .ok_or_else(|| format!("{ACCOUNT} is not one of this key's accounts."))?,
            None => accounts
                .into_iter()
                .next()
                .ok_or("This Tradier key has no accounts.")?,
        };
        let number = text(chosen, "account_number");
        overview.account = Some(Account {
            number: number.clone(),
            kind: text(chosen, "type"),
            status: text(chosen, "status"),
        });

        let [balances, positions, orders] =
            ["balances", "positions", "orders"].map(|what| format!("/accounts/{number}/{what}"));
        let (balances, positions, orders) = tokio::try_join!(
            self.get(config, &balances),
            self.get(config, &positions),
            self.get(config, &orders),
        )?;

        let b = &balances["balances"];
        overview.balances = Some(Balances {
            total_equity: number_at(b, "total_equity"),
            total_cash: number_at(b, "total_cash"),
            market_value: number_at(b, "market_value"),
            buying_power: number_at(&b["margin"], "stock_buying_power")
                .or_else(|| number_at(&b["pdt"], "stock_buying_power"))
                .or_else(|| number_at(&b["cash"], "cash_available")),
        });
        overview.positions = list(&positions["positions"]["position"])
            .into_iter()
            .map(|p| Position {
                symbol: text(p, "symbol"),
                quantity: number_at(p, "quantity"),
                cost_basis: number_at(p, "cost_basis"),
                acquired: text(p, "date_acquired"),
            })
            .collect();
        let mut orders: Vec<Order> = list(&orders["orders"]["order"])
            .into_iter()
            .map(|o| Order {
                id: text(o, "id"),
                created: text(o, "create_date"),
                symbol: text(o, "symbol"),
                side: text(o, "side"),
                kind: text(o, "type"),
                quantity: number_at(o, "quantity"),
                price: number_at(o, "avg_fill_price")
                    .filter(|p| *p > 0.0)
                    .or_else(|| number_at(o, "price")),
                status: text(o, "status"),
            })
            .collect();
        orders.sort_by(|a, b| b.created.cmp(&a.created));
        orders.truncate(MAX_ORDERS);
        overview.orders = orders;
        Ok(())
    }

    async fn get(&self, config: &Config, path: &str) -> Result<Value, String> {
        let response = self
            .client
            .get(format!("{}{path}", config.url))
            .bearer_auth(&config.key)
            .header(header::ACCEPT, "application/json")
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|_| "Could not reach Tradier. Please try again.".to_owned())?;
        let status = response.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            let kind = match config.environment {
                Environment::Sandbox => "sandbox",
                Environment::Live => "live",
            };
            return Err(format!(
                "Tradier rejected {KEY}. Check that it is a {kind} key, or change {ENVIRONMENT}."
            ));
        }
        if !status.is_success() {
            return Err(format!("Tradier returned an error ({status})."));
        }
        let body = response
            .bytes()
            .await
            .map_err(|_| "Could not reach Tradier. Please try again.".to_owned())?;
        serde_json::from_slice(&body)
            .map_err(|_| "Tradier sent a reply that could not be read.".into())
    }
}

/// Tradier sends one item as an object, several as an array and none as "null".
fn list(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(_) => vec![value],
        _ => Vec::new(),
    }
}

fn text(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn number_at(value: &Value, key: &str) -> Option<f64> {
    value[key].as_f64()
}

/// Added to the admin router, which restricts these to admins.
pub fn router() -> Router<AppState> {
    Router::new().route("/trading", get(overview))
}

async fn overview(State(state): State<AppState>) -> Json<Overview> {
    Json(state.trading().overview().await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Path, http::HeaderMap, http::StatusCode, response::IntoResponse};
    use serde_json::json;

    /// A stand-in for Tradier that accepts only `good-key` and has two accounts.
    async fn fake_tradier() -> String {
        fn authorized(headers: &HeaderMap) -> bool {
            headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                == Some("Bearer good-key")
        }
        let app = Router::new()
            .route(
                "/user/profile",
                get(|headers: HeaderMap| async move {
                    if !authorized(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    Json(json!({ "profile": { "account": [
                        { "account_number": "VA111", "type": "margin", "status": "active" },
                        { "account_number": "VA222", "type": "cash", "status": "active" }
                    ]}}))
                    .into_response()
                }),
            )
            .route(
                "/accounts/{number}/{what}",
                get(|Path((number, what)): Path<(String, String)>| async move {
                    Json(match (number.as_str(), what.as_str()) {
                        ("VA111", "balances") => json!({ "balances": {
                            "total_equity": 1500.5, "total_cash": 500.5, "market_value": 1000,
                            "margin": { "stock_buying_power": 3001 }
                        }}),
                        ("VA111", "positions") => json!({ "positions": { "position": {
                            "symbol": "AAPL", "quantity": 5, "cost_basis": 900,
                            "date_acquired": "2026-12-01T14:30:00.000Z"
                        }}}),
                        ("VA111", "orders") => json!({ "orders": { "order": [
                            { "id": 1, "create_date": "2026-12-01T14:30:00.000Z", "symbol": "AAPL",
                              "side": "buy", "type": "market", "quantity": 5,
                              "avg_fill_price": 180, "status": "filled" },
                            { "id": 2, "create_date": "2026-12-02T14:30:00.000Z", "symbol": "SPY",
                              "side": "buy", "type": "limit", "quantity": 1, "price": 400,
                              "avg_fill_price": 0, "status": "open" }
                        ]}}),
                        ("VA222", "balances") => json!({ "balances": {
                            "total_equity": 10, "cash": { "cash_available": 7 }
                        }}),
                        _ => json!({ "positions": "null", "orders": "null" }),
                    })
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    fn trading_with(env: &str) -> (Trading, PathBuf) {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).unwrap();
        let name: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let file = std::env::temp_dir().join(format!("mono-trading-{name}.env"));
        std::fs::write(&file, env).unwrap();
        (Trading::new(file.clone()), file)
    }

    async fn overview_for(env: &str) -> Value {
        let (trading, file) = trading_with(env);
        let overview = serde_json::to_value(trading.overview().await).unwrap();
        std::fs::remove_file(file).unwrap();
        overview
    }

    #[tokio::test]
    async fn missing_or_bad_settings_are_explained_without_calling_tradier() {
        let cases = [
            ("", Some("sandbox"), "TRADIER_API_KEY is not set"),
            (
                "TRADIER_ENVIRONMENT=live\n",
                Some("live"),
                "TRADIER_API_KEY is not set",
            ),
            (
                "TRADIER_ENVIRONMENT=paper\n",
                None,
                "must be sandbox or live",
            ),
        ];
        for (env, environment, problem) in cases {
            let overview = overview_for(env).await;
            assert_eq!(overview["environment"].as_str(), environment, "{env}");
            assert!(
                overview["problem"].as_str().unwrap().contains(problem),
                "{env}"
            );
            assert_eq!(overview["account"], Value::Null);
        }
    }

    #[tokio::test]
    async fn shows_the_first_account_newest_orders_first() {
        let url = fake_tradier().await;
        let overview = overview_for(&format!(
            "TRADIER_API_KEY=good-key\nTRADIER_API_URL={url}\n"
        ))
        .await;
        assert_eq!(overview["problem"], Value::Null);
        assert_eq!(overview["environment"], "sandbox");
        assert_eq!(overview["account"]["number"], "VA111");
        assert_eq!(overview["balances"]["total_equity"], 1500.5);
        assert_eq!(overview["balances"]["buying_power"], 3001.0);
        assert_eq!(overview["positions"][0]["symbol"], "AAPL");
        assert_eq!(overview["positions"][0]["quantity"], 5.0);
        let orders = overview["orders"].as_array().unwrap();
        assert_eq!(orders.len(), 2);
        assert_eq!(orders[0]["symbol"], "SPY");
        assert_eq!(orders[0]["price"], 400.0);
        assert_eq!(orders[1]["price"], 180.0);
    }

    #[tokio::test]
    async fn uses_the_chosen_account_and_handles_empty_lists() {
        let url = fake_tradier().await;
        let env =
            format!("TRADIER_API_KEY=good-key\nTRADIER_API_URL={url}\nTRADIER_ACCOUNT_ID=VA222\n");
        let overview = overview_for(&env).await;
        assert_eq!(overview["problem"], Value::Null);
        assert_eq!(overview["account"]["kind"], "cash");
        assert_eq!(overview["balances"]["buying_power"], 7.0);
        assert_eq!(overview["positions"], json!([]));
        assert_eq!(overview["orders"], json!([]));

        let env =
            format!("TRADIER_API_KEY=good-key\nTRADIER_API_URL={url}\nTRADIER_ACCOUNT_ID=VA999\n");
        let overview = overview_for(&env).await;
        assert!(
            overview["problem"]
                .as_str()
                .unwrap()
                .contains("TRADIER_ACCOUNT_ID")
        );
    }

    #[tokio::test]
    async fn reports_a_rejected_key_or_unreachable_tradier() {
        let url = fake_tradier().await;
        let overview =
            overview_for(&format!("TRADIER_API_KEY=bad-key\nTRADIER_API_URL={url}\n")).await;
        assert!(overview["problem"].as_str().unwrap().contains("rejected"));
        assert_eq!(overview["account"], Value::Null);

        let overview =
            overview_for("TRADIER_API_KEY=good-key\nTRADIER_API_URL=http://127.0.0.1:9\n").await;
        assert!(
            overview["problem"]
                .as_str()
                .unwrap()
                .contains("Could not reach")
        );
    }
}
