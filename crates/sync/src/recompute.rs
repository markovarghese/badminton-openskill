use anyhow::{Context, Result};
use db::{
    DbConn, load_replay_inputs, load_sync_state, replace_ratings_and_history, update_sync_state,
};
use domain::OpenSkillConfig;
use ratings::replay_ratings_in_place;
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
    let mut inputs = load_replay_inputs(conn).await?;
    let players_count = inputs.players.len();
    let matches_count = inputs.matches.len();
    let cfg_owned = config.clone();

    // Offload CPU-bound in-place replay so async HTTP/health tasks on 0.25 vCPU never stall,
    // and drop `inputs` inside the blocking task before persisting to keep peak RAM low.
    let (ratings, history, duration_ms) = tokio::task::spawn_blocking(move || {
        let start = Instant::now();
        let (ratings, history) = replay_ratings_in_place(
            &inputs.players,
            &mut inputs.matches,
            &inputs.overrides,
            &cfg_owned,
        );
        let duration_ms = start.elapsed().as_millis() as i64;
        drop(inputs);
        (ratings, history, duration_ms)
    })
    .await
    .context("OpenSkill replay task panicked")?;

    let ratings_count = ratings.len();
    let history_count = history.len();
    replace_ratings_and_history(conn, &ratings, &history).await?;
    drop(ratings);
    drop(history);

    let config_hash = config.config_hash_sha256();
    let mut sync_state = load_sync_state(conn).await?;
    sync_state.last_recompute_duration_ms = Some(duration_ms);
    sync_state.openskill_config_hash = Some(config_hash.clone());
    update_sync_state(conn, &sync_state).await?;

    info!(
        players = players_count,
        matches = matches_count,
        ratings = ratings_count,
        history = history_count,
        duration_ms,
        config_hash = %config_hash,
        "completed deterministic OpenSkill recompute"
    );

    Ok(RecomputeStats {
        players_count,
        matches_count,
        ratings_count,
        history_count,
        duration_ms,
    })
}

/// Check `sync_state.openskill_config_hash` against `config.config_hash_sha256()`.
/// If missing or different, recomputes all ratings and persists the new config hash.
/// Returns `Ok(Some(stats))` if recomputation ran, or `Ok(None)` if already up to date.
pub async fn ensure_openskill_config_recomputed(
    conn: &mut DbConn,
    config: &OpenSkillConfig,
) -> Result<Option<RecomputeStats>> {
    let expected_hash = config.config_hash_sha256();
    let state = load_sync_state(conn).await?;
    if state.openskill_config_hash.as_deref() == Some(expected_hash.as_str()) {
        info!(
            config_hash = %expected_hash,
            "OpenSkill config hash unchanged; skipping startup recompute"
        );
        return Ok(None);
    }

    info!(
        previous_hash = ?state.openskill_config_hash,
        expected_hash = %expected_hash,
        "OpenSkill config hash changed or unset; triggering automatic recompute"
    );
    let stats = recompute_ratings_in_db(conn, config).await?;
    Ok(Some(stats))
}
