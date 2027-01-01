use crate::cache::RankingsCache;
use axum::Json;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use domain::{
    Discipline, MatchSource, MatchStatus, OpenSkillConfig, RatingSet, WinnerSide, us_central_today,
};
use ratings::{
    ExpectedScoreProjection, ModelValidationSummary, PRODUCTION_MODEL_VALIDATION, Rating, ordinal,
    predict_draw, predict_win, project_expected_scores, rate_plackett_luce,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use tokio::sync::RwLock;

const MAX_SEARCH_QUERY_CHARS: usize = 200;

/// Query extractor that returns structured `{ "error": ... }` JSON on deserialization failure.
pub struct ApiQuery<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(val)) => Ok(ApiQuery(val)),
            Err(rej) => Err(ApiError::bad_request(rej.body_text())),
        }
    }
}

/// JSON extractor that returns structured `{ "error": ... }` JSON on malformed/oversized payloads.
pub struct ApiJson<T>(pub T);

impl<T, S> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(val)) => Ok(ApiJson(val)),
            Err(rej) => Err(ApiError {
                status: rej.status(),
                message: rej.body_text(),
            }),
        }
    }
}

/// Source of the current calendar date (injectable so tests can pin or advance it).
pub type DateClock = Arc<dyn Fn() -> NaiveDate + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    pub cache: Arc<RwLock<Arc<RankingsCache>>>,
    pub app_version: String,
    pub git_sha: String,
    pub clock: DateClock,
}

impl AppState {
    /// State whose calendar day follows US Central Time.
    pub fn new(cache: Arc<RankingsCache>, app_version: String, git_sha: String) -> Self {
        Self {
            cache: Arc::new(RwLock::new(cache)),
            app_version,
            git_sha,
            clock: Arc::new(us_central_today),
        }
    }

    pub fn with_clock(mut self, clock: DateClock) -> Self {
        self.clock = clock;
        self
    }

    /// Today in US Central Time, used for age groups (not for ratings).
    pub fn today(&self) -> NaiveDate {
        (self.clock)()
    }

    pub async fn snapshot(&self) -> Arc<RankingsCache> {
        self.cache.read().await.clone()
    }

    pub async fn swap_cache(&self, new_cache: Arc<RankingsCache>) {
        let mut guard = self.cache.write().await;
        *guard = new_cache;
    }
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({ "error": self.message })),
        )
            .into_response()
    }
}

#[derive(Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub app_version: String,
    pub git_sha: String,
    pub cache_loaded: bool,
    pub players_count: usize,
    pub matches_count: usize,
    pub last_sync_at: Option<DateTime<Utc>>,
}

pub async fn health_handler(State(state): State<AppState>) -> Json<HealthResponse> {
    let cache = state.snapshot().await;
    Json(HealthResponse {
        status: "ok",
        app_version: state.app_version.clone(),
        git_sha: state.git_sha.clone(),
        cache_loaded: true,
        players_count: cache.players.len(),
        matches_count: cache.matches_by_id.len(),
        last_sync_at: cache.sync_state.last_sync_completed_at,
    })
}

#[derive(Serialize)]
pub struct MetaFacets {
    pub clubs: Vec<String>,
    pub states: Vec<String>,
    pub age_groups: Vec<String>,
}

#[derive(Serialize)]
pub struct MetaResponse {
    /// Latest rated USAB match date, which live USAB ratings are projected to.
    pub as_of_date: NaiveDate,
    /// Same for the combined club set.
    pub club_as_of_date: NaiveDate,
    pub app_version: String,
    pub git_sha: String,
    pub openskill: OpenSkillConfig,
    pub model_validation: ModelValidationSummary,
    pub facets: MetaFacets,
    pub feathers_db_mtime: Option<String>,
    pub csv_bundle_hash: Option<String>,
    pub last_sync_started_at: Option<DateTime<Utc>>,
    pub last_sync_completed_at: Option<DateTime<Utc>>,
    pub last_recompute_duration_ms: Option<i64>,
    pub cache_loaded_at: DateTime<Utc>,
    pub players_count: usize,
    pub matches_count: usize,
    pub club_matches_count: usize,
}

pub async fn meta_handler(State(state): State<AppState>) -> Json<MetaResponse> {
    let cache = state.snapshot().await;
    Json(MetaResponse {
        as_of_date: cache.as_of_date(RatingSet::Usab),
        club_as_of_date: cache.as_of_date(RatingSet::Club),
        app_version: state.app_version.clone(),
        git_sha: state.git_sha.clone(),
        openskill: cache.openskill_config.clone(),
        model_validation: PRODUCTION_MODEL_VALIDATION,
        facets: MetaFacets {
            clubs: cache.facet_clubs.clone(),
            states: cache.facet_states.clone(),
            age_groups: cache.facet_age_groups(state.today().year()),
        },
        feathers_db_mtime: cache.sync_state.feathers_db_mtime.clone(),
        csv_bundle_hash: cache.sync_state.csv_bundle_hash.clone(),
        last_sync_started_at: cache.sync_state.last_sync_started_at,
        last_sync_completed_at: cache.sync_state.last_sync_completed_at,
        last_recompute_duration_ms: cache.sync_state.last_recompute_duration_ms,
        cache_loaded_at: cache.loaded_at,
        players_count: cache.players.len(),
        matches_count: cache.matches_by_id.len(),
        club_matches_count: cache.club_matches_count,
    })
}

