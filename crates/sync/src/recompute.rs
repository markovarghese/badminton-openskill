use anyhow::Result;
use db::{load_snapshot, load_sync_state, replace_ratings_and_history, update_sync_state, DbConn};
use domain::OpenSkillConfig;
use ratings::replay_all;
use std::time::Instant;
use tracing::info;

#[derive(Debug, Clone)]
pub struct RecomputeStats {
    pub players_count: usize,
    pub matches_count: usize,
    pub ratings_count: usize,
    pub history_count: usize,
    pub duration_ms: i64,
}

/// Run a deterministic full OpenSkill v5.2.0 replay from DB state and atomically persist
/// `player_ratings`, `rating_history`, and `sync_state.last_recompute_duration_ms`.
pub async fn recompute_ratings_in_db(
    conn: &mut DbConn,
    config: &OpenSkillConfig,
) -> Result<RecomputeStats> {
    let snap = load_snapshot(conn).await?;
    let start = Instant::now();
    let out = replay_all(&snap.players, &snap.matches, &snap.overrides, config);
    let duration_ms = start.elapsed().as_millis() as i64;

    replace_ratings_and_history(conn, &out.ratings, &out.history).await?;

    let mut sync_state = load_sync_state(conn).await?;
    sync_state.last_recompute_duration_ms = Some(duration_ms);
    update_sync_state(conn, &sync_state).await?;

    info!(
        players = snap.players.len(),
        matches = snap.matches.len(),
        ratings = out.ratings.len(),
        history = out.history.len(),
        duration_ms,
        "completed deterministic OpenSkill recompute"
    );

    Ok(RecomputeStats {
        players_count: snap.players.len(),
        matches_count: snap.matches.len(),
        ratings_count: out.ratings.len(),
        history_count: out.history.len(),
        duration_ms,
    })
}
