use crate::feathers_client::{FeathersClient, FeathersPlayerMatch, FeathersTournamentDetail};
use crate::recompute::recompute_ratings_in_db;
use anyhow::Result;
use chrono::{NaiveDate, Utc};
use db::{
    DbConfig, DbConn, UpsertMatchInput, UpsertUsabPlayerInput, ensure_international_player,
    ensure_usab_player_stub, load_active_usab_matches_for_nullification, load_all_players,
    load_all_tournaments, load_existing_usab_match_states, load_same_match_pairs, load_sync_state,
    load_tournament_international_countries, nullify_match, refresh_international_genders,
    restore_match, update_sync_state, upsert_match, upsert_tournament, upsert_usab_player,
};
use domain::{
    Discipline, MatchSource, MatchStatus, OpenSkillConfig, Tournament, WinnerSide,
    canonicalize_score_string, canonicalize_teams, compute_match_fingerprint,
    make_international_key, normalize_name, parse_score, round_to_order, strip_seeding_suffix,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use tracing::{info, warn};

/// A nullified match whose other copy was active when the sync started.
struct KnownDuplicate {
    match_id: i64,
    /// Players in this copy but not in an active one.
    players: Vec<i64>,
    /// Set when a profile listed this copy but Step 4 left it nullified.
    skipped_status: Option<MatchStatus>,
}

/// Stored as the country of a player who isn't a known USAB player and whose country isn't given.
const UNKNOWN_COUNTRY: &str = "INTL";

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub force: bool,
    pub limit_tournaments: Option<usize>,
    pub limit_players: Option<usize>,
    pub rolling_sweep_limit: usize,
    pub known_db_mtime: Option<String>,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            force: false,
            limit_tournaments: None,
            limit_players: None,
            rolling_sweep_limit: 150,
            known_db_mtime: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SyncReport {
    pub skipped_unchanged: bool,
    pub db_mtime: String,
    pub tournaments_checked: usize,
    pub tournaments_changed: usize,
    pub players_synced: usize,
    pub matches_upserted: usize,
    pub matches_changed: usize,
    pub matches_nullified: usize,
}

/// Compute a deterministic SHA-256 checksum over a tournament's `(category, age_group, player_id, wins, losses)` table.
pub fn compute_tournament_wl_checksum(detail: &FeathersTournamentDetail) -> String {
    let mut rows: Vec<String> = Vec::new();
    for ev in &detail.events {
        for p in &ev.players {
            rows.push(format!(
                "{}|{}|{}|{}|{}",
                ev.category.trim().to_ascii_uppercase(),
                ev.age_group.trim().to_ascii_uppercase(),
                p.player_id.trim(),
                p.wins,
                p.losses
            ));
        }
    }
    rows.sort();
    let mut hasher = Sha256::new();
    for row in rows {
        hasher.update(row.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

/// Determine whether a `(player_id, country)` pair represents a domestic USAB player
/// (whose `/api/player/<id>` profile should be fetched) vs an international PanAm opponent.
pub fn is_domestic_usab_id(player_id: &str, country: &str) -> bool {
    let id = player_id.trim();
    let c = country.trim().to_ascii_uppercase();
    if id.is_empty() || id.starts_with("bwf_") || !id.chars().all(|ch| ch.is_ascii_digit()) {
        return false;
    }
    c.is_empty() || c == "USA"
}

/// Run the full `16feathers.org` sync workflow.
///
/// Step 1 checks `/api/db-mtime` *before* connecting to SQL Server so Azure SQL Serverless
/// remains auto-paused when nothing changed upstream.
pub async fn run_feathers_sync(
    db_cfg: &DbConfig,
    client: &FeathersClient,
    opts: &SyncOptions,
    openskill_cfg: &OpenSkillConfig,
) -> Result<SyncReport> {
    let remote_mtime = client.fetch_db_mtime().await?;

    // Fast no-DB-wakeup short-circuit when caller provided last known mtime from RankingsCache
    if !opts.force && opts.known_db_mtime.as_deref() == Some(remote_mtime.as_str()) {
        info!(db_mtime = %remote_mtime, "16feathers db-mtime unchanged (in-memory check); skipping without waking DB");
        return Ok(SyncReport {
            skipped_unchanged: true,
            db_mtime: remote_mtime,
            tournaments_checked: 0,
            tournaments_changed: 0,
            players_synced: 0,
            matches_upserted: 0,
            matches_changed: 0,
            matches_nullified: 0,
        });
    }

    let mut conn = DbConn::connect(db_cfg).await?;
    let mut sync_state = load_sync_state(&mut conn).await?;

    if !opts.force && sync_state.feathers_db_mtime.as_deref() == Some(remote_mtime.as_str()) {
        info!(db_mtime = %remote_mtime, "16feathers db-mtime unchanged (DB check); skipping sync");
        return Ok(SyncReport {
            skipped_unchanged: true,
            db_mtime: remote_mtime,
            tournaments_checked: 0,
            tournaments_changed: 0,
            players_synced: 0,
            matches_upserted: 0,
            matches_changed: 0,
            matches_nullified: 0,
        });
    }

    sync_state.last_sync_started_at = Some(Utc::now());
    update_sync_state(&mut conn, &sync_state).await?;

    // Step 2: Fetch tournament catalog & diff per-tournament W/L checksums
    let existing_tournaments: HashMap<i64, Tournament> = load_all_tournaments(&mut conn)
        .await?
        .into_iter()
        .map(|t| (t.tournament_id, t))
        .collect();

    let catalog = client.fetch_tournaments().await?;
    let mut summaries = Vec::new();
    for list in catalog.by_year.into_values() {
        summaries.extend(list);
    }
    // Sort newest first so `--limit-tournaments` / `--limit-players` smoke tests grab recent events
    summaries.sort_by(|a, b| {
        b.start_date
            .cmp(&a.start_date)
            .then_with(|| b.id.cmp(&a.id))
    });

    if let Some(limit_t) = opts.limit_tournaments {
        summaries.truncate(limit_t);
    }

    let mut affected_usab_ids: BTreeSet<String> = BTreeSet::new();
    let mut tournaments_checked = 0usize;
    let mut tournaments_changed = 0usize;
    let mut tournament_fetch_errors = 0usize;
    let mut cleanly_fetched_tournaments: HashSet<i64> = HashSet::new();
    // Defer persisting new wl_checksum_sha256 until all affected domestic players succeed in Step 4.
    let mut pending_tournament_checksums: Vec<(Tournament, Vec<String>)> = Vec::new();
    // Map tournament_id -> (normalized_name -> country) so international doubles partners resolve
    // the same country key as when they appear on the opponent side.
    let mut intl_country_by_tournament: HashMap<i64, HashMap<String, String>> = HashMap::new();

    for summary in &summaries {
        // When smoke-testing with `--limit-players`, stop scanning tournaments once we have
        // enough candidate players to avoid unnecessary requests.
        if let Some(limit_p) = opts.limit_players
            && affected_usab_ids.len() >= limit_p
            && tournaments_checked >= 1
        {
            break;
        }

        let detail = match client.fetch_tournament(summary.id).await {
            Ok(d) => d,
            Err(e) => {
                tournament_fetch_errors += 1;
                warn!(tournament_id = summary.id, error = %e, "failed fetching tournament detail; continuing");
                continue;
            }
        };
        tournaments_checked += 1;
        cleanly_fetched_tournaments.insert(detail.id);

        let checksum = compute_tournament_wl_checksum(&detail);
        let prev_checksum = existing_tournaments
            .get(&detail.id)
            .and_then(|t| t.wl_checksum_sha256.clone());

        let mut tourney_domestic_ids = Vec::new();
        let intl_map = intl_country_by_tournament.entry(detail.id).or_default();
        for ev in &detail.events {
            for p in &ev.players {
                if is_domestic_usab_id(&p.player_id, &p.country) {
                    tourney_domestic_ids.push(p.player_id.trim().to_string());
                } else {
                    let c = p.country.trim();
                    if !c.is_empty() && !c.eq_ignore_ascii_case("USA") {
                        let clean = normalize_name(&p.name);
                        if !clean.is_empty() {
                            intl_map.insert(clean, c.to_ascii_uppercase());
                        }
                    }
                }
            }
        }

        let is_changed = opts.force || prev_checksum.as_deref() != Some(checksum.as_str());
        if is_changed {
            tournaments_changed += 1;
            for uid in &tourney_domestic_ids {
                affected_usab_ids.insert(uid.clone());
            }
        }

        let (city, state) = detail
            .venues
            .first()
            .map(|v| {
                (
                    v.city.clone().or_else(|| summary.city.clone()),
                    v.state.clone().or_else(|| summary.state.clone()),
                )
            })
            .unwrap_or_else(|| (summary.city.clone(), summary.state.clone()));

        let tourney_row = Tournament {
            tournament_id: detail.id,
            source: MatchSource::Usab,
            name: detail.name,
            tournament_type: detail
                .tournament_type
                .or_else(|| summary.tournament_type.clone()),
            start_date: parse_opt_date(
                detail
                    .start_date
                    .as_deref()
                    .or(summary.start_date.as_deref()),
            ),
            end_date: parse_opt_date(detail.end_date.as_deref().or(summary.end_date.as_deref())),
            region: detail.region.or_else(|| summary.region.clone()),
            city,
            state,
            wl_checksum_sha256: if is_changed {
                prev_checksum.clone()
            } else {
                Some(checksum.clone())
            },
            last_synced_at: Some(Utc::now()),
        };

        upsert_tournament(&mut conn, &tourney_row).await?;

        if is_changed {
            let mut finalized = tourney_row;
            finalized.wl_checksum_sha256 = Some(checksum);
            pending_tournament_checksums.push((finalized, tourney_domestic_ids));
        }
    }

    // Seed player/international caches once from DB so rolling sweep + Step 4 avoid redundant lookups
    let all_existing_players = load_all_players(&mut conn).await?;
    let mut usab_pid_cache: HashMap<String, i64> = HashMap::new();
    let mut intl_pid_cache: HashMap<String, i64> = HashMap::new();
    for p in &all_existing_players {
        if let Some(ref uid) = p.usab_id {
            usab_pid_cache.insert(uid.clone(), p.player_id);
        }
        if let Some(ref ikey) = p.international_key {
            intl_pid_cache.insert(ikey.clone(), p.player_id);
        }
    }

    // Players only ever seen as a partner or opponent have no profile data yet. A full sync fetches
    // them; a limited one doesn't, as following every opponent could reach the whole site.
    let is_full_sync = opts.limit_players.is_none() && opts.limit_tournaments.is_none();
    let unprofiled_usab_ids: Vec<String> = if is_full_sync {
        all_existing_players
            .iter()
            .filter(|p| !p.is_international && p.last_synced_at.is_none())
            .filter_map(|p| p.usab_id.clone())
            .collect()
    } else {
        Vec::new()
    };

    // Copies nullified because another copy of the same match is active
    let mut known_duplicates: HashMap<String, KnownDuplicate> = HashMap::new();
    for pair in load_same_match_pairs(&mut conn).await? {
        if pair.is_nullified {
            known_duplicates
                .entry(pair.match_fingerprint)
                .or_insert_with(|| KnownDuplicate {
                    match_id: pair.match_id,
                    players: Vec::new(),
                    skipped_status: None,
                })
                .players
                .extend(pair.own_players);
        }
    }

    // Profiles don't give partners' countries. For tournaments this sync didn't fetch, use the ones
    // stored from when it did, or their matches would be stored again under an unknown country.
    for (tournament_id, name, country) in load_tournament_international_countries(&mut conn).await?
    {
        if !cleanly_fetched_tournaments.contains(&tournament_id) {
            intl_country_by_tournament
                .entry(tournament_id)
                .or_default()
                .entry(normalize_name(&name))
                .or_insert(country);
        }
    }

    // Step 3: Add rolling sweep of active USAB players to catch score-only edits
    let mut rolling_cursor = sync_state.rolling_cursor_player_id.unwrap_or(0);
    if opts.rolling_sweep_limit > 0 && opts.limit_players.is_none() {
        let active_usab: Vec<_> = all_existing_players
            .iter()
            .filter(|p| {
                !p.is_international
                    && !p.is_inactive
                    && p.usab_id.is_some()
                    && p.last_synced_at.is_some()
            })
            .collect();

        let start_cursor = rolling_cursor;
        let mut picked = 0usize;
        for p in active_usab.iter().filter(|p| p.player_id > start_cursor) {
            if picked >= opts.rolling_sweep_limit {
                break;
            }
            if let Some(ref uid) = p.usab_id {
                rolling_cursor = p.player_id;
                if affected_usab_ids.insert(uid.clone()) {
                    picked += 1;
                }
            }
        }
        if picked < opts.rolling_sweep_limit {
            for p in active_usab.iter().filter(|p| p.player_id <= start_cursor) {
                if picked >= opts.rolling_sweep_limit {
                    break;
                }
                if let Some(ref uid) = p.usab_id {
                    rolling_cursor = p.player_id;
                    if affected_usab_ids.insert(uid.clone()) {
                        picked += 1;
                    }
                }
            }
        }
    }
    drop(all_existing_players);

    let mut target_players: VecDeque<String> = affected_usab_ids.iter().cloned().collect();
    if let Some(limit_p) = opts.limit_players {
        target_players.truncate(limit_p);
    }
    let mut queued_usab_ids = affected_usab_ids.clone();
    for uid in unprofiled_usab_ids {
        if queued_usab_ids.insert(uid.clone()) {
            target_players.push_back(uid);
        }
    }

    // Step 4: Fetch player profiles, deduplicate & upsert matches
    let mut players_synced = 0usize;
    let mut player_fetch_errors = 0usize;
    let mut failed_usab_ids: HashSet<String> = HashSet::new();
    let mut matches_upserted = 0usize;
    let mut matches_changed = 0usize;
    let mut refreshed_player_ids: HashSet<i64> = HashSet::new();
    // (match, player) for each match on a player's own profile
    let mut own_profile_matches: HashSet<(u64, i64)> = HashSet::new();
    let mut seen_fps_by_tournament: HashMap<i64, HashSet<String>> = HashMap::new();
    let mut existing_usab_match_states = load_existing_usab_match_states(&mut conn).await?;
    let mut known_tournaments: HashSet<i64> = load_all_tournaments(&mut conn)
        .await?
        .into_iter()
        .map(|t| t.tournament_id)
        .collect();

    let mut same_name_players_queued = !is_full_sync;
    loop {
        let Some(usab_id) = target_players.pop_front() else {
            if same_name_players_queued {
                break;
            }
            // Only the players' own profiles can settle which copy of a match stored twice is right
            // (Step 5a), so fetch any that this sync hasn't
            same_name_players_queued = true;
            let disputed: HashSet<i64> = load_same_match_pairs(&mut conn)
                .await?
                .into_iter()
                .filter(|pair| !pair.is_nullified)
                .flat_map(|pair| pair.own_players)
                .collect();
            let mut disputed_usab_ids: Vec<&String> = usab_pid_cache
                .iter()
                .filter(|(_, pid)| disputed.contains(pid))
                .map(|(uid, _)| uid)
                .collect();
            disputed_usab_ids.sort();
            for uid in disputed_usab_ids {
                if queued_usab_ids.insert(uid.clone()) {
                    target_players.push_back(uid.clone());
                }
            }
            continue;
        };
        let profile = match client.fetch_player(&usab_id).await {
            Ok(p) => p,
            // Not counted as a sync failure, so a profile that doesn't exist can't keep every sync
            // from completing. The next sync retries.
            Err(e) if !affected_usab_ids.contains(&usab_id) => {
                warn!(usab_id = %usab_id, error = %e, "failed fetching extra player profile; will retry next sync");
                continue;
            }
            Err(e) => {
                player_fetch_errors += 1;
                failed_usab_ids.insert(usab_id.clone());
                warn!(usab_id = %usab_id, error = %e, "failed fetching player profile; skipping");
                continue;
            }
        };

        let self_pid = upsert_usab_player(
            &mut conn,
            &UpsertUsabPlayerInput {
                usab_id: profile.usab_id.clone(),
                name: strip_seeding_suffix(&profile.name),
                gender: profile.gender.clone().filter(|g| !g.trim().is_empty()),
                clubs: profile.clubs.clone(),
                states: profile.states.clone(),
                est_birth_year: profile.est_birth_year,
                is_inactive: profile.inactive,
                is_alumni: profile.alumni,
            },
        )
        .await?;

        usab_pid_cache.insert(profile.usab_id.clone(), self_pid);
        refreshed_player_ids.insert(self_pid);
        players_synced += 1;
        let mut new_usab_ids: Vec<String> = Vec::new();

        for pt in &profile.tournaments {
            // Ensure tournament row exists even for older tournaments not fetched during limited smoke tests
            if !known_tournaments.contains(&pt.tournament_id) {
                upsert_tournament(
                    &mut conn,
                    &Tournament {
                        tournament_id: pt.tournament_id,
                        source: MatchSource::Usab,
                        name: if pt.name.is_empty() {
                            format!("Tournament {}", pt.tournament_id)
                        } else {
                            pt.name.clone()
                        },
                        tournament_type: pt.tournament_type.clone(),
                        start_date: parse_opt_date(pt.start_date.as_deref()),
                        end_date: parse_opt_date(pt.start_date.as_deref()),
                        region: None,
                        city: pt.city.clone(),
                        state: pt.state.clone(),
                        wl_checksum_sha256: None,
                        last_synced_at: Some(Utc::now()),
                    },
                )
                .await?;
                known_tournaments.insert(pt.tournament_id);
            }

            let tournament_default_date = parse_opt_date(pt.start_date.as_deref());

            for ev in &pt.events {
                let Some(discipline) = Discipline::from_category(&ev.category) else {
                    continue;
                };

                for m in &ev.matches {
                    if let Some((fp, changed)) = ingest_player_match(
                        &mut conn,
                        pt.tournament_id,
                        tournament_default_date,
                        &ev.category,
                        &ev.age_group,
                        discipline,
                        self_pid,
                        &profile.usab_id,
                        m,
                        intl_country_by_tournament.get(&pt.tournament_id),
                        &mut usab_pid_cache,
                        &mut intl_pid_cache,
                        &mut new_usab_ids,
                        &mut known_duplicates,
                        &mut existing_usab_match_states,
                    )
                    .await?
                    {
                        own_profile_matches.insert((fingerprint_prefix(&fp), self_pid));
                        seen_fps_by_tournament
                            .entry(pt.tournament_id)
                            .or_default()
                            .insert(fp);
                        matches_upserted += 1;
                        if changed {
                            matches_changed += 1;
                        }
                    }
                }
            }
        }

        if is_full_sync {
            for uid in new_usab_ids {
                if queued_usab_ids.insert(uid.clone()) {
                    target_players.push_back(uid);
                }
            }
        }
    }

    // Drop match state cache before Step 5 / recompute to minimize peak RAM on 0.5 GiB containers
    drop(existing_usab_match_states);

    // Step 5: Soft-nullification detection for vanished upstream matches
    // Only run on full (non-limited) syncs and only for tournaments fetched cleanly in Step 2,
    // so partial fetches or missing international country maps never cause false nullifications.
    let mut matches_nullified = 0usize;
    if !refreshed_player_ids.is_empty()
        && opts.limit_players.is_none()
        && opts.limit_tournaments.is_none()
    {
        let player_is_intl: HashMap<i64, bool> = load_all_players(&mut conn)
            .await?
            .into_iter()
            .map(|p| (p.player_id, p.is_international))
            .collect();
        let existing_matches = load_active_usab_matches_for_nullification(&mut conn).await?;

        for m in existing_matches {
            if !cleanly_fetched_tournaments.contains(&m.tournament_id) {
                continue;
            }
            let domestic_participants: Vec<i64> = m
                .all_player_ids()
                .into_iter()
                .filter(|pid| !player_is_intl.get(pid).copied().unwrap_or(false))
                .collect();
            if domestic_participants.is_empty() {
                continue;
            }
            let all_refreshed = domestic_participants
                .iter()
                .all(|pid| refreshed_player_ids.contains(pid));
            if !all_refreshed {
                continue;
            }
            let was_seen = seen_fps_by_tournament
                .get(&m.tournament_id)
                .is_some_and(|fps| fps.contains(&m.match_fingerprint));
            if !was_seen {
                nullify_match(
                    &mut conn,
                    m.match_id,
                    "removed from all participating players' 16feathers profiles",
                )
                .await?;
                matches_nullified += 1;
            }
        }
    }

    // Step 5 may have nullified the active copy of a match that Step 4 skipped the other copy of.
    // A profile still lists that one, so make it count again.
    if known_duplicates
        .values()
        .any(|duplicate| duplicate.skipped_status.is_some())
    {
        let still_duplicates: HashSet<i64> = load_same_match_pairs(&mut conn)
            .await?
            .into_iter()
            .filter(|pair| pair.is_nullified)
            .map(|pair| pair.match_id)
            .collect();
        for duplicate in known_duplicates.values() {
            if let Some(status) = duplicate.skipped_status
                && !still_duplicates.contains(&duplicate.match_id)
            {
                restore_match(
                    &mut conn,
                    duplicate.match_id,
                    status,
                    "the other copy of this match was removed from 16feathers profiles",
                )
                .await?;
                matches_changed += 1;
            }
        }
    }

    // Step 5a: 16feathers.org sometimes links an opponent or partner to someone else with the same
    // name, so one match is stored under two different players. Keep the copy with the right player.
    if is_full_sync {
        // Whether each player is a USAB one; players of unknown country are left out
        let identified_is_usab: HashMap<i64, bool> = load_all_players(&mut conn)
            .await?
            .into_iter()
            .filter(|p| p.country.as_deref() != Some(UNKNOWN_COUNTRY))
            .map(|p| (p.player_id, !p.is_international))
            .collect();
        let is_unknown = |pid: &i64| !identified_is_usab.contains_key(pid);
        let is_usab = |pid: &i64| identified_is_usab.get(pid) == Some(&true);

        let pairs = load_same_match_pairs(&mut conn).await?;
        // A player's own profile can have the wrong partner or opponent too, so their match may be
        // stored as any of its copies
        let mut copies: HashMap<&str, BTreeSet<&str>> = HashMap::new();
        for pair in &pairs {
            let (own, other) = (&*pair.match_fingerprint, &*pair.other_fingerprint);
            copies.entry(own).or_default().extend([own, other]);
            copies.entry(other).or_default().extend([own, other]);
        }

        let mut duplicates: BTreeSet<i64> = BTreeSet::new();
        for pair in pairs.iter().filter(|pair| !pair.is_nullified) {
            let on_own_profile = |pid: &i64| {
                copies[&*pair.match_fingerprint]
                    .iter()
                    .any(|fp| own_profile_matches.contains(&(fingerprint_prefix(fp), *pid)))
            };
            let not_on_own_profile =
                |pid: &i64| refreshed_player_ids.contains(pid) && !on_own_profile(pid);

            let own_players_unknown = pair.own_players.iter().all(is_unknown);
            let own_players_disproved = pair
                .own_players
                .iter()
                .all(|pid| is_usab(pid) && not_on_own_profile(pid));
            let others_on_own_profile = pair
                .other_players
                .iter()
                .all(|pid| is_usab(pid) && on_own_profile(pid));
            let own_players_wrong = pair.own_players.iter().all(|pid| {
                if is_usab(pid) {
                    not_on_own_profile(pid)
                } else {
                    is_unknown(pid) || others_on_own_profile
                }
            });
            let other_players_right = pair.other_players.iter().all(|pid| {
                if is_usab(pid) {
                    on_own_profile(pid) || (own_players_unknown && !not_on_own_profile(pid))
                } else {
                    !is_unknown(pid) || own_players_disproved
                }
            });
            if own_players_wrong && other_players_right {
                duplicates.insert(pair.match_id);
            }
        }
        if !duplicates.is_empty() {
            info!(
                duplicates = duplicates.len(),
                "nullifying matches stored twice under players with the same name"
            );
        }
        for match_id in duplicates {
            nullify_match(
                &mut conn,
                match_id,
                "duplicate: the same match is stored under another player with the same name",
            )
            .await?;
            matches_nullified += 1;
        }
    }

    // Step 5b: Finalize tournament checksums ONLY for tournaments with zero failed player fetches
    if opts.limit_players.is_none() {
        for (tourney_row, domestic_ids) in pending_tournament_checksums {
            let any_failed = domestic_ids.iter().any(|uid| failed_usab_ids.contains(uid));
            if !any_failed {
                upsert_tournament(&mut conn, &tourney_row).await?;
            } else {
                warn!(
                    tournament_id = tourney_row.tournament_id,
                    "deferring tournament wl_checksum update because one or more player fetches failed"
                );
            }
        }
    }

    // Step 5c: Derive international players' genders from all stored matches, so the result doesn't
    // depend on which profile or event was loaded first
    let genders_changed = refresh_international_genders(&mut conn).await?;
    if genders_changed > 0 {
        info!(genders_changed, "updated international players' genders");
    }

    // Step 6: Full deterministic recompute + update sync_state
    recompute_ratings_in_db(&mut conn, openskill_cfg).await?;

    let had_fetch_errors = tournament_fetch_errors > 0 || player_fetch_errors > 0;
    let mut final_state = load_sync_state(&mut conn).await?;
    // Only record feathers_db_mtime as fully synced when not truncated AND zero fetches failed
    if opts.limit_players.is_none() && opts.limit_tournaments.is_none() && !had_fetch_errors {
        final_state.feathers_db_mtime = Some(remote_mtime.clone());
    } else if had_fetch_errors {
        warn!(
            tournament_fetch_errors,
            player_fetch_errors,
            "not advancing feathers_db_mtime due to transient fetch errors; next sync will retry"
        );
    }
    final_state.last_sync_completed_at = Some(Utc::now());
    if player_fetch_errors == 0 {
        final_state.rolling_cursor_player_id = Some(rolling_cursor);
    }
    update_sync_state(&mut conn, &final_state).await?;

    info!(
        tournaments_checked,
        tournaments_changed,
        players_synced,
        matches_upserted,
        matches_changed,
        matches_nullified,
        "completed 16feathers sync pass"
    );

    Ok(SyncReport {
        skipped_unchanged: false,
        db_mtime: remote_mtime,
        tournaments_checked,
        tournaments_changed,
        players_synced,
        matches_upserted,
        matches_changed,
        matches_nullified,
    })
}

#[allow(clippy::too_many_arguments)]
async fn ingest_player_match(
    conn: &mut DbConn,
    tournament_id: i64,
    fallback_date: Option<NaiveDate>,
    category: &str,
    age_group: &str,
    discipline: Discipline,
    self_pid: i64,
    self_usab_id: &str,
    m: &FeathersPlayerMatch,
    tourney_intl_countries: Option<&HashMap<String, String>>,
    usab_pid_cache: &mut HashMap<String, i64>,
    intl_pid_cache: &mut HashMap<String, i64>,
    new_usab_ids: &mut Vec<String>,
    known_duplicates: &mut HashMap<String, KnownDuplicate>,
    existing_usab_match_states: &mut HashMap<String, (WinnerSide, Option<String>, MatchStatus)>,
) -> Result<Option<(String, bool)>> {
    let result_upper = m.result.trim().to_ascii_uppercase();
    let self_won = match result_upper.as_str() {
        "W" => true,
        "L" => false,
        _ => return Ok(None),
    };

    let played_date = parse_opt_date(Some(&m.date))
        .or(fallback_date)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(2021, 1, 1).unwrap());

    // Resolve self side (key -> player_id)
    let mut self_side: Vec<(String, i64)> = vec![(format!("usab:{self_usab_id}"), self_pid)];
    if discipline == Discipline::Doubles {
        let partner_id = m.partner_id.trim();
        let partner_name = m.partner.trim();
        if partner_id.is_empty() && partner_name.is_empty() {
            return Ok(None);
        }
        let (pkey, ppid) = if is_domestic_usab_id(partner_id, "") {
            let pid = if let Some(&cached) = usab_pid_cache.get(partner_id) {
                cached
            } else {
                let p = ensure_usab_player_stub(conn, partner_id, partner_name).await?;
                usab_pid_cache.insert(partner_id.to_string(), p);
                new_usab_ids.push(partner_id.to_string());
                p
            };
            (format!("usab:{partner_id}"), pid)
        } else {
            let clean = if partner_name.is_empty() {
                format!("International {partner_id}")
            } else {
                strip_seeding_suffix(partner_name)
            };
            let norm = normalize_name(&clean);
            let country = tourney_intl_countries
                .and_then(|map| map.get(&norm))
                .cloned()
                .unwrap_or_else(|| UNKNOWN_COUNTRY.to_string());
            let key = make_international_key(&clean, &country);
            let pid = if let Some(&cached) = intl_pid_cache.get(&key) {
                cached
            } else {
                let p = ensure_international_player(conn, &clean, &country).await?;
                intl_pid_cache.insert(key.clone(), p);
                p
            };
            (key, pid)
        };
        self_side.push((pkey, ppid));
    }

    // Resolve opponent side (split combined "A / B" string cleanly without breaking seeding brackets like "[3/4]")
    let split_fallback_opps: Vec<String> = if m.opponent.trim().is_empty() {
        Vec::new()
    } else if discipline == Discipline::Doubles {
        if m.opponent.contains(" / ") {
            m.opponent
                .split(" / ")
                .map(strip_seeding_suffix)
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            strip_seeding_suffix(&m.opponent)
                .split('/')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        }
    } else {
        vec![strip_seeding_suffix(&m.opponent)]
    };

    let opp_count = m
        .opponent_names
        .len()
        .max(m.opponent_ids.len())
        .max(split_fallback_opps.len());
    let expected_size = match discipline {
        Discipline::Singles => 1,
        Discipline::Doubles => 2,
    };
    if opp_count < expected_size {
        return Ok(None);
    }

    let mut opp_side: Vec<(String, i64)> = Vec::with_capacity(expected_size);
    for idx in 0..expected_size {
        let oid = m.opponent_ids.get(idx).map(|s| s.trim()).unwrap_or("");
        let oname = m
            .opponent_names
            .get(idx)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .or_else(|| split_fallback_opps.get(idx).map(String::as_str))
            .unwrap_or("");
        let ocountry = m
            .opponent_countries
            .get(idx)
            .map(|s| s.trim())
            .unwrap_or("");

        if is_domestic_usab_id(oid, ocountry) {
            let pid = if let Some(&cached) = usab_pid_cache.get(oid) {
                cached
            } else {
                let p = ensure_usab_player_stub(conn, oid, oname).await?;
                usab_pid_cache.insert(oid.to_string(), p);
                new_usab_ids.push(oid.to_string());
                p
            };
            opp_side.push((format!("usab:{oid}"), pid));
        } else {
            let clean_name = if oname.is_empty() {
                format!("International {oid}")
            } else {
                strip_seeding_suffix(oname)
            };
            let norm = normalize_name(&clean_name);
            let country = if !ocountry.is_empty() && !ocountry.eq_ignore_ascii_case("USA") {
                ocountry.to_ascii_uppercase()
            } else {
                tourney_intl_countries
                    .and_then(|map| map.get(&norm))
                    .cloned()
                    .unwrap_or_else(|| UNKNOWN_COUNTRY.to_string())
            };
            let key = make_international_key(&clean_name, &country);
            let pid = if let Some(&cached) = intl_pid_cache.get(&key) {
                cached
            } else {
                let p = ensure_international_player(conn, &clean_name, &country).await?;
                intl_pid_cache.insert(key.clone(), p);
                p
            };
            opp_side.push((key, pid));
        }
    }

    let mut key_to_pid: HashMap<String, i64> = HashMap::new();
    for (k, pid) in self_side.iter().chain(opp_side.iter()) {
        key_to_pid.insert(k.clone(), *pid);
    }

    let self_keys: Vec<String> = self_side.iter().map(|(k, _)| k.clone()).collect();
    let opp_keys: Vec<String> = opp_side.iter().map(|(k, _)| k.clone()).collect();

    let (winner_keys, loser_keys) = if self_won {
        (&self_keys, &opp_keys)
    } else {
        (&opp_keys, &self_keys)
    };

    let (team_a_keys, team_b_keys, winner_side) = canonicalize_teams(winner_keys, loser_keys);
    let fp = compute_match_fingerprint(
        Some(tournament_id),
        category,
        age_group,
        &m.round,
        &team_a_keys,
        &team_b_keys,
        played_date,
    );

    // Canonicalize & orient score winner-first identically from both winner and loser perspectives
    let oriented_score = canonicalize_score_string(&m.score, !self_won);

    let status = match parse_score(&oriented_score) {
        Ok(parsed) => parsed.inferred_status(),
        Err(_) => {
            if oriented_score.to_ascii_lowercase().contains("walkover") {
                MatchStatus::Walkover
            } else if oriented_score.to_ascii_lowercase().contains("ret") {
                MatchStatus::Retired
            } else {
                MatchStatus::Completed
            }
        }
    };

    let raw_score_opt = if oriented_score.is_empty() {
        None
    } else {
        Some(oriented_score)
    };

    // Leave a known duplicate nullified, unless its score changed or one of the players in question
    // has it on their own profile. Step 5 restores it if the other copy turns out to be gone.
    if let Some(duplicate) = known_duplicates.get_mut(&fp)
        && !duplicate.players.contains(&self_pid)
        && let Some((prev_w, prev_sc, MatchStatus::Nullified)) = existing_usab_match_states.get(&fp)
        && *prev_w == winner_side
        && *prev_sc == raw_score_opt
    {
        duplicate.skipped_status = Some(status);
        return Ok(Some((fp, false)));
    }

    // Fast path: skip DB round-trip when this match already exists with identical winner/score/status
    if let Some((prev_w, prev_sc, prev_st)) = existing_usab_match_states.get(&fp)
        && *prev_w == winner_side
        && *prev_sc == raw_score_opt
        && *prev_st == status
    {
        return Ok(Some((fp, false)));
    }

    let a1 = key_to_pid[&team_a_keys[0]];
    let a2 = team_a_keys.get(1).map(|k| key_to_pid[k]);
    let b1 = key_to_pid[&team_b_keys[0]];
    let b2 = team_b_keys.get(1).map(|k| key_to_pid[k]);

    let (_, changed) = upsert_match(
        conn,
        &UpsertMatchInput {
            source: MatchSource::Usab,
            match_fingerprint: fp.clone(),
            external_key: None,
            tournament_id: Some(tournament_id),
            club_event: None,
            played_date,
            discipline,
            category: Some(category.to_ascii_uppercase()),
            age_group: if age_group.trim().is_empty() {
                None
            } else {
                Some(age_group.trim().to_string())
            },
            round_name: if m.round.trim().is_empty() {
                None
            } else {
                Some(m.round.trim().to_string())
            },
            round_order: round_to_order(&m.round),
            team_a_p1: a1,
            team_a_p2: a2,
            team_b_p1: b1,
            team_b_p2: b2,
            winner_side,
            raw_score: raw_score_opt.clone(),
            status,
            duration_minutes: m.duration_minutes,
        },
    )
    .await?;

    existing_usab_match_states.insert(fp.clone(), (winner_side, raw_score_opt, status));
    Ok(Some((fp, changed)))
}

/// The first 64 bits of a match fingerprint: enough to tell matches apart in a compact set.
fn fingerprint_prefix(fp: &str) -> u64 {
    fp.get(..16)
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .unwrap_or_default()
}

fn parse_opt_date(s: Option<&str>) -> Option<NaiveDate> {
    let raw = s?.trim();
    if raw.is_empty() {
        return None;
    }
    NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()
}