#[derive(Debug, Deserialize)]
pub struct RankingsQuery {
    pub set: Option<String>,
    pub discipline: Option<String>,
    pub gender: Option<String>,
    pub age_group: Option<String>,
    pub club: Option<String>,
    pub state: Option<String>,
    pub include_provisional: Option<bool>,
    pub include_international: Option<bool>,
    pub q: Option<String>,
    pub page: Option<usize>,
    pub page_size: Option<usize>,
}

#[derive(Serialize)]
pub struct RankingRowDto {
    pub rank_overall: i32,
    pub filtered_rank: usize,
    pub player_id: i64,
    pub player_key: String,
    pub player_url: String,
    pub usab_id: Option<String>,
    pub feathers_url: Option<String>,
    pub name: String,
    pub gender: Option<String>,
    pub clubs: Vec<String>,
    pub states: Vec<String>,
    pub age_group: String,
    pub country: Option<String>,
    pub is_international: bool,
    pub is_provisional: bool,
    pub ordinal: f64,
    pub mu: f64,
    pub sigma: f64,
    pub matches_played: i32,
    pub wins: i32,
    pub losses: i32,
    pub last_delta_ordinal: f64,
    pub last_match_date: Option<NaiveDate>,
}

#[derive(Serialize)]
pub struct RankingsResponse {
    pub as_of_date: NaiveDate,
    pub set: RatingSet,
    pub discipline: Discipline,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
    pub items: Vec<RankingRowDto>,
}

pub async fn rankings_handler(
    State(state): State<AppState>,
    ApiQuery(q): ApiQuery<RankingsQuery>,
) -> Result<Json<RankingsResponse>, ApiError> {
    let rating_set = match q.set.as_deref() {
        Some(s) => RatingSet::from_str(s).map_err(ApiError::bad_request)?,
        None => RatingSet::Usab,
    };
    let discipline = match q.discipline.as_deref() {
        Some(s) => Discipline::from_str(s).map_err(ApiError::bad_request)?,
        None => Discipline::Singles,
    };
    let include_provisional = q.include_provisional.unwrap_or(true);
    let include_international = q.include_international.unwrap_or(true);
    let gender_filter = q
        .gender
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
    let age_filter = q
        .age_group
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
    let club_filter = q
        .club
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
    let state_filter = q
        .state
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
    let search_q: Option<String> =
        q.q.as_deref()
            .map(|s| {
                s.trim()
                    .chars()
                    .take(MAX_SEARCH_QUERY_CHARS)
                    .collect::<String>()
            })
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| !s.is_empty());

    let page = q.page.unwrap_or(1).max(1);
    let page_size = q.page_size.unwrap_or(50).clamp(1, 200);
    let offset = (page - 1).saturating_mul(page_size);

    let cache = state.snapshot().await;
    let reference_year = state.today().year();
    let empty_vec: Vec<i64> = Vec::new();
    let ladder = cache
        .ladders
        .get(&(rating_set, discipline))
        .unwrap_or(&empty_vec);

    let mut total: usize = 0;
    let mut items: Vec<RankingRowDto> = Vec::with_capacity(page_size);
    for &pid in ladder {
        let Some(r) = cache.player_ratings.get(&(pid, rating_set, discipline)) else {
            continue;
        };
        let Some(player) = cache.players.get(&pid) else {
            continue;
        };
        if !include_provisional && r.is_provisional {
            continue;
        }
        if !include_international && player.is_international {
            continue;
        }
        if let Some(gf) = gender_filter
            && !player
                .gender
                .as_deref()
                .is_some_and(|g| g.eq_ignore_ascii_case(gf))
        {
            continue;
        }
        let age_group = player.derived_age_group(reference_year);
        if let Some(af) = age_filter
            && !age_group.eq_ignore_ascii_case(af)
        {
            continue;
        }
        if let Some(cf) = club_filter
            && !player.clubs.iter().any(|c| c.eq_ignore_ascii_case(cf))
        {
            continue;
        }
        if let Some(sf) = state_filter
            && !player.states.iter().any(|s| s.eq_ignore_ascii_case(sf))
        {
            continue;
        }
        if let Some(ref sq) = search_q {
            let name_match = cache
                .player_names_lower
                .get(&pid)
                .is_some_and(|low| low.contains(sq.as_str()));
            let usab_match = !name_match
                && player
                    .usab_id
                    .as_deref()
                    .is_some_and(|id| id.contains(sq.as_str()));
            if !name_match && !usab_match {
                continue;
            }
        }

        let matched_idx = total;
        total += 1;
        if matched_idx >= offset && items.len() < page_size {
            items.push(RankingRowDto {
                rank_overall: r.rank_overall,
                filtered_rank: matched_idx + 1,
                player_id: player.player_id,
                player_key: player.stable_key(),
                player_url: player.url_path(),
                usab_id: player.usab_id.clone(),
                feathers_url: player.feathers_url(),
                name: player.name.clone(),
                gender: player.gender.clone(),
                clubs: player.clubs.clone(),
                states: player.states.clone(),
                age_group: age_group.to_string(),
                country: player.country.clone(),
                is_international: player.is_international,
                is_provisional: r.is_provisional,
                ordinal: r.ordinal,
                mu: r.mu,
                sigma: r.sigma,
                matches_played: r.matches_played,
                wins: r.wins,
                losses: r.losses,
                last_delta_ordinal: r.last_delta_ordinal,
                last_match_date: r.last_match_date,
            });
        }
    }

    Ok(Json(RankingsResponse {
        as_of_date: cache.as_of_date(rating_set),
        set: rating_set,
        discipline,
        total,
        page,
        page_size,
        items,
    }))
}

