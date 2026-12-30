use anyhow::{Context, Result, anyhow};
use rand::RngExt;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::{debug, warn};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersTournamentsResponse {
    #[serde(default)]
    pub years: Vec<String>,
    #[serde(default)]
    pub by_year: HashMap<String, Vec<FeathersTournamentSummary>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersTournamentSummary {
    pub id: i64,
    pub name: String,
    #[serde(rename = "type", default)]
    pub tournament_type: Option<String>,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersTournamentDetail {
    pub id: i64,
    pub name: String,
    #[serde(rename = "type", default)]
    pub tournament_type: Option<String>,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub venues: Vec<FeathersVenue>,
    #[serde(default)]
    pub events: Vec<FeathersTournamentEvent>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersVenue {
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersTournamentEvent {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub age_group: String,
    #[serde(default)]
    pub players: Vec<FeathersEventPlayer>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersEventPlayer {
    #[serde(default)]
    pub player_id: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub wins: i32,
    #[serde(default)]
    pub losses: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersPlayerProfile {
    pub usab_id: String,
    pub name: String,
    #[serde(default)]
    pub clubs: Vec<String>,
    #[serde(default)]
    pub states: Vec<String>,
    #[serde(default)]
    pub est_birth_year: Option<i32>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub inactive: bool,
    #[serde(default)]
    pub alumni: bool,
    #[serde(default)]
    pub tournaments: Vec<FeathersPlayerTournament>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersPlayerTournament {
    pub tournament_id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(rename = "type", default)]
    pub tournament_type: Option<String>,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub events: Vec<FeathersPlayerEvent>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersPlayerEvent {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub age_group: String,
    #[serde(default)]
    pub matches: Vec<FeathersPlayerMatch>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FeathersPlayerMatch {
    #[serde(default)]
    pub event_type: String,
    #[serde(default)]
    pub round: String,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub score: String,
    #[serde(default)]
    pub opponent: String,
    #[serde(default)]
    pub opponent_names: Vec<String>,
    #[serde(default)]
    pub opponent_ids: Vec<String>,
    #[serde(default)]
    pub opponent_countries: Vec<String>,
    #[serde(default)]
    pub partner: String,
    #[serde(default)]
    pub partner_id: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub duration_minutes: Option<i32>,
}

/// Polite rate-limited HTTP client for `16feathers.org` (2-3 req/sec with jitter & backoff).
#[derive(Clone)]
pub struct FeathersClient {
    base_url: String,
    http: reqwest::Client,
    min_interval: Duration,
    jitter_max_ms: u64,
    next_slot: Arc<Mutex<Instant>>,
}

impl FeathersClient {
    pub fn new(
        base_url: impl Into<String>,
        min_interval: Duration,
        jitter_max_ms: u64,
    ) -> Result<Self> {
        let user_agent = format!(
            "badminton-openskill/{} (+https://github.com/markovarghese/badminton-openskill)",
            env!("CARGO_PKG_VERSION")
        );
        let http = reqwest::Client::builder()
            .user_agent(user_agent)
            .timeout(Duration::from_secs(30))
            .build()
            .context("failed to build reqwest client")?;

        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
            min_interval,
            jitter_max_ms,
            next_slot: Arc::new(Mutex::new(Instant::now())),
        })
    }

    /// Standard polite client (~2.5 req/sec with up to 100ms jitter).
    pub fn polite(base_url: impl Into<String>) -> Result<Self> {
        Self::new(base_url, Duration::from_millis(380), 100)
    }

    /// Unthrottled client for local mocked HTTP tests.
    pub fn fast_for_test(base_url: impl Into<String>) -> Result<Self> {
        Self::new(base_url, Duration::from_millis(0), 0)
    }

    async fn wait_rate_limit(&self) {
        if self.min_interval.is_zero() {
            return;
        }
        let sleep_until = {
            let mut slot = self.next_slot.lock().await;
            let now = Instant::now();
            let scheduled = if *slot > now { *slot } else { now };
            let jitter = if self.jitter_max_ms > 0 {
                Duration::from_millis(rand::rng().random_range(0..=self.jitter_max_ms))
            } else {
                Duration::ZERO
            };
            *slot = scheduled + self.min_interval + jitter;
            scheduled
        };
        let now = Instant::now();
        if sleep_until > now {
            tokio::time::sleep(sleep_until - now).await;
        }
    }

    async fn get_text(&self, path: &str) -> Result<String> {
        let url = format!("{}{}", self.base_url, path);
        let mut backoff = Duration::from_secs(1);

        for attempt in 1..=4 {
            self.wait_rate_limit().await;
            debug!(url = %url, attempt, "fetching 16feathers endpoint");
            let resp = self.http.get(&url).send().await;
            match resp {
                Ok(r) if r.status().is_success() => {
                    return r
                        .text()
                        .await
                        .with_context(|| format!("reading body from {url}"));
                }
                Ok(r)
                    if r.status() == StatusCode::TOO_MANY_REQUESTS
                        || r.status().is_server_error() =>
                {
                    let status = r.status();
                    if attempt == 4 {
                        return Err(anyhow!("HTTP {status} from {url} after {attempt} attempts"));
                    }
                    warn!(url = %url, %status, backoff_secs = backoff.as_secs(), "transient HTTP error; backing off");
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                }
                Ok(r) => {
                    return Err(anyhow!("HTTP {} from {}", r.status(), url));
                }
                Err(e) => {
                    if attempt == 4 {
                        return Err(e).with_context(|| format!("request to {url} failed"));
                    }
                    warn!(url = %url, error = %e, "network error; retrying");
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                }
            }
        }
        Err(anyhow!("exhausted retries for {url}"))
    }

    pub async fn fetch_db_mtime(&self) -> Result<String> {
        Ok(self.get_text("/api/db-mtime").await?.trim().to_string())
    }

    pub async fn fetch_tournaments(&self) -> Result<FeathersTournamentsResponse> {
        let txt = self.get_text("/api/tournaments").await?;
        serde_json::from_str(&txt).context("deserializing /api/tournaments")
    }

    pub async fn fetch_tournament(&self, tournament_id: i64) -> Result<FeathersTournamentDetail> {
        let txt = self
            .get_text(&format!("/api/tournament/{tournament_id}"))
            .await?;
        serde_json::from_str(&txt)
            .with_context(|| format!("deserializing /api/tournament/{tournament_id}"))
    }

    pub async fn fetch_player(&self, usab_id: &str) -> Result<FeathersPlayerProfile> {
        let txt = self.get_text(&format!("/api/player/{usab_id}")).await?;
        serde_json::from_str(&txt).with_context(|| format!("deserializing /api/player/{usab_id}"))
    }
}
