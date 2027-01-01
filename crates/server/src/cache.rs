use chrono::{DateTime, Datelike, NaiveDate, Utc};
use db::DatabaseSnapshot;
use domain::{
    Discipline, JuniorEntry, MatchRecord, MatchSource, MatchStatus, OpenSkillConfig, Player,
    PlayerRating, RatingHistoryPoint, RatingSet, SyncState, Tournament, may_still_be_u11,
    us_central_today,
};
use ratings::{
    Rating, apply_inactivity_sigma_growth, apply_overrides_in_place, live_as_of_date, ordinal,
};
use std::collections::{BTreeSet, HashMap, HashSet};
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
    /// Live ratings: `sigma`, `ordinal` and `rank_overall` include inactivity growth up to
    /// [`Self::as_of_date`]. The values right after a player's last match are in `player_history`.
    pub player_ratings: HashMap<(i64, RatingSet, Discipline), PlayerRating>,
    pub player_history: HashMap<(i64, RatingSet, Discipline), Vec<RatingHistoryPoint>>,
    pub facet_clubs: Vec<String>,
    pub facet_states: Vec<String>,
    pub sync_state: SyncState,
    pub openskill_config: OpenSkillConfig,
    pub loaded_at: DateTime<Utc>,
    usab_as_of_date: NaiveDate,
    club_as_of_date: NaiveDate,
    /// Players whose listed birth year may be a year too early (see [`may_still_be_u11`]).
    maybe_still_u11: HashSet<i64>,
}

impl RankingsCache {
    pub fn from_snapshot(snap: DatabaseSnapshot, openskill_config: OpenSkillConfig) -> Self {
        Self::from_snapshot_at(snap, openskill_config, us_central_today())
    }

    /// Like [`Self::from_snapshot`] with an explicit current US Central date.
    pub fn from_snapshot_at(
        mut snap: DatabaseSnapshot,
        openskill_config: OpenSkillConfig,
        today: NaiveDate,
    ) -> Self {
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

        let mut maybe_still_u11 = HashSet::new();
        for (pid, match_ids) in &player_matches {
            let Some(birth_year) = players.get(pid).and_then(|p| p.est_birth_year) else {
                continue;
            };
            let entries: Vec<JuniorEntry<'_>> = match_ids
                .iter()
                .map(|id| &matches_by_id[id])
                .filter(|m| m.source == MatchSource::Usab && m.status != MatchStatus::Nullified)
                .filter_map(|m| {
                    Some(JuniorEntry {
                        year: m.played_date.year(),
                        age_group: m.age_group.as_deref()?,
                        tournament_type: m
                            .tournament_id
                            .and_then(|id| tournaments.get(&id))
                            .and_then(|t| t.tournament_type.as_deref()),
                    })
                })
                .collect();
            if may_still_be_u11(birth_year, &entries) {
                maybe_still_u11.insert(*pid);
            }
        }

        let usab_as_of_date = live_as_of_date(&snap.ratings, RatingSet::Usab, today);
        let club_as_of_date = live_as_of_date(&snap.ratings, RatingSet::Club, today);
        let mut by_ladder: HashMap<(RatingSet, Discipline), Vec<PlayerRating>> = HashMap::new();
        let mut player_ratings = HashMap::with_capacity(snap.ratings.len());
        for mut r in snap.ratings {
            let as_of_date = match r.rating_set {
                RatingSet::Usab => usab_as_of_date,
                RatingSet::Club => club_as_of_date,
            };
            let is_intl = players
                .get(&r.player_id)
                .is_some_and(|p: &Player| p.is_international);
            let live = apply_inactivity_sigma_growth(
                Rating::new(r.mu, r.sigma),
                Rating::prior(is_intl, &openskill_config).sigma,
                r.last_match_date,
                as_of_date,
                &openskill_config,
            );
            r.sigma = live.sigma;
            r.ordinal = ordinal(live, &openskill_config);
            by_ladder
                .entry((r.rating_set, r.discipline))
                .or_default()
                .push(r);
        }

        // Re-rank by live ordinal with the same ordering as replay:
        // ordinal DESC, mu DESC, stable_key ASC.
        let stable_key = |pid: i64| players.get(&pid).map(Player::stable_key);
        let mut ladders = HashMap::with_capacity(by_ladder.len());
        for ((set, discipline), mut list) in by_ladder {
            list.sort_unstable_by(|a, b| {
                b.ordinal
                    .total_cmp(&a.ordinal)
                    .then_with(|| b.mu.total_cmp(&a.mu))
                    .then_with(|| stable_key(a.player_id).cmp(&stable_key(b.player_id)))
            });
            let ids: Vec<i64> = list.iter().map(|r| r.player_id).collect();
            ladders.insert((set, discipline), ids);
            for (idx, mut r) in list.into_iter().enumerate() {
                r.rank_overall = (idx + 1) as i32;
                player_ratings.insert((r.player_id, set, discipline), r);
            }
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
            usab_as_of_date,
            club_as_of_date,
            maybe_still_u11,
        }
    }

    /// The date live ratings on `set` are projected to: its latest rated match.
    pub fn as_of_date(&self, set: RatingSet) -> NaiveDate {
        match set {
            RatingSet::Usab => self.usab_as_of_date,
            RatingSet::Club => self.club_as_of_date,
        }
    }

    /// A player's age group in `reference_year`. Like [`Player::derived_age_group`], but players
    /// who would turn 11 stay in U11 unless their tournament history shows they have aged out.
    pub fn age_group(&self, player: &Player, reference_year: i32) -> &'static str {
        let turns_11 = player.est_birth_year == Some(reference_year - 11);
        if turns_11 && self.maybe_still_u11.contains(&player.player_id) {
            return "U11";
        }
        player.derived_age_group(reference_year)
    }

    /// Compute canonical age-group facets present in the cache for `reference_year`,
    /// evaluated dynamically so age-group brackets roll over automatically on Jan 1.
    pub fn facet_age_groups(&self, reference_year: i32) -> Vec<String> {
        let mut present = [false; 6];
        for p in self.players.values() {
            match self.age_group(p, reference_year) {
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