#[derive(Serialize)]
pub struct RatingCardDto {
    pub ordinal: f64,
    pub mu: f64,
    pub sigma: f64,
    pub matches_played: i32,
    pub wins: i32,
    pub losses: i32,
    pub is_provisional: bool,
    pub rank_overall: i32,
    pub ladder_total: usize,
    pub last_delta_ordinal: f64,
    pub last_match_date: Option<NaiveDate>,
}

#[derive(Serialize)]
pub struct HistoryPointDto {
    pub match_id: i64,
    pub played_date: NaiveDate,
    pub mu_after: f64,
    pub sigma_after: f64,
    pub ordinal_after: f64,
    pub delta_ordinal: f64,
}

#[derive(Serialize)]
pub struct PlayerRefSummary {
    pub player_id: i64,
    pub player_key: String,
    pub player_url: String,
    pub name: String,
    pub usab_id: Option<String>,
    pub country: Option<String>,
    pub is_international: bool,
}

#[derive(Serialize)]
pub struct PlayerMatchDto {
    pub match_id: i64,
    pub played_date: NaiveDate,
    pub source: MatchSource,
    pub discipline: Discipline,
    pub event_name: String,
    pub category: Option<String>,
    pub age_group: Option<String>,
    pub round_name: Option<String>,
    pub status: MatchStatus,
    pub won: bool,
    pub raw_score: Option<String>,
    pub partner: Option<PlayerRefSummary>,
    pub opponents: Vec<PlayerRefSummary>,
    pub delta_ordinal_usab: Option<f64>,
    pub delta_ordinal_club: Option<f64>,
}

#[derive(Serialize)]
pub struct PlayerDetailResponse {
    /// Date of the live USAB ratings.
    pub as_of_date: NaiveDate,
    /// Date of the live club ratings.
    pub club_as_of_date: NaiveDate,
    pub player_id: i64,
    pub player_key: String,
    pub player_url: String,
    pub usab_id: Option<String>,
    pub feathers_url: Option<String>,
    pub name: String,
    pub gender: Option<String>,
    pub clubs: Vec<String>,
    pub states: Vec<String>,
    pub est_birth_year: Option<i32>,
    pub age_group: String,
    pub country: Option<String>,
    pub is_international: bool,
    pub ratings: PlayerRatingsBundle,
    pub history: PlayerHistoryBundle,
    pub matches: Vec<PlayerMatchDto>,
}

#[derive(Serialize)]
pub struct PlayerRatingsBundle {
    pub usab_singles: Option<RatingCardDto>,
    pub usab_doubles: Option<RatingCardDto>,
    pub club_singles: Option<RatingCardDto>,
    pub club_doubles: Option<RatingCardDto>,
}

#[derive(Serialize)]
pub struct PlayerHistoryBundle {
    pub usab_singles: Vec<HistoryPointDto>,
    pub usab_doubles: Vec<HistoryPointDto>,
    pub club_singles: Vec<HistoryPointDto>,
    pub club_doubles: Vec<HistoryPointDto>,
}

pub async fn player_detail_handler(
    State(state): State<AppState>,
    Path(key_or_id): Path<String>,
) -> Result<Json<PlayerDetailResponse>, ApiError> {
    build_player_detail(&state, &key_or_id).await
}

pub async fn player_detail_by_usab_handler(
    State(state): State<AppState>,
    Path(usab_id): Path<String>,
) -> Result<Json<PlayerDetailResponse>, ApiError> {
    build_player_detail(&state, &format!("usab:{usab_id}")).await
}

pub async fn player_detail_by_club_handler(
    State(state): State<AppState>,
    Path(club_key): Path<String>,
) -> Result<Json<PlayerDetailResponse>, ApiError> {
    build_player_detail(&state, &format!("club:{club_key}")).await
}

pub async fn player_detail_by_intl_handler(
    State(state): State<AppState>,
    Path((country, slug)): Path<(String, String)>,
) -> Result<Json<PlayerDetailResponse>, ApiError> {
    build_player_detail(&state, &format!("intl:{country}:{slug}")).await
}

struct ResolvedRating {
    rating: Rating,
    ordinal: f64,
    rank_overall: Option<i32>,
    matches_played: i32,
    wins: i32,
    losses: i32,
    is_provisional: bool,
}

fn resolve_player_rating(
    cache: &RankingsCache,
    player: &domain::Player,
    set: RatingSet,
    disc: Discipline,
) -> ResolvedRating {
    match cache.player_ratings.get(&(player.player_id, set, disc)) {
        Some(pr) => ResolvedRating {
            rating: Rating::new(pr.mu, pr.sigma),
            ordinal: pr.ordinal,
            rank_overall: Some(pr.rank_overall),
            matches_played: pr.matches_played,
            wins: pr.wins,
            losses: pr.losses,
            is_provisional: pr.is_provisional,
        },
        None => {
            let base = Rating::prior(player.is_international, &cache.openskill_config);
            ResolvedRating {
                rating: base,
                ordinal: ordinal(base, &cache.openskill_config),
                rank_overall: None,
                matches_played: 0,
                wins: 0,
                losses: 0,
                is_provisional: true,
            }
        }
    }
}

