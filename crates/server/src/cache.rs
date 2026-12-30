use chrono::{DateTime, Datelike, Utc};
use db::DatabaseSnapshot;
use domain::{
    Discipline, MatchRecord, OpenSkillConfig, Player, PlayerRating, RatingHistoryPoint, RatingSet,
    SyncState, Tournament,
};
use ratings::apply_overrides;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug)]
pub struct RankingsCache {
    pub players: HashMap<i64, Player>,
    pub key_to_player_id: HashMap<String, i64>,
    pub tournaments: HashMap<i64, Tournament>,
    pub matches_by_id: HashMap<i64, MatchRecord>,
    pub player_matches: HashMap<i64, Vec<i64>>,
    pub ladders: HashMap<(RatingSet, Discipline), Vec<PlayerRating>>,
    pub player_ratings: HashMap<(i64, RatingSet, Discipline), PlayerRating>,
    pub player_history: HashMap<(i64, RatingSet, Discipline), Vec<RatingHistoryPoint>>,
    pub match_deltas: HashMap<(RatingSet, Discipline, i64, i64), f64>,
    pub facet_clubs: Vec<String>,
    pub facet_states: Vec<String>,
    pub facet_age_groups: Vec<String>,
    pub sync_state: SyncState,
    pub openskill_config: OpenSkillConfig,
    pub loaded_at: DateTime<Utc>,
    pub reference_year: i32,
}

impl RankingsCache {
    pub fn from_snapshot(snap: DatabaseSnapshot, openskill_config: OpenSkillConfig) -> Self {
        let now = Utc::now();
        let reference_year = now.year();

        let effective_matches = if snap.overrides.is_empty() {
            snap.matches
        } else {
            apply_overrides(&snap.matches, &snap.overrides)
        };

        let mut players = HashMap::with_capacity(snap.players.len());
        let mut key_to_player_id = HashMap::with_capacity(snap.players.len() * 2);
        let mut clubs_set = BTreeSet::new();
        let mut states_set = BTreeSet::new();
        let mut age_groups_set = BTreeSet::new();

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
            age_groups_set.insert(p.derived_age_group(reference_year).to_string());

            // Register all stable natural keys (including both usab:<id> and club:<key> when merged)
            key_to_player_id.insert(p.stable_key().to_ascii_lowercase(), p.player_id);
            if let Some(ref uid) = p.usab_id {
                let u = uid.trim();
                if !u.is_empty() {
                    key_to_player_id.insert(format!("usab:{u}").to_ascii_lowercase(), p.player_id);
                }
            }
            if let Some(ref ckey) = p.club_player_key {
                let ck = ckey.trim();
                if !ck.is_empty() {
                    key_to_player_id.insert(format!("club:{ck}").to_ascii_lowercase(), p.player_id);
                }
            }

            players.insert(p.player_id, p);
        }

        let tournaments: HashMap<i64, Tournament> = snap
            .tournaments
            .into_iter()
            .map(|t| (t.tournament_id, t))
            .collect();

        let mut matches_by_id = HashMap::with_capacity(effective_matches.len());
        let mut player_matches: HashMap<i64, Vec<i64>> = HashMap::new();
        for m in effective_matches {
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
        }

        let mut ladders: HashMap<(RatingSet, Discipline), Vec<PlayerRating>> = HashMap::new();
        let mut player_ratings: HashMap<(i64, RatingSet, Discipline), PlayerRating> =
            HashMap::new();
        for r in snap.ratings {
            player_ratings.insert((r.player_id, r.rating_set, r.discipline), r.clone());
            ladders
                .entry((r.rating_set, r.discipline))
                .or_default()
                .push(r);
        }
        for list in ladders.values_mut() {
            list.sort_by_key(|r| r.rank_overall);
        }

        let mut player_history: HashMap<(i64, RatingSet, Discipline), Vec<RatingHistoryPoint>> =
            HashMap::new();
        let mut match_deltas: HashMap<(RatingSet, Discipline, i64, i64), f64> = HashMap::new();
        for h in snap.history {
            match_deltas.insert(
                (h.rating_set, h.discipline, h.player_id, h.match_id),
                h.delta_ordinal,
            );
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
        }

        let canonical_ages = ["U11", "U13", "U15", "U17", "U19", "open"];
        let facet_age_groups: Vec<String> = canonical_ages
            .iter()
            .filter(|ag| age_groups_set.contains(**ag))
            .map(|s| s.to_string())
            .collect();

        Self {
            players,
            key_to_player_id,
            tournaments,
            matches_by_id,
            player_matches,
            ladders,
            player_ratings,
            player_history,
            match_deltas,
            facet_clubs: clubs_set.into_iter().collect(),
            facet_states: states_set.into_iter().collect(),
            facet_age_groups,
            sync_state: snap.sync_state,
            openskill_config,
            loaded_at: now,
            reference_year,
        }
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
        if let Ok(num) = trimmed.parse::<i64>() {
            if self.players.contains_key(&num) {
                return Some(num);
            }
        }
        None
    }
}
