use crate::recompute::recompute_ratings_in_db;
use anyhow::{Result, anyhow};
use db::{
    DbConn, UpsertMatchInput, ensure_usab_player_stub, load_sync_state,
    nullify_removed_club_matches, replace_overrides, update_sync_state, upsert_club_player,
    upsert_match,
};
use domain::{
    MatchSource, OpenSkillConfig, PlayerRef, compute_club_match_fingerprint,
    load_and_validate_csv_dir,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tracing::info;

#[derive(Debug, Clone)]
pub struct CsvReconcileResult {
    pub changed: bool,
    pub bundle_sha256: String,
    pub club_players_upserted: usize,
    pub club_matches_upserted: usize,
    pub overrides_applied: usize,
}

/// Validate `data/*.csv`, compare SHA-256 against `sync_state.csv_bundle_hash`, and
/// idempotently reconcile players, matches, overrides, and recompute ratings if changed.
pub async fn reconcile_csv_dir(
    conn: &mut DbConn,
    data_dir: &Path,
    force: bool,
    config: &OpenSkillConfig,
) -> Result<CsvReconcileResult> {
    let bundle = load_and_validate_csv_dir(data_dir).map_err(|errs| {
        let msgs: Vec<String> = errs.iter().map(|e| e.to_string()).collect();
        anyhow!("CSV validation failed:\n{}", msgs.join("\n"))
    })?;

    let state = load_sync_state(conn).await?;
    if !force && state.csv_bundle_hash.as_deref() == Some(bundle.bundle_sha256.as_str()) {
        info!(hash = %bundle.bundle_sha256, "data/*.csv unchanged; skipping CSV reconcile");
        return Ok(CsvReconcileResult {
            changed: false,
            bundle_sha256: bundle.bundle_sha256,
            club_players_upserted: 0,
            club_matches_upserted: 0,
            overrides_applied: 0,
        });
    }

    let mut club_key_to_pid: HashMap<String, i64> = HashMap::new();
    for p in &bundle.club_players {
        let pid = upsert_club_player(conn, p).await?;
        club_key_to_pid.insert(p.club_player_key.clone(), pid);
    }

    let mut usab_cache: HashMap<String, i64> = HashMap::new();
    let mut active_club_match_keys: HashSet<String> = HashSet::new();
    let mut club_matches_upserted = 0usize;

    for m in &bundle.club_matches {
        active_club_match_keys.insert(m.match_key.clone());
        let a1 = resolve_player_ref(conn, &m.team_a_p1, &club_key_to_pid, &mut usab_cache).await?;
        let a2 = match &m.team_a_p2 {
            Some(r) => Some(resolve_player_ref(conn, r, &club_key_to_pid, &mut usab_cache).await?),
            None => None,
        };
        let b1 = resolve_player_ref(conn, &m.team_b_p1, &club_key_to_pid, &mut usab_cache).await?;
        let b2 = match &m.team_b_p2 {
            Some(r) => Some(resolve_player_ref(conn, r, &club_key_to_pid, &mut usab_cache).await?),
            None => None,
        };

        let fp = compute_club_match_fingerprint(&m.match_key);
        upsert_match(
            conn,
            &UpsertMatchInput {
                source: MatchSource::Club,
                match_fingerprint: fp,
                external_key: Some(m.match_key.clone()),
                tournament_id: None,
                club_event: Some(m.club_event.clone()),
                played_date: m.played_date,
                discipline: m.discipline,
                category: None,
                age_group: None,
                round_name: m.notes.clone(),
                round_order: 0,
                team_a_p1: a1,
                team_a_p2: a2,
                team_b_p1: b1,
                team_b_p2: b2,
                winner_side: m.winner,
                raw_score: if m.scores.is_empty() {
                    None
                } else {
                    Some(m.scores.clone())
                },
                status: m.status,
                duration_minutes: None,
            },
        )
        .await?;
        club_matches_upserted += 1;
    }

    let removed_nullified = nullify_removed_club_matches(conn, &active_club_match_keys).await?;
    replace_overrides(conn, &bundle.match_overrides).await?;

    // Recompute ratings BEFORE persisting csv_bundle_hash so transient recompute failures retry cleanly.
    recompute_ratings_in_db(conn, config).await?;

    let mut final_state = load_sync_state(conn).await?;
    final_state.csv_bundle_hash = Some(bundle.bundle_sha256.clone());
    update_sync_state(conn, &final_state).await?;

    info!(
        club_players = bundle.club_players.len(),
        club_matches = club_matches_upserted,
        removed_nullified,
        overrides = bundle.match_overrides.len(),
        hash = %bundle.bundle_sha256,
        "reconciled data/*.csv and recomputed ratings"
    );

    Ok(CsvReconcileResult {
        changed: true,
        bundle_sha256: bundle.bundle_sha256,
        club_players_upserted: bundle.club_players.len(),
        club_matches_upserted,
        overrides_applied: bundle.match_overrides.len(),
    })
}

async fn resolve_player_ref(
    conn: &mut DbConn,
    pref: &PlayerRef,
    club_map: &HashMap<String, i64>,
    usab_cache: &mut HashMap<String, i64>,
) -> Result<i64> {
    match pref {
        PlayerRef::Club(key) => club_map
            .get(key)
            .copied()
            .ok_or_else(|| anyhow!("unknown club player key '{key}'")),
        PlayerRef::Usab(uid) => {
            if let Some(&pid) = usab_cache.get(uid) {
                return Ok(pid);
            }
            let pid = ensure_usab_player_stub(conn, uid, "").await?;
            usab_cache.insert(uid.clone(), pid);
            Ok(pid)
        }
    }
}