fn player_ref_summary(cache: &RankingsCache, pid: i64) -> PlayerRefSummary {
    match cache.players.get(&pid) {
        Some(p) => PlayerRefSummary {
            player_id: p.player_id,
            player_key: p.stable_key(),
            player_url: p.url_path(),
            name: p.name.clone(),
            usab_id: p.usab_id.clone(),
            country: p.country.clone(),
            is_international: p.is_international,
        },
        None => PlayerRefSummary {
            player_id: pid,
            player_key: pid.to_string(),
            player_url: format!("/players/{pid}"),
            name: format!("Player #{pid}"),
            usab_id: None,
            country: None,
            is_international: false,
        },
    }
}

fn event_name_of(cache: &RankingsCache, m: &domain::MatchRecord) -> String {
    match m.tournament_id.and_then(|tid| cache.tournaments.get(&tid)) {
        Some(t) => t.name.clone(),
        None => m
            .club_event
            .clone()
            .unwrap_or_else(|| "Club Match".to_string()),
    }
}

fn collect_history_points(
    cache: &RankingsCache,
    pid: i64,
    set: RatingSet,
    disc: Discipline,
) -> Vec<HistoryPointDto> {
    cache
        .player_history
        .get(&(pid, set, disc))
        .map(|pts| {
            pts.iter()
                .map(|p| HistoryPointDto {
                    match_id: p.match_id,
                    played_date: p.played_date,
                    mu_after: p.mu_after,
                    sigma_after: p.sigma_after,
                    ordinal_after: p.ordinal_after,
                    delta_ordinal: p.delta_ordinal,
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn build_player_detail(
    state: &AppState,
    key_or_id: &str,
) -> Result<Json<PlayerDetailResponse>, ApiError> {
    let cache = state.snapshot().await;
    let reference_year = state.today().year();
    let player_id = cache
        .resolve_player_id(key_or_id)
        .ok_or_else(|| ApiError::not_found(format!("player '{key_or_id}' not found")))?;
    let player = cache
        .players
        .get(&player_id)
        .ok_or_else(|| ApiError::not_found(format!("player '{key_or_id}' not found")))?;

    let card = |set: RatingSet, disc: Discipline| -> Option<RatingCardDto> {
        let ladder_total = cache
            .ladders
            .get(&(set, disc))
            .map(|v| v.len())
            .unwrap_or(0);
        cache
            .player_ratings
            .get(&(player_id, set, disc))
            .map(|r| RatingCardDto {
                ordinal: r.ordinal,
                mu: r.mu,
                sigma: r.sigma,
                matches_played: r.matches_played,
                wins: r.wins,
                losses: r.losses,
                is_provisional: r.is_provisional,
                rank_overall: r.rank_overall,
                ladder_total,
                last_delta_ordinal: r.last_delta_ordinal,
                last_match_date: r.last_match_date,
            })
    };

    // Build small O(1) lookup tables for just this player's rating deltas
    let mut delta_usab_map: HashMap<(Discipline, i64), f64> = HashMap::new();
    let mut delta_club_map: HashMap<(Discipline, i64), f64> = HashMap::new();
    for disc in [Discipline::Singles, Discipline::Doubles] {
        if let Some(pts) = cache
            .player_history
            .get(&(player_id, RatingSet::Usab, disc))
        {
            for h in pts {
                delta_usab_map.insert((disc, h.match_id), h.delta_ordinal);
            }
        }
        if let Some(pts) = cache
            .player_history
            .get(&(player_id, RatingSet::Club, disc))
        {
            for h in pts {
                delta_club_map.insert((disc, h.match_id), h.delta_ordinal);
            }
        }
    }

    let mut matches_dto = Vec::new();
    if let Some(mids) = cache.player_matches.get(&player_id) {
        for &mid in mids {
            let Some(m) = cache.matches_by_id.get(&mid) else {
                continue;
            };
            let team_a = m.team_a_ids();
            let team_b = m.team_b_ids();
            let on_team_a = team_a.contains(&player_id);
            let won = (on_team_a && m.winner_side == WinnerSide::A)
                || (!on_team_a && m.winner_side == WinnerSide::B);

            let (own_team, opp_team) = if on_team_a {
                (&team_a, &team_b)
            } else {
                (&team_b, &team_a)
            };

            let partner = own_team
                .iter()
                .copied()
                .find(|&pid| pid != player_id)
                .map(|pid| player_ref_summary(&cache, pid));
            let opponents: Vec<PlayerRefSummary> = opp_team
                .iter()
                .copied()
                .map(|pid| player_ref_summary(&cache, pid))
                .collect();

            let event_name = event_name_of(&cache, m);

            let delta_usab = delta_usab_map.get(&(m.discipline, m.match_id)).copied();
            let delta_club = delta_club_map.get(&(m.discipline, m.match_id)).copied();

            matches_dto.push(PlayerMatchDto {
                match_id: m.match_id,
                played_date: m.played_date,
                source: m.source,
                discipline: m.discipline,
                event_name,
                category: m.category.clone(),
                age_group: m.age_group.clone(),
                round_name: m.round_name.clone(),
                status: m.status,
                won,
                raw_score: m.raw_score.clone(),
                partner,
                opponents,
                delta_ordinal_usab: delta_usab,
                delta_ordinal_club: delta_club,
            });
        }
    }

    Ok(Json(PlayerDetailResponse {
        as_of_date: cache.as_of_date(RatingSet::Usab),
        club_as_of_date: cache.as_of_date(RatingSet::Club),
        player_id: player.player_id,
        player_key: player.stable_key(),
        player_url: player.url_path(),
        usab_id: player.usab_id.clone(),
        feathers_url: player.feathers_url(),
        name: player.name.clone(),
        gender: player.gender.clone(),
        clubs: player.clubs.clone(),
        states: player.states.clone(),
        est_birth_year: player.est_birth_year,
        age_group: player.derived_age_group(reference_year).to_string(),
        country: player.country.clone(),
        is_international: player.is_international,
        ratings: PlayerRatingsBundle {
            usab_singles: card(RatingSet::Usab, Discipline::Singles),
            usab_doubles: card(RatingSet::Usab, Discipline::Doubles),
            club_singles: card(RatingSet::Club, Discipline::Singles),
            club_doubles: card(RatingSet::Club, Discipline::Doubles),
        },
        history: PlayerHistoryBundle {
            usab_singles: collect_history_points(
                &cache,
                player_id,
                RatingSet::Usab,
                Discipline::Singles,
            ),
            usab_doubles: collect_history_points(
                &cache,
                player_id,
                RatingSet::Usab,
                Discipline::Doubles,
            ),
            club_singles: collect_history_points(
                &cache,
                player_id,
                RatingSet::Club,
                Discipline::Singles,
            ),
            club_doubles: collect_history_points(
                &cache,
                player_id,
                RatingSet::Club,
                Discipline::Doubles,
            ),
        },
        matches: matches_dto,
    }))
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
    pub set: Option<String>,
    pub discipline: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Serialize)]
pub struct PlayerSearchItem {
    pub player_id: i64,
    pub player_key: String,
    pub player_url: String,
    pub usab_id: Option<String>,
    pub name: String,
    pub clubs: Vec<String>,
    pub states: Vec<String>,
    pub country: Option<String>,
    pub is_international: bool,
    pub ordinal: f64,
    pub mu: f64,
    pub sigma: f64,
    pub matches_played: i32,
    pub is_provisional: bool,
}

pub async fn player_search_handler(
    State(state): State<AppState>,
    ApiQuery(q): ApiQuery<SearchQuery>,
) -> Result<Json<Vec<PlayerSearchItem>>, ApiError> {
    let rating_set = match q.set.as_deref() {
        Some(s) => RatingSet::from_str(s).map_err(ApiError::bad_request)?,
        None => RatingSet::Club,
    };
    let discipline = match q.discipline.as_deref() {
        Some(s) => Discipline::from_str(s).map_err(ApiError::bad_request)?,
        None => Discipline::Singles,
    };
    let limit = q.limit.unwrap_or(20).clamp(1, 50);
    let needle: String =
        q.q.unwrap_or_default()
            .trim()
            .chars()
            .take(MAX_SEARCH_QUERY_CHARS)
            .collect::<String>()
            .to_ascii_lowercase();

    let cache = state.snapshot().await;
    // Zero-allocation match check using precomputed `player_names_lower` + partial top-k selection.
    let mut candidates: Vec<(bool, f64, i64)> = cache
        .players
        .values()
        .filter_map(|p| {
            let is_prefix = if needle.is_empty() {
                false
            } else {
                let lower = cache
                    .player_names_lower
                    .get(&p.player_id)
                    .map(String::as_str)
                    .unwrap_or("");
                let name_hit = lower.contains(&needle);
                let usab_hit =
                    !name_hit && p.usab_id.as_deref().is_some_and(|id| id.contains(&needle));
                if !name_hit && !usab_hit {
                    return None;
                }
                lower.starts_with(&needle)
            };
            let resolved = resolve_player_rating(&cache, p, rating_set, discipline);
            Some((is_prefix, resolved.ordinal, p.player_id))
        })
        .collect();

    let cmp_cand = |a: &(bool, f64, i64), b: &(bool, f64, i64)| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    };
    if candidates.len() > limit {
        candidates.select_nth_unstable_by(limit, cmp_cand);
        candidates.truncate(limit);
    }
    candidates.sort_by(cmp_cand);

    let matches: Vec<PlayerSearchItem> = candidates
        .into_iter()
        .filter_map(|(_, _, pid)| {
            let p = cache.players.get(&pid)?;
            let r = resolve_player_rating(&cache, p, rating_set, discipline);
            Some(PlayerSearchItem {
                player_id: p.player_id,
                player_key: p.stable_key(),
                player_url: p.url_path(),
                usab_id: p.usab_id.clone(),
                name: p.name.clone(),
                clubs: p.clubs.clone(),
                states: p.states.clone(),
                country: p.country.clone(),
                is_international: p.is_international,
                ordinal: r.ordinal,
                mu: r.rating.mu,
                sigma: r.rating.sigma,
                matches_played: r.matches_played,
                is_provisional: r.is_provisional,
            })
        })
        .collect();

    Ok(Json(matches))
}

#[derive(Debug, Deserialize)]
pub struct PredictRequest {
    pub set: RatingSet,
    pub discipline: Discipline,
    pub team_a: Vec<i64>,
    pub team_b: Vec<i64>,
}

#[derive(Serialize)]
pub struct PredictPlayerBreakdown {
    pub player_id: i64,
    pub player_key: String,
    pub player_url: String,
    pub name: String,
    pub usab_id: Option<String>,
    pub feathers_url: Option<String>,
    pub gender: Option<String>,
    pub age_group: String,
    pub clubs: Vec<String>,
    pub states: Vec<String>,
    pub country: Option<String>,
    pub ordinal: f64,
    pub mu: f64,
    pub sigma: f64,
    pub rank_overall: Option<i32>,
    pub ladder_total: usize,
    pub matches_played: i32,
    pub wins: i32,
    pub losses: i32,
    pub is_provisional: bool,
    pub is_international: bool,
}

#[derive(Serialize)]
pub struct PlayerStakeDto {
    pub player_id: i64,
    pub name: String,
    pub close_win_delta: f64,
    pub dominant_win_delta: f64,
    pub close_loss_delta: f64,
    pub dominant_loss_delta: f64,
}

#[derive(Serialize)]
pub struct RatingStakesDto {
    pub team_a: Vec<PlayerStakeDto>,
    pub team_b: Vec<PlayerStakeDto>,
}

#[derive(Serialize)]
pub struct H2hMatchDto {
    pub match_id: i64,
    pub played_date: NaiveDate,
    pub source: MatchSource,
    pub discipline: Discipline,
    pub event_name: String,
    pub category: Option<String>,
    pub age_group: Option<String>,
    pub round_name: Option<String>,
    pub status: MatchStatus,
    pub raw_score: Option<String>,
    pub winner_team: &'static str,
    pub is_exact_matchup: bool,
    pub side_a_players: Vec<PlayerRefSummary>,
    pub side_b_players: Vec<PlayerRefSummary>,
    pub team_a_delta: Option<f64>,
    pub team_b_delta: Option<f64>,
}

#[derive(Serialize)]
pub struct CommonOpponentInfo {
    pub player_id: i64,
    pub player_key: String,
    pub player_url: String,
    pub name: String,
    pub usab_id: Option<String>,
    pub country: Option<String>,
    pub is_international: bool,
    pub ordinal: f64,
    pub mu: f64,
    pub sigma: f64,
    pub rank_overall: Option<i32>,
    pub matches_played: i32,
    pub is_provisional: bool,
}

#[derive(Serialize)]
pub struct CommonOpponentMatchDto {
    pub match_id: i64,
    pub played_date: NaiveDate,
    pub source: MatchSource,
    pub event_name: String,
    pub round_name: Option<String>,
    pub status: MatchStatus,
    pub won: bool,
    pub raw_score: Option<String>,
    pub delta_ordinal: Option<f64>,
}

#[derive(Serialize)]
pub struct CommonOpponentDto {
    pub opponent: CommonOpponentInfo,
    pub a_matches: Vec<CommonOpponentMatchDto>,
    pub b_matches: Vec<CommonOpponentMatchDto>,
}

#[derive(Serialize)]
pub struct PredictResponse {
    pub as_of_date: NaiveDate,
    pub set: RatingSet,
    pub discipline: Discipline,
    pub team_a_win_prob: f64,
    pub team_b_win_prob: f64,
    pub draw_quality: f64,
    pub expected_score: ExpectedScoreProjection,
    pub team_a_players: Vec<PredictPlayerBreakdown>,
    pub team_b_players: Vec<PredictPlayerBreakdown>,
    pub rating_stakes: RatingStakesDto,
    pub h2h_exact_a_wins: usize,
    pub h2h_exact_b_wins: usize,
    pub direct_matches: Vec<H2hMatchDto>,
    pub common_opponents: Vec<CommonOpponentDto>,
    pub team_a_history: Vec<HistoryPointDto>,
    pub team_b_history: Vec<HistoryPointDto>,
}

pub async fn predict_handler(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<PredictRequest>,
) -> Result<Json<PredictResponse>, ApiError> {
    let expected_size = match req.discipline {
        Discipline::Singles => 1,
        Discipline::Doubles => 2,
    };
    if req.team_a.len() != expected_size || req.team_b.len() != expected_size {
        return Err(ApiError::bad_request(format!(
            "{} prediction requires exactly {} player(s) per team",
            req.discipline, expected_size
        )));
    }

    let mut seen = HashSet::new();
    for &pid in req.team_a.iter().chain(req.team_b.iter()) {
        if !seen.insert(pid) {
            return Err(ApiError::bad_request(format!(
                "player {pid} cannot appear more than once in a matchup"
            )));
        }
    }

    let cache = state.snapshot().await;
    let reference_year = state.today().year();
    let ladder_total = cache
        .ladders
        .get(&(req.set, req.discipline))
        .map(|v| v.len())
        .unwrap_or(0);

    let resolve_team =
        |ids: &[i64]| -> Result<(Vec<Rating>, Vec<PredictPlayerBreakdown>), ApiError> {
            let mut ratings_vec = Vec::with_capacity(ids.len());
            let mut breakdowns = Vec::with_capacity(ids.len());
            for &pid in ids {
                let player = cache
                    .players
                    .get(&pid)
                    .ok_or_else(|| ApiError::not_found(format!("player {pid} not found")))?;
                let r = resolve_player_rating(&cache, player, req.set, req.discipline);
                ratings_vec.push(r.rating);
                breakdowns.push(PredictPlayerBreakdown {
                    player_id: player.player_id,
                    player_key: player.stable_key(),
                    player_url: player.url_path(),
                    name: player.name.clone(),
                    usab_id: player.usab_id.clone(),
                    feathers_url: player.feathers_url(),
                    gender: player.gender.clone(),
                    age_group: player.derived_age_group(reference_year).to_string(),
                    clubs: player.clubs.clone(),
                    states: player.states.clone(),
                    country: player.country.clone(),
                    ordinal: r.ordinal,
                    mu: r.rating.mu,
                    sigma: r.rating.sigma,
                    rank_overall: r.rank_overall,
                    ladder_total,
                    matches_played: r.matches_played,
                    wins: r.wins,
                    losses: r.losses,
                    is_provisional: r.is_provisional,
                    is_international: player.is_international,
                });
            }
            Ok((ratings_vec, breakdowns))
        };

    let (team_a_ratings, team_a_players) = resolve_team(&req.team_a)?;
    let (team_b_ratings, team_b_players) = resolve_team(&req.team_b)?;

    let cfg = &cache.openskill_config;
    let teams = [team_a_ratings, team_b_ratings];
    let probs = predict_win(&teams, cfg);
    let draw_quality = predict_draw(&teams, cfg);
    let has_provisional_player = team_a_players
        .iter()
        .chain(team_b_players.iter())
        .any(|p| p.is_provisional);
    let expected_score = project_expected_scores(req.discipline, probs[0], has_provisional_player);

    // Simulated rating stakes: close win (1.0x) vs dominant win (21-10 equiv -> ~52.4% normalized margin)
    let dom_loser_score = 10.0 - 10.0 * (11.0 / 21.0);
    let a_close = rate_plackett_luce(&teams, &[1, 2], None, cfg);
    let a_dom = rate_plackett_luce(&teams, &[1, 2], Some(&[10.0, dom_loser_score]), cfg);
    let b_close = rate_plackett_luce(&teams, &[2, 1], None, cfg);
    let b_dom = rate_plackett_luce(&teams, &[2, 1], Some(&[dom_loser_score, 10.0]), cfg);

    let team_a_stakes: Vec<PlayerStakeDto> = team_a_players
        .iter()
        .enumerate()
        .map(|(i, p)| PlayerStakeDto {
            player_id: p.player_id,
            name: p.name.clone(),
            close_win_delta: ordinal(a_close[0][i], cfg) - p.ordinal,
            dominant_win_delta: ordinal(a_dom[0][i], cfg) - p.ordinal,
            close_loss_delta: ordinal(b_close[0][i], cfg) - p.ordinal,
            dominant_loss_delta: ordinal(b_dom[0][i], cfg) - p.ordinal,
        })
        .collect();
    let team_b_stakes: Vec<PlayerStakeDto> = team_b_players
        .iter()
        .enumerate()
        .map(|(i, p)| PlayerStakeDto {
            player_id: p.player_id,
            name: p.name.clone(),
            close_win_delta: ordinal(b_close[1][i], cfg) - p.ordinal,
            dominant_win_delta: ordinal(b_dom[1][i], cfg) - p.ordinal,
            close_loss_delta: ordinal(a_close[1][i], cfg) - p.ordinal,
            dominant_loss_delta: ordinal(a_dom[1][i], cfg) - p.ordinal,
        })
        .collect();

    let ladder_accepts_source = |src: MatchSource| -> bool {
        match req.set {
            RatingSet::Usab => src == MatchSource::Usab,
            RatingSet::Club => true,
        }
    };

    // Direct H2H matches (exact pair-vs-pair + any-partner doubles meetings)
    let set_a: HashSet<i64> = req.team_a.iter().copied().collect();
    let set_b: HashSet<i64> = req.team_b.iter().copied().collect();
    let mut candidate_mids = Vec::new();
    let mut seen_mids = HashSet::new();
    for &pid in &req.team_a {
        if let Some(mids) = cache.player_matches.get(&pid) {
            for &mid in mids {
                if seen_mids.insert(mid) {
                    candidate_mids.push(mid);
                }
            }
        }
    }

    let mut direct_matches = Vec::new();
    let mut h2h_exact_a_wins = 0usize;
    let mut h2h_exact_b_wins = 0usize;

    for mid in candidate_mids {
        let Some(m) = cache.matches_by_id.get(&mid) else {
            continue;
        };
        if m.discipline != req.discipline
            || !ladder_accepts_source(m.source)
            || m.status == MatchStatus::Nullified
        {
            continue;
        }
        let side_1 = m.team_a_ids();
        let side_2 = m.team_b_ids();
        let s1_has_a = side_1.iter().any(|id| set_a.contains(id));
        let s1_has_b = side_1.iter().any(|id| set_b.contains(id));
        let s2_has_a = side_2.iter().any(|id| set_a.contains(id));
        let s2_has_b = side_2.iter().any(|id| set_b.contains(id));

        // Require Team A member(s) on one side and Team B member(s) strictly on the opposite side
        let (a_on_side_1, side_a_ids, side_b_ids) =
            if s1_has_a && !s1_has_b && s2_has_b && !s2_has_a {
                (true, side_1, side_2)
            } else if s2_has_a && !s2_has_b && s1_has_b && !s1_has_a {
                (false, side_2, side_1)
            } else {
                continue;
            };

        let a_set_match: HashSet<i64> = side_a_ids.iter().copied().collect();
        let b_set_match: HashSet<i64> = side_b_ids.iter().copied().collect();
        let is_exact_matchup = a_set_match == set_a && b_set_match == set_b;

        let a_won = (a_on_side_1 && m.winner_side == WinnerSide::A)
            || (!a_on_side_1 && m.winner_side == WinnerSide::B);
        let winner_team = if a_won { "A" } else { "B" };

        let counts_as_win = matches!(m.status, MatchStatus::Completed | MatchStatus::Retired);
        if is_exact_matchup && counts_as_win {
            if a_won {
                h2h_exact_a_wins += 1;
            } else {
                h2h_exact_b_wins += 1;
            }
        }

        let team_a_delta = req
            .team_a
            .iter()
            .find_map(|&pid| cache.match_delta(req.set, req.discipline, pid, m.match_id));
        let team_b_delta = req
            .team_b
            .iter()
            .find_map(|&pid| cache.match_delta(req.set, req.discipline, pid, m.match_id));

        direct_matches.push(H2hMatchDto {
            match_id: m.match_id,
            played_date: m.played_date,
            source: m.source,
            discipline: m.discipline,
            event_name: event_name_of(&cache, m),
            category: m.category.clone(),
            age_group: m.age_group.clone(),
            round_name: m.round_name.clone(),
            status: m.status,
            raw_score: m.raw_score.clone(),
            winner_team,
            is_exact_matchup,
            side_a_players: side_a_ids
                .into_iter()
                .map(|pid| player_ref_summary(&cache, pid))
                .collect(),
            side_b_players: side_b_ids
                .into_iter()
                .map(|pid| player_ref_summary(&cache, pid))
                .collect(),
            team_a_delta,
            team_b_delta,
        });
    }

    // Sort direct matches newest-first (exact reverse replay order)
    direct_matches.sort_by(|x, y| {
        let mx = &cache.matches_by_id[&x.match_id];
        let my = &cache.matches_by_id[&y.match_id];
        RankingsCache::replay_order_key(my).cmp(&RankingsCache::replay_order_key(mx))
    });

    // Common opponents & dual-line rating history (1v1 Singles)
    let mut common_opponents = Vec::new();
    let mut team_a_history = Vec::new();
    let mut team_b_history = Vec::new();

    if req.discipline == Discipline::Singles {
        let pid_a = req.team_a[0];
        let pid_b = req.team_b[0];

        team_a_history = collect_history_points(&cache, pid_a, req.set, req.discipline);
        team_b_history = collect_history_points(&cache, pid_b, req.set, req.discipline);

        let collect_opponents =
            |pid: i64, exclude: i64| -> HashMap<i64, Vec<CommonOpponentMatchDto>> {
                let mut map: HashMap<i64, Vec<CommonOpponentMatchDto>> = HashMap::new();
                let Some(mids) = cache.player_matches.get(&pid) else {
                    return map;
                };
                for &mid in mids {
                    let Some(m) = cache.matches_by_id.get(&mid) else {
                        continue;
                    };
                    if m.discipline != Discipline::Singles
                        || !ladder_accepts_source(m.source)
                        || matches!(m.status, MatchStatus::Walkover | MatchStatus::Nullified)
                    {
                        continue;
                    }
                    let s1 = m.team_a_ids();
                    let s2 = m.team_b_ids();
                    let (on_s1, opp_id) = if s1.len() == 1 && s2.len() == 1 && s1[0] == pid {
                        (true, s2[0])
                    } else if s1.len() == 1 && s2.len() == 1 && s2[0] == pid {
                        (false, s1[0])
                    } else {
                        continue;
                    };
                    if opp_id == exclude || opp_id == pid {
                        continue;
                    }
                    let won = (on_s1 && m.winner_side == WinnerSide::A)
                        || (!on_s1 && m.winner_side == WinnerSide::B);
                    let delta_ordinal = cache.match_delta(req.set, req.discipline, pid, m.match_id);
                    map.entry(opp_id).or_default().push(CommonOpponentMatchDto {
                        match_id: m.match_id,
                        played_date: m.played_date,
                        source: m.source,
                        event_name: event_name_of(&cache, m),
                        round_name: m.round_name.clone(),
                        status: m.status,
                        won,
                        raw_score: m.raw_score.clone(),
                        delta_ordinal,
                    });
                }
                map
            };

        let opps_a = collect_opponents(pid_a, pid_b);
        let mut opps_b = collect_opponents(pid_b, pid_a);

        for (opp_id, a_matches) in opps_a {
            let Some(b_matches) = opps_b.remove(&opp_id) else {
                continue;
            };
            let Some(opp) = cache.players.get(&opp_id) else {
                continue;
            };
            let r = resolve_player_rating(&cache, opp, req.set, req.discipline);
            common_opponents.push(CommonOpponentDto {
                opponent: CommonOpponentInfo {
                    player_id: opp.player_id,
                    player_key: opp.stable_key(),
                    player_url: opp.url_path(),
                    name: opp.name.clone(),
                    usab_id: opp.usab_id.clone(),
                    country: opp.country.clone(),
                    is_international: opp.is_international,
                    ordinal: r.ordinal,
                    mu: r.rating.mu,
                    sigma: r.rating.sigma,
                    rank_overall: r.rank_overall,
                    matches_played: r.matches_played,
                    is_provisional: r.is_provisional,
                },
                a_matches,
                b_matches,
            });
        }

        // Sort strongest shared opponents first, then most combined matches
        common_opponents.sort_by(|x, y| {
            y.opponent
                .ordinal
                .total_cmp(&x.opponent.ordinal)
                .then_with(|| {
                    (y.a_matches.len() + y.b_matches.len())
                        .cmp(&(x.a_matches.len() + x.b_matches.len()))
                })
                .then_with(|| x.opponent.player_id.cmp(&y.opponent.player_id))
        });
    }

    Ok(Json(PredictResponse {
        as_of_date: cache.as_of_date(req.set),
        set: req.set,
        discipline: req.discipline,
        team_a_win_prob: probs[0],
        team_b_win_prob: probs[1],
        draw_quality,
        expected_score,
        team_a_players,
        team_b_players,
        rating_stakes: RatingStakesDto {
            team_a: team_a_stakes,
            team_b: team_b_stakes,
        },
        h2h_exact_a_wins,
        h2h_exact_b_wins,
        direct_matches,
        common_opponents,
        team_a_history,
        team_b_history,
    }))
}
