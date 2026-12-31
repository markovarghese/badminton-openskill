use chrono::{DateTime, Utc};
use db::DatabaseSnapshot;
use domain::{
    Discipline, MatchRecord, MatchSource, MatchStatus, OpenSkillConfig, Player, PlayerRating,
    RatingHistoryPoint, RatingSet, SyncState, Tournament,
};
use ratings::apply_overrides_in_place;
use std::collections::{BTreeSet, HashMap};
use tracing::warn;

#[derive(Debug)]
pub struct RankingsCache {
    pub players: HashMap<i64, Player>,
    pub player_names_lower: HashMap<i64, String>,
    pub key_to_player_id: HashMap<String, i64>,
    pub tournaments: HashMap<i64, Tournament>,
    pub matches_by_id: HashMap<i64, MatchRecord>,
    /// Number of active (non-nullified) club matches in `matches_by_id`.
    pub club_matches_count: usize,
    pub player_matches: HashMap<i64, Vec<i64>>,
    /// Sorted `player_id`s per `(RatingSet, Discipline)` (avoids duplicating `PlayerRating` structs).
    pub ladders: HashMap<(RatingSet, Discipline), Vec<i64>>,
    pub player_ratings: HashMap<(i64, RatingSet, Discipline), PlayerRating>,
    pub player_history: HashMap<(i64, RatingSet, Discipline), Vec<RatingHistoryPoint>>,
    pub facet_clubs: Vec<String>,
    pub facet_states: Vec<String>,
    pub sync_state: SyncState,
    pub openskill_config: OpenSkillConfig,
    pub loaded_at: DateTime<Utc>,
}

impl RankingsCache {
    pub fn from_snapshot(mut snap: DatabaseSnapshot, openskill_config: OpenSkillConfig) -> Self {
        let now = Utc::now();

        // Apply overrides in place to avoid cloning ~77k MatchRecord structs during hydration
        if !snap.overrides.is_empty() {
            apply_overrides_in_place(&mut snap.matches, &snap.overrides);
        }

        let mut players = HashMap::with_capacity(snap.players.len());
        let mut player_names_lower = HashMap::with_capacity(snap.players.len());
        let mut key_to_player_id = HashMap::with_capacity(snap.players.len() * 2);
        let mut clubs_set = BTreeSet::new();
        let mut states_set = BTreeSet::new();

        for p in snap.players {
            for c in &p.clubs {
                if !c.trim().is_empty() {
                    clubs_set.insert(c.trim().to_string());
                }
            }
            for s in &p.states {
                if !s.trim().is_empty() {
                    states_set.insert(s.trim().to_string());
                }
            }

            let register_key = |map: &mut HashMap<String, i64>, k: String, pid: i64| {
                if let Some(prev) = map.insert(k.clone(), pid)
                    && prev != pid
                {
                    warn!(
                        key = %k,
                        prev_player_id = prev,
                        new_player_id = pid,
                        "duplicate player natural key collision in RankingsCache"
                    );
                }
            };

            // Register all stable natural keys (including both usab:<id> and club:<key> when merged)
            register_key(
                &mut key_to_player_id,
                p.stable_key().to_ascii_lowercase(),
                p.player_id,
            );
            if let Some(ref uid) = p.usab_id {
                let u = uid.trim();
                if !u.is_empty() {
                    register_key(
                        &mut key_to_player_id,
                        format!("usab:{u}").to_ascii_lowercase(),
                        p.player_id,
                    );
                }
            }
            if let Some(ref ckey) = p.club_player_key {
                let ck = ckey.trim();
                if !ck.is_empty() {
                    register_key(
                        &mut key_to_player_id,
                        format!("club:{ck}").to_ascii_lowercase(),
                        p.player_id,
                    );
                }
            }

            player_names_lower.insert(p.player_id, p.name.to_ascii_lowercase());
            players.insert(p.player_id, p);
        }

        let tournaments: HashMap<i64, Tournament> = snap
            .tournaments
            .into_iter()
            .map(|t| (t.tournament_id, t))
            .collect();

        let mut matches_by_id = HashMap::with_capacity(snap.matches.len());
        let mut club_matches_count = 0usize;
        let mut player_matches: HashMap<i64, Vec<i64>> = HashMap::with_capacity(players.len());
        for m in snap.matches {
            if m.source == MatchSource::Club && m.status != MatchStatus::Nullified {
                club_matches_count += 1;
            }
            let mut seen_pids = [0i64; 4];
            let mut seen_len = 0usize;
            for pid in m.all_player_ids() {
                if !seen_pids[..seen_len].contains(&pid) {
                    seen_pids[seen_len] = pid;
                    seen_len += 1;
                    player_matches.entry(pid).or_default().push(m.match_id);
                }
            }
            matches_by_id.insert(m.match_id, m);
        }

        // Sort each player's match history newest-first (exact reverse of deterministic replay order)
        for list in player_matches.values_mut() {
            list.sort_by(|a, b| {
                Self::replay_order_key(&matches_by_id[b])
                    .cmp(&Self::replay_order_key(&matches_by_id[a]))
            });
            list.shrink_to_fit();
        }

        let mut ladders_with_rank: HashMap<(RatingSet, Discipline), Vec<(i32, i64)>> =
            HashMap::new();
        let mut player_ratings: HashMap<(i64, RatingSet, Discipline), PlayerRating> =
            HashMap::with_capacity(snap.ratings.len());
        for r in snap.ratings {
            ladders_with_rank
                .entry((r.rating_set, r.discipline))
                .or_default()
                .push((r.rank_overall, r.player_id));
            player_ratings.insert((r.player_id, r.rating_set, r.discipline), r);
        }
        let mut ladders: HashMap<(RatingSet, Discipline), Vec<i64>> = HashMap::new();
        for (k, mut entries) in ladders_with_rank {
            entries.sort_by_key(|&(rank, pid)| (rank, pid));
            let mut ids: Vec<i64> = entries.into_iter().map(|(_, pid)| pid).collect();
            ids.shrink_to_fit();
            ladders.insert(k, ids);
        }

        let mut player_history: HashMap<(i64, RatingSet, Discipline), Vec<RatingHistoryPoint>> =
            HashMap::new();
        for h in snap.history {
            player_history
                .entry((h.player_id, h.rating_set, h.discipline))
                .or_default()
                .push(h);
        }
        // Sort each player's rating history in exact deterministic replay order
        for list in player_history.values_mut() {
            list.sort_by(|a, b| {
                match (
                    matches_by_id.get(&a.match_id),
                    matches_by_id.get(&b.match_id),
                ) {
                    (Some(ma), Some(mb)) => {
                        Self::replay_order_key(ma).cmp(&Self::replay_order_key(mb))
                    }
                    _ => a
                        .played_date
                        .cmp(&b.played_date)
                        .then_with(|| a.match_id.cmp(&b.match_id)),
                }
            });
            list.shrink_to_fit();
        }

        Self {
            players,
            player_names_lower,
            key_to_player_id,
            tournaments,
            matches_by_id,
            club_matches_count,
            player_matches,
            ladders,
            player_ratings,
            player_history,
            facet_clubs: clubs_set.into_iter().collect(),
            facet_states: states_set.into_iter().collect(),
            sync_state: snap.sync_state,
            openskill_config,
            loaded_at: now,
        }
    }

