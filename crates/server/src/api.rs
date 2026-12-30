use crate::cache::RankingsCache;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, NaiveDate, Utc};
use domain::{Discipline, MatchSource, MatchStatus, OpenSkillConfig, RatingSet, WinnerSide};
use ratings::{ordinal, predict_draw, predict_win, rate_plackett_luce, Rating};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Clone)]
pub struct AppState {
    pub cache: Arc<RwLock<Arc<RankingsCache>>>,
    pub app_version: String,
    pub git_sha: String,
}

impl AppState {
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
    pub app_version: String,
    pub git_sha: String,
    pub openskill: OpenSkillConfig,
    pub facets: MetaFacets,
    pub feathers_db_mtime: Option<String>,
    pub csv_bundle_hash: Option<String>,
    pub last_sync_started_at: Option<DateTime<Utc>>,
    pub last_sync_completed_at: Option<DateTime<Utc>>,
    pub last_recompute_duration_ms: Option<i64>,
    pub cache_loaded_at: DateTime<Utc>,
    pub players_count: usize,
    pub matches_count: usize,
}

pub async fn meta_handler(State(state): State<AppState>) -> Json<MetaResponse> {
    let cache = state.snapshot().await;
    Json(MetaResponse {
        app_version: state.app_version.clone(),
        git_sha: state.git_sha.clone(),
        openskill: cache.openskill_config.clone(),
        facets: MetaFacets {
            clubs: cache.facet_clubs.clone(),
            states: cache.facet_states.clone(),
            age_groups: cache.facet_age_groups.clone(),
        },
        feathers_db_mtime: cache.sync_state.feathers_db_mtime.clone(),
        csv_bundle_hash: cache.sync_state.csv_bundle_hash.clone(),
        last_sync_started_at: cache.sync_state.last_sync_started_at,
        last_sync_completed_at: cache.sync_state.last_sync_completed_at,
        last_recompute_duration_ms: cache.sync_state.last_recompute_duration_ms,
        cache_loaded_at: cache.loaded_at,
        players_count: cache.players.len(),
        matches_count: cache.matches_by_id.len(),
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
    pub set: RatingSet,
    pub discipline: Discipline,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
    pub items: Vec<RankingRowDto>,
}

pub async fn rankings_handler(
    State(state): State<AppState>,
    Query(q): Query<RankingsQuery>,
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
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty() && s != "ALL");
    let age_filter = q
        .age_group
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");
    let club_filter = q
        .club
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");
    let state_filter = q
        .state
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");
    let search_q =
        q.q.as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

    let page = q.page.unwrap_or(1).max(1);
    let page_size = q.page_size.unwrap_or(50).clamp(1, 200);

    let cache = state.snapshot().await;
    let empty_vec = Vec::new();
    let ladder = cache
        .ladders
        .get(&(rating_set, discipline))
        .unwrap_or(&empty_vec);

    let mut filtered: Vec<RankingRowDto> = Vec::new();
    for r in ladder {
        let Some(player) = cache.players.get(&r.player_id) else {
            continue;
        };
        if !include_provisional && r.is_provisional {
            continue;
        }
        if !include_international && player.is_international {
            continue;
        }
        if let Some(ref gf) = gender_filter {
            if player
                .gender
                .as_deref()
                .map(|g| g.to_ascii_uppercase())
                .as_deref()
                != Some(gf.as_str())
            {
                continue;
            }
        }
        let age_group = player.derived_age_group(cache.reference_year).to_string();
        if let Some(ref af) = age_filter {
            if age_group.to_ascii_lowercase() != *af {
                continue;
            }
        }
        if let Some(ref cf) = club_filter {
            if !player.clubs.iter().any(|c| c.to_ascii_lowercase() == *cf) {
                continue;
            }
        }
        if let Some(ref sf) = state_filter {
            if !player.states.iter().any(|s| s.to_ascii_lowercase() == *sf) {
                continue;
            }
        }
        if let Some(ref sq) = search_q {
            let name_match = player.name.to_ascii_lowercase().contains(sq);
            let usab_match = player
                .usab_id
                .as_deref()
                .is_some_and(|id| id.to_ascii_lowercase().contains(sq));
            if !name_match && !usab_match {
                continue;
            }
        }

        let filtered_rank = filtered.len() + 1;
        filtered.push(RankingRowDto {
            rank_overall: r.rank_overall,
            filtered_rank,
            player_id: player.player_id,
            player_key: player.stable_key(),
            player_url: player.url_path(),
            usab_id: player.usab_id.clone(),
            feathers_url: player.feathers_url(),
            name: player.name.clone(),
            gender: player.gender.clone(),
            clubs: player.clubs.clone(),
            states: player.states.clone(),
            age_group,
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

    let total = filtered.len();
    let offset = (page - 1).saturating_mul(page_size);
    let items = if offset < total {
        filtered.into_iter().skip(offset).take(page_size).collect()
    } else {
        Vec::new()
    };

    Ok(Json(RankingsResponse {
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

async fn build_player_detail(
    state: &AppState,
    key_or_id: &str,
) -> Result<Json<PlayerDetailResponse>, ApiError> {
    let cache = state.snapshot().await;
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

    let hist = |set: RatingSet, disc: Discipline| -> Vec<HistoryPointDto> {
        cache
            .player_history
            .get(&(player_id, set, disc))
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
    };

    let ref_summary = |pid: i64| -> PlayerRefSummary {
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
    };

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
                .map(ref_summary);
            let opponents: Vec<PlayerRefSummary> =
                opp_team.iter().copied().map(ref_summary).collect();

            let event_name = match m.tournament_id.and_then(|tid| cache.tournaments.get(&tid)) {
                Some(t) => t.name.clone(),
                None => m
                    .club_event
                    .clone()
                    .unwrap_or_else(|| "Club Match".to_string()),
            };

            let delta_usab = cache
                .match_deltas
                .get(&(RatingSet::Usab, m.discipline, player_id, m.match_id))
                .copied();
            let delta_club = cache
                .match_deltas
                .get(&(RatingSet::Club, m.discipline, player_id, m.match_id))
                .copied();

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
        age_group: player.derived_age_group(cache.reference_year).to_string(),
        country: player.country.clone(),
        is_international: player.is_international,
        ratings: PlayerRatingsBundle {
            usab_singles: card(RatingSet::Usab, Discipline::Singles),
            usab_doubles: card(RatingSet::Usab, Discipline::Doubles),
            club_singles: card(RatingSet::Club, Discipline::Singles),
            club_doubles: card(RatingSet::Club, Discipline::Doubles),
        },
        history: PlayerHistoryBundle {
            usab_singles: hist(RatingSet::Usab, Discipline::Singles),
            usab_doubles: hist(RatingSet::Usab, Discipline::Doubles),
            club_singles: hist(RatingSet::Club, Discipline::Singles),
            club_doubles: hist(RatingSet::Club, Discipline::Doubles),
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
    Query(q): Query<SearchQuery>,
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
    let needle = q.q.unwrap_or_default().trim().to_ascii_lowercase();

    let cache = state.snapshot().await;
    let mut matches: Vec<PlayerSearchItem> = cache
        .players
        .values()
        .filter(|p| {
            if needle.is_empty() {
                return true;
            }
            p.name.to_ascii_lowercase().contains(&needle)
                || p.usab_id
                    .as_deref()
                    .is_some_and(|id| id.to_ascii_lowercase().contains(&needle))
        })
        .map(|p| {
            let (ord, mu, sigma, mp, prov) =
                match cache
                    .player_ratings
                    .get(&(p.player_id, rating_set, discipline))
                {
                    Some(r) => (r.ordinal, r.mu, r.sigma, r.matches_played, r.is_provisional),
                    None => {
                        let base = if p.is_international {
                            Rating::international_prior(&cache.openskill_config)
                        } else {
                            Rating::default_newcomer(&cache.openskill_config)
                        };
                        (
                            ordinal(base, &cache.openskill_config),
                            base.mu,
                            base.sigma,
                            0,
                            true,
                        )
                    }
                };
            PlayerSearchItem {
                player_id: p.player_id,
                player_key: p.stable_key(),
                player_url: p.url_path(),
                usab_id: p.usab_id.clone(),
                name: p.name.clone(),
                clubs: p.clubs.clone(),
                states: p.states.clone(),
                country: p.country.clone(),
                is_international: p.is_international,
                ordinal: ord,
                mu,
                sigma,
                matches_played: mp,
                is_provisional: prov,
            }
        })
        .collect();

    // Sort prefix matches first, then highest ordinal
    matches.sort_by(|a, b| {
        let a_prefix = !needle.is_empty() && a.name.to_ascii_lowercase().starts_with(&needle);
        let b_prefix = !needle.is_empty() && b.name.to_ascii_lowercase().starts_with(&needle);
        b_prefix
            .cmp(&a_prefix)
            .then_with(|| b.ordinal.total_cmp(&a.ordinal))
            .then_with(|| a.player_id.cmp(&b.player_id))
    });
    matches.truncate(limit);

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
    pub set: RatingSet,
    pub discipline: Discipline,
    pub team_a_win_prob: f64,
    pub team_b_win_prob: f64,
    pub draw_quality: f64,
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
    Json(req): Json<PredictRequest>,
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
                let (r, ord, rank_overall, mp, wins, losses, prov) =
                    match cache.player_ratings.get(&(pid, req.set, req.discipline)) {
                        Some(pr) => (
                            Rating::new(pr.mu, pr.sigma),
                            pr.ordinal,
                            Some(pr.rank_overall),
                            pr.matches_played,
                            pr.wins,
                            pr.losses,
                            pr.is_provisional,
                        ),
                        None => {
                            let base = if player.is_international {
                                Rating::international_prior(&cache.openskill_config)
                            } else {
                                Rating::default_newcomer(&cache.openskill_config)
                            };
                            (
                                base,
                                ordinal(base, &cache.openskill_config),
                                None,
                                0,
                                0,
                                0,
                                true,
                            )
                        }
                    };
                ratings_vec.push(r);
                breakdowns.push(PredictPlayerBreakdown {
                    player_id: player.player_id,
                    player_key: player.stable_key(),
                    player_url: player.url_path(),
                    name: player.name.clone(),
                    usab_id: player.usab_id.clone(),
                    feathers_url: player.feathers_url(),
                    gender: player.gender.clone(),
                    age_group: player.derived_age_group(cache.reference_year).to_string(),
                    clubs: player.clubs.clone(),
                    states: player.states.clone(),
                    country: player.country.clone(),
                    ordinal: ord,
                    mu: r.mu,
                    sigma: r.sigma,
                    rank_overall,
                    ladder_total,
                    matches_played: mp,
                    wins,
                    losses,
                    is_provisional: prov,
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

    let ref_summary = |pid: i64| -> PlayerRefSummary {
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
    };

    let event_name_of = |m: &domain::MatchRecord| -> String {
        match m.tournament_id.and_then(|tid| cache.tournaments.get(&tid)) {
            Some(t) => t.name.clone(),
            None => m
                .club_event
                .clone()
                .unwrap_or_else(|| "Club Match".to_string()),
        }
    };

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
        if m.discipline != req.discipline || !ladder_accepts_source(m.source) {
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

        let team_a_delta = req.team_a.iter().find_map(|&pid| {
            cache
                .match_deltas
                .get(&(req.set, req.discipline, pid, m.match_id))
                .copied()
        });
        let team_b_delta = req.team_b.iter().find_map(|&pid| {
            cache
                .match_deltas
                .get(&(req.set, req.discipline, pid, m.match_id))
                .copied()
        });

        direct_matches.push(H2hMatchDto {
            match_id: m.match_id,
            played_date: m.played_date,
            source: m.source,
            discipline: m.discipline,
            event_name: event_name_of(m),
            category: m.category.clone(),
            age_group: m.age_group.clone(),
            round_name: m.round_name.clone(),
            status: m.status,
            raw_score: m.raw_score.clone(),
            winner_team,
            is_exact_matchup,
            side_a_players: side_a_ids.into_iter().map(ref_summary).collect(),
            side_b_players: side_b_ids.into_iter().map(ref_summary).collect(),
            team_a_delta,
            team_b_delta,
        });
    }

    // Sort direct matches newest-first (exact reverse replay order)
    direct_matches.sort_by(|x, y| {
        let mx = &cache.matches_by_id[&x.match_id];
        let my = &cache.matches_by_id[&y.match_id];
        (
            my.played_date,
            my.source.source_rank(),
            my.tournament_id.unwrap_or(0),
            my.round_order,
            &my.match_fingerprint,
        )
            .cmp(&(
                mx.played_date,
                mx.source.source_rank(),
                mx.tournament_id.unwrap_or(0),
                mx.round_order,
                &mx.match_fingerprint,
            ))
    });

    // Common opponents & dual-line rating history (1v1 Singles)
    let mut common_opponents = Vec::new();
    let mut team_a_history = Vec::new();
    let mut team_b_history = Vec::new();

    if req.discipline == Discipline::Singles {
        let pid_a = req.team_a[0];
        let pid_b = req.team_b[0];

        let collect_history = |pid: i64| -> Vec<HistoryPointDto> {
            cache
                .player_history
                .get(&(pid, req.set, req.discipline))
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
        };
        team_a_history = collect_history(pid_a);
        team_b_history = collect_history(pid_b);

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
                    let delta_ordinal = cache
                        .match_deltas
                        .get(&(req.set, req.discipline, pid, m.match_id))
                        .copied();
                    map.entry(opp_id).or_default().push(CommonOpponentMatchDto {
                        match_id: m.match_id,
                        played_date: m.played_date,
                        source: m.source,
                        event_name: event_name_of(m),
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
            let (ord, mu, sigma, rank_overall, mp, prov) =
                match cache.player_ratings.get(&(opp_id, req.set, req.discipline)) {
                    Some(pr) => (
                        pr.ordinal,
                        pr.mu,
                        pr.sigma,
                        Some(pr.rank_overall),
                        pr.matches_played,
                        pr.is_provisional,
                    ),
                    None => {
                        let base = if opp.is_international {
                            Rating::international_prior(cfg)
                        } else {
                            Rating::default_newcomer(cfg)
                        };
                        (ordinal(base, cfg), base.mu, base.sigma, None, 0, true)
                    }
                };
            common_opponents.push(CommonOpponentDto {
                opponent: CommonOpponentInfo {
                    player_id: opp.player_id,
                    player_key: opp.stable_key(),
                    player_url: opp.url_path(),
                    name: opp.name.clone(),
                    usab_id: opp.usab_id.clone(),
                    country: opp.country.clone(),
                    is_international: opp.is_international,
                    ordinal: ord,
                    mu,
                    sigma,
                    rank_overall,
                    matches_played: mp,
                    is_provisional: prov,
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
        set: req.set,
        discipline: req.discipline,
        team_a_win_prob: probs[0],
        team_b_win_prob: probs[1],
        draw_quality,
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