    /// Compute canonical age-group facets present in the cache for `reference_year`,
    /// evaluated dynamically so age-group brackets roll over automatically on Jan 1.
    pub fn facet_age_groups(&self, reference_year: i32) -> Vec<String> {
        let mut present = [false; 6];
        for p in self.players.values() {
            match p.derived_age_group(reference_year) {
                "U11" => present[0] = true,
                "U13" => present[1] = true,
                "U15" => present[2] = true,
                "U17" => present[3] = true,
                "U19" => present[4] = true,
                _ => present[5] = true,
            }
        }
        const CANONICAL: [&str; 6] = ["U11", "U13", "U15", "U17", "U19", "open"];
        CANONICAL
            .iter()
            .zip(present)
            .filter(|&(_, ok)| ok)
            .map(|(ag, _)| (*ag).to_string())
            .collect()
    }

    /// Look up a single player's rating delta for a specific match directly from `player_history`
    /// without storing a duplicate 427k-entry `match_deltas` HashMap in RAM.
    pub fn match_delta(
        &self,
        set: RatingSet,
        discipline: Discipline,
        player_id: i64,
        match_id: i64,
    ) -> Option<f64> {
        self.player_history
            .get(&(player_id, set, discipline))?
            .iter()
            .find(|h| h.match_id == match_id)
            .map(|h| h.delta_ordinal)
    }

    pub fn replay_order_key(
        m: &MatchRecord,
    ) -> (chrono::NaiveDate, u8, i64, i32, &str, &str, &str) {
        (
            m.played_date,
            m.source.source_rank(),
            m.tournament_id.unwrap_or(0),
            m.round_order,
            m.category.as_deref().unwrap_or(""),
            m.age_group.as_deref().unwrap_or(""),
            m.match_fingerprint.as_str(),
        )
    }

    pub fn resolve_player_id(&self, key_or_id: &str) -> Option<i64> {
        let trimmed = key_or_id.trim();
        if let Some(&pid) = self.key_to_player_id.get(&trimmed.to_ascii_lowercase()) {
            return Some(pid);
        }
        if let Ok(num) = trimmed.parse::<i64>()
            && self.players.contains_key(&num)
        {
            return Some(num);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facet_age_groups_updates_across_calendar_years_without_rehydrating() {
        let snap = DatabaseSnapshot {
            players: vec![
                Player {
                    player_id: 1,
                    usab_id: Some("100001".into()),
                    club_player_key: None,
                    international_key: None,
                    name: "Junior Player".into(),
                    gender: Some("F".into()),
                    clubs: vec![],
                    states: vec![],
                    est_birth_year: Some(2016),
                    country: Some("USA".into()),
                    is_international: false,
                    is_inactive: false,
                    is_alumni: false,
                    last_synced_at: None,
                },
                Player {
                    player_id: 2,
                    usab_id: None,
                    club_player_key: Some("adult".into()),
                    international_key: None,
                    name: "Adult Player".into(),
                    gender: Some("M".into()),
                    clubs: vec![],
                    states: vec![],
                    est_birth_year: None,
                    country: Some("USA".into()),
                    is_international: false,
                    is_inactive: false,
                    is_alumni: false,
                    last_synced_at: None,
                },
            ],
            tournaments: vec![],
            matches: vec![],
            overrides: vec![],
            ratings: vec![],
            history: vec![],
            sync_state: SyncState::default(),
        };

        let cache = RankingsCache::from_snapshot(snap, OpenSkillConfig::default());
        assert_eq!(cache.facet_age_groups(2026), vec!["U11", "open"]);
        assert_eq!(cache.facet_age_groups(2027), vec!["U13", "open"]);
    }
}
