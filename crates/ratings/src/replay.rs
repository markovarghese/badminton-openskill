use crate::openskill::{Rating, apply_inactivity_sigma_growth, ordinal, rate_plackett_luce};
use chrono::NaiveDate;
use domain::{
    Discipline, MatchOverride, MatchRecord, MatchSource, MatchStatus, OpenSkillConfig,
    OverrideAction, Player, PlayerRating, RatingHistoryPoint, RatingSet, WinnerSide,
    compute_avg_margin, normalize_club_score_for_winner, parse_score,
};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct ReplayOutput {
    pub ratings: Vec<PlayerRating>,
    pub history: Vec<RatingHistoryPoint>,
    pub effective_matches: Vec<MatchRecord>,
}

#[derive(Debug, Clone)]
struct PlayerLadderState {
    rating: Rating,
    matches_played: i32,
    wins: i32,
    losses: i32,
    last_match_date: Option<NaiveDate>,
    last_delta_ordinal: f64,
}

/// Apply `match_overrides` onto a mutable slice of matches in place (zero extra match-vec clone).
pub fn apply_overrides_in_place(matches: &mut [MatchRecord], overrides: &[MatchOverride]) {
    if overrides.is_empty() {
        return;
    }
    let mut by_key: HashMap<(MatchSource, &str), &MatchOverride> = HashMap::new();
    for ov in overrides {
        by_key.insert((ov.target_source, ov.target_key.as_str()), ov);
    }

    for m in matches.iter_mut() {
        let ov = by_key
            .get(&(m.source, m.match_fingerprint.as_str()))
            .copied()
            .or_else(|| {
                m.external_key
                    .as_deref()
                    .and_then(|k| by_key.get(&(m.source, k)).copied())
            });

        if let Some(ov) = ov {
            match ov.action {
                OverrideAction::Nullify => {
                    m.status = MatchStatus::Nullified;
                }
                OverrideAction::Restore => {
                    if m.status == MatchStatus::Nullified {
                        m.status = m
                            .raw_score
                            .as_deref()
                            .and_then(|s| parse_score(s).ok())
                            .map(|p| p.inferred_status())
                            .unwrap_or(MatchStatus::Completed);
                    }
                }
                OverrideAction::OverrideScore => {
                    if let Some(w) = ov.new_winner {
                        m.winner_side = w;
                    }
                    if let Some(ref sc) = ov.new_scores {
                        let normalized =
                            normalize_club_score_for_winner(sc, m.winner_side == WinnerSide::B);
                        m.raw_score = Some(normalized.clone());
                        if m.status != MatchStatus::Nullified
                            && let Ok(parsed) = parse_score(&normalized)
                        {
                            m.status = parsed.inferred_status();
                        }
                    }
                }
            }
        }
    }
}

/// Apply `match_overrides` onto a slice of matches in memory without mutating the source slice.
pub fn apply_overrides(matches: &[MatchRecord], overrides: &[MatchOverride]) -> Vec<MatchRecord> {
    let mut cloned = matches.to_vec();
    apply_overrides_in_place(&mut cloned, overrides);
    cloned
}

/// Sort matches in the exact DB-independent deterministic chronological replay order:
/// `(played_date ASC, source_rank ASC, tournament_id ASC, round_order ASC, category ASC, age_group ASC, match_fingerprint ASC)`.
pub fn sort_matches_deterministically(matches: &mut [MatchRecord]) {
    matches.sort_by(|a, b| {
        a.played_date
            .cmp(&b.played_date)
            .then_with(|| a.source.source_rank().cmp(&b.source.source_rank()))
            .then_with(|| {
                a.tournament_id
                    .unwrap_or(0)
                    .cmp(&b.tournament_id.unwrap_or(0))
            })
            .then_with(|| a.round_order.cmp(&b.round_order))
            .then_with(|| {
                a.category
                    .as_deref()
                    .unwrap_or("")
                    .cmp(b.category.as_deref().unwrap_or(""))
            })
            .then_with(|| {
                a.age_group
                    .as_deref()
                    .unwrap_or("")
                    .cmp(b.age_group.as_deref().unwrap_or(""))
            })
            .then_with(|| a.match_fingerprint.cmp(&b.match_fingerprint))
    });
}

/// Compute OpenSkill `score` parameter for a match when applicable.
/// Returns `Some([score_a, score_b])` for `Completed` matches with valid parsed game scores,
/// or `None` for `Retired` or scoreless completed matches (pure Win/Loss).
pub fn match_openskill_scores(m: &MatchRecord) -> Option<[f64; 2]> {
    if m.status != MatchStatus::Completed {
        return None;
    }
    let raw = m.raw_score.as_deref()?;
    let parsed = parse_score(raw).ok()?;
    let games = parsed.completed_games()?;
    let avg_margin = compute_avg_margin(games);
    let winner_score = 10.0;
    let loser_score = 10.0 - 10.0 * avg_margin;
    match m.winner_side {
        WinnerSide::A => Some([winner_score, loser_score]),
        WinnerSide::B => Some([loser_score, winner_score]),
    }
}

/// Low-memory replay that mutates `matches` in place (avoiding cloning ~77k `MatchRecord`s)
/// and returns only `(ratings, history)` for persistence/hydration.
pub fn replay_ratings_in_place(
    players: &[Player],
    matches: &mut [MatchRecord],
    overrides: &[MatchOverride],
    config: &OpenSkillConfig,
) -> (Vec<PlayerRating>, Vec<RatingHistoryPoint>) {
    let intl_map: HashMap<i64, bool> = players
        .iter()
        .map(|p| (p.player_id, p.is_international))
        .collect();
    let stable_key_map: HashMap<i64, String> = players
        .iter()
        .map(|p| (p.player_id, p.stable_key()))
        .collect();

    apply_overrides_in_place(matches, overrides);
    sort_matches_deterministically(matches);

    let mut ratings = Vec::new();
    let mut history = Vec::with_capacity(matches.len().saturating_mul(6));

    for rating_set in [RatingSet::Usab, RatingSet::Club] {
        for discipline in [Discipline::Singles, Discipline::Doubles] {
            let (mut ladder_ratings, mut ladder_history) = replay_ladder(
                rating_set,
                discipline,
                &intl_map,
                &stable_key_map,
                matches,
                config,
            );
            ratings.append(&mut ladder_ratings);
            history.append(&mut ladder_history);
        }
    }

    (ratings, history)
}

/// Run a deterministic full chronological replay across all 4 ladders:
/// `(usab, singles)`, `(usab, doubles)`, `(club, singles)`, `(club, doubles)`.
pub fn replay_all(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    config: &OpenSkillConfig,
) -> ReplayOutput {
    let mut effective_matches = matches.to_vec();
    let (ratings, history) =
        replay_ratings_in_place(players, &mut effective_matches, overrides, config);

    ReplayOutput {
        ratings,
        history,
        effective_matches,
    }
}

/// Returns `true` if a match lists the same `player_id` more than once (e.g. an upstream
/// TournamentSoftware data-entry anomaly where a player appears on both teams or twice on one team).
pub fn has_duplicate_participants(m: &MatchRecord) -> bool {
    let ids = m.all_player_ids();
    for i in 0..ids.len() {
        for j in (i + 1)..ids.len() {
            if ids[i] == ids[j] {
                return true;
            }
        }
    }
    false
}

fn replay_ladder(
    rating_set: RatingSet,
    discipline: Discipline,
    intl_map: &HashMap<i64, bool>,
    stable_key_map: &HashMap<i64, String>,
    sorted_matches: &[MatchRecord],
    config: &OpenSkillConfig,
) -> (Vec<PlayerRating>, Vec<RatingHistoryPoint>) {
    let mut states: HashMap<i64, PlayerLadderState> = HashMap::new();
    let mut history = Vec::new();

    for m in sorted_matches {
        if m.discipline != discipline {
            continue;
        }
        if rating_set == RatingSet::Usab && m.source != MatchSource::Usab {
            continue;
        }
        if !m.status.is_rated() {
            // Walkover and Nullified matches are persisted for audit/UI but skipped in rating updates.
            continue;
        }

        // Guard against malformed team arity or upstream self-matches with duplicate player_id
        if discipline == Discipline::Doubles && (m.team_a_p2.is_none() || m.team_b_p2.is_none()) {
            continue;
        }
        if discipline == Discipline::Singles && (m.team_a_p2.is_some() || m.team_b_p2.is_some()) {
            continue;
        }
        if has_duplicate_participants(m) {
            continue;
        }

        let team_a_ids = m.team_a_ids();
        let team_b_ids = m.team_b_ids();

        // Pre-match ratings include uncertainty growth since each player's previous match.
        let mut ratings_before = |ids: &[i64]| -> Vec<Rating> {
            ids.iter()
                .map(|&pid| {
                    let is_intl = intl_map.get(&pid).copied().unwrap_or(false);
                    let prior = Rating::prior(is_intl, config);
                    let st = states.entry(pid).or_insert_with(|| PlayerLadderState {
                        rating: prior,
                        matches_played: 0,
                        wins: 0,
                        losses: 0,
                        last_match_date: None,
                        last_delta_ordinal: 0.0,
                    });
                    apply_inactivity_sigma_growth(
                        st.rating,
                        prior.sigma,
                        st.last_match_date,
                        m.played_date,
                        config,
                    )
                })
                .collect()
        };
        let team_a_before = ratings_before(&team_a_ids);
        let team_b_before = ratings_before(&team_b_ids);

        let ranks = match m.winner_side {
            WinnerSide::A => [1usize, 2usize],
            WinnerSide::B => [2usize, 1usize],
        };
        let scores = match_openskill_scores(m);

        let updated = rate_plackett_luce(
            &[team_a_before.clone(), team_b_before.clone()],
            &ranks,
            scores.as_ref().map(|s| s.as_slice()),
            config,
        );

        let a_won = m.winner_side == WinnerSide::A;

        for (idx, &pid) in team_a_ids.iter().enumerate() {
            let old_ord = ordinal(team_a_before[idx], config);
            let new_r = updated[0][idx];
            let new_ord = ordinal(new_r, config);
            let delta = new_ord - old_ord;
            let st = states.get_mut(&pid).unwrap();
            st.rating = new_r;
            st.matches_played += 1;
            if a_won {
                st.wins += 1;
            } else {
                st.losses += 1;
            }
            st.last_match_date = Some(m.played_date);
            st.last_delta_ordinal = delta;
            history.push(RatingHistoryPoint {
                rating_set,
                discipline,
                player_id: pid,
                match_id: m.match_id,
                played_date: m.played_date,
                mu_after: new_r.mu,
                sigma_after: new_r.sigma,
                ordinal_after: new_ord,
                delta_ordinal: delta,
            });
        }

        for (idx, &pid) in team_b_ids.iter().enumerate() {
            let old_ord = ordinal(team_b_before[idx], config);
            let new_r = updated[1][idx];
            let new_ord = ordinal(new_r, config);
            let delta = new_ord - old_ord;
            let st = states.get_mut(&pid).unwrap();
            st.rating = new_r;
            st.matches_played += 1;
            if !a_won {
                st.wins += 1;
            } else {
                st.losses += 1;
            }
            st.last_match_date = Some(m.played_date);
            st.last_delta_ordinal = delta;
            history.push(RatingHistoryPoint {
                rating_set,
                discipline,
                player_id: pid,
                match_id: m.match_id,
                played_date: m.played_date,
                mu_after: new_r.mu,
                sigma_after: new_r.sigma,
                ordinal_after: new_ord,
                delta_ordinal: delta,
            });
        }
    }

    let mut ladder_ratings: Vec<PlayerRating> = states
        .into_iter()
        .map(|(player_id, st)| {
            let ord = ordinal(st.rating, config);
            PlayerRating {
                rating_set,
                discipline,
                player_id,
                mu: st.rating.mu,
                sigma: st.rating.sigma,
                ordinal: ord,
                matches_played: st.matches_played,
                wins: st.wins,
                losses: st.losses,
                last_match_date: st.last_match_date,
                last_delta_ordinal: st.last_delta_ordinal,
                is_provisional: st.matches_played < config.provisional_min_matches,
                rank_overall: 0,
            }
        })
        .collect();

    ladder_ratings.sort_by(|a, b| {
        b.ordinal
            .total_cmp(&a.ordinal)
            .then_with(|| b.mu.total_cmp(&a.mu))
            .then_with(|| {
                let ka = stable_key_map
                    .get(&a.player_id)
                    .map(String::as_str)
                    .unwrap_or("");
                let kb = stable_key_map
                    .get(&b.player_id)
                    .map(String::as_str)
                    .unwrap_or("");
                ka.cmp(kb)
            })
    });

    for (idx, r) in ladder_ratings.iter_mut().enumerate() {
        r.rank_overall = (idx + 1) as i32;
    }

    (ladder_ratings, history)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::time::Instant;

    fn make_player(id: i64, is_intl: bool) -> Player {
        Player {
            player_id: id,
            usab_id: if is_intl {
                None
            } else {
                Some(format!("{}", 100000 + id))
            },
            club_player_key: None,
            international_key: if is_intl {
                Some(format!("intl:CAN:p{id}"))
            } else {
                None
            },
            name: format!("Player {id}"),
            gender: Some("M".into()),
            clubs: vec!["Test Club".into()],
            states: vec!["TX".into()],
            est_birth_year: Some(2012),
            country: if is_intl {
                Some("CAN".into())
            } else {
                Some("USA".into())
            },
            is_international: is_intl,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_match(
        match_id: i64,
        source: MatchSource,
        day: u32,
        discipline: Discipline,
        a1: i64,
        a2: Option<i64>,
        b1: i64,
        b2: Option<i64>,
        winner: WinnerSide,
        raw_score: Option<&str>,
        status: MatchStatus,
    ) -> MatchRecord {
        MatchRecord {
            match_id,
            source,
            match_fingerprint: format!("fp_{match_id}"),
            external_key: Some(format!("ext_{match_id}")),
            tournament_id: Some(1),
            club_event: None,
            played_date: NaiveDate::from_ymd_opt(2026, 1, day).unwrap(),
            discipline,
            category: Some(
                if discipline == Discipline::Singles {
                    "BS"
                } else {
                    "BD"
                }
                .into(),
            ),
            age_group: Some("U15".into()),
            round_name: Some("Round of 16".into()),
            round_order: 50,
            team_a_p1: a1,
            team_a_p2: a2,
            team_b_p1: b1,
            team_b_p2: b2,
            winner_side: winner,
            raw_score: raw_score.map(|s| s.to_string()),
            status,
            duration_minutes: Some(25),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn skips_walkover_and_nullified_and_rates_retirement_as_pure_wl() {
        let cfg = OpenSkillConfig::default();
        let players = vec![
            make_player(1, false),
            make_player(2, false),
            make_player(3, true),
        ];
        let matches = vec![
            make_match(
                1,
                MatchSource::Usab,
                1,
                Discipline::Singles,
                1,
                None,
                2,
                None,
                WinnerSide::A,
                Some("Walkover"),
                MatchStatus::Walkover,
            ),
            make_match(
                2,
                MatchSource::Usab,
                2,
                Discipline::Singles,
                1,
                None,
                2,
                None,
                WinnerSide::A,
                Some("21-5, 21-5"),
                MatchStatus::Nullified,
            ),
            make_match(
                3,
                MatchSource::Usab,
                3,
                Discipline::Singles,
                1,
                None,
                2,
                None,
                WinnerSide::A,
                Some("21-10, 5-1 Ret."),
                MatchStatus::Retired,
            ),
        ];

        let out = replay_all(&players, &matches, &[], &cfg);
        let usab_s: Vec<&PlayerRating> = out
            .ratings
            .iter()
            .filter(|r| r.rating_set == RatingSet::Usab && r.discipline == Discipline::Singles)
            .collect();

        // Only match 3 was rated, and retirement must match pure W/L (no margin amp)
        assert_eq!(usab_s.len(), 2);
        let p1 = usab_s.iter().find(|r| r.player_id == 1).unwrap();
        assert_eq!(p1.matches_played, 1);
        assert_eq!(p1.wins, 1);
        assert!(p1.is_provisional);

        let pure_wl = rate_plackett_luce(
            &[
                vec![Rating::default_newcomer(&cfg)],
                vec![Rating::default_newcomer(&cfg)],
            ],
            &[1, 2],
            None,
            &cfg,
        );
        assert!((p1.mu - pure_wl[0][0].mu).abs() < 1e-12);
    }

    #[test]
    fn retired_score_text_never_changes_ratings() {
        let cfg = OpenSkillConfig::default();
        let players = vec![make_player(1, false), make_player(2, false)];
        let ratings_with = |raw_score: Option<&str>| {
            let m = make_match(
                1,
                MatchSource::Usab,
                1,
                Discipline::Singles,
                1,
                None,
                2,
                None,
                WinnerSide::A,
                raw_score,
                MatchStatus::Retired,
            );
            assert!(match_openskill_scores(&m).is_none());
            replay_all(&players, &[m], &[], &cfg)
                .ratings
                .iter()
                .map(|r| (r.player_id, r.mu.to_bits(), r.sigma.to_bits()))
                .collect::<Vec<_>>()
        };

        let without_score = ratings_with(None);
        for text in [
            "Retired(21-5, 6-11)",
            "Retired(5-21, 11-6)",
            "21-5, 6-11 Ret.",
        ] {
            assert_eq!(ratings_with(Some(text)), without_score, "{text}");
        }
    }

    #[test]
    fn international_prior_and_club_to_usab_separate_ladders_work() {
        // Explicitly test the configurable international prior mechanism
        let cfg = OpenSkillConfig {
            international_mu: 32.0,
            international_sigma: 6.0,
            ..OpenSkillConfig::stock_v5_2_0()
        };
        let players = vec![
            make_player(1, false),
            make_player(2, false),
            make_player(3, true),
        ];
        let matches = vec![
            // USAB match against international opponent -> bigger credit than against newcomer
            make_match(
                1,
                MatchSource::Usab,
                1,
                Discipline::Singles,
                1,
                None,
                3,
                None,
                WinnerSide::A,
                Some("21-15, 21-15"),
                MatchStatus::Completed,
            ),
            // Club match only included in Club rating set, not USAB
            make_match(
                2,
                MatchSource::Club,
                2,
                Discipline::Singles,
                1,
                None,
                2,
                None,
                WinnerSide::B,
                Some("21-10, 21-10"),
                MatchStatus::Completed,
            ),
        ];

        let out = replay_all(&players, &matches, &[], &cfg);
        let p1_usab = out
            .ratings
            .iter()
            .find(|r| {
                r.rating_set == RatingSet::Usab
                    && r.discipline == Discipline::Singles
                    && r.player_id == 1
            })
            .unwrap();
        let p1_club = out
            .ratings
            .iter()
            .find(|r| {
                r.rating_set == RatingSet::Club
                    && r.discipline == Discipline::Singles
                    && r.player_id == 1
            })
            .unwrap();

        assert_eq!(p1_usab.matches_played, 1);
        assert_eq!(p1_club.matches_played, 2);
        // Beating international prior (mu=32, sigma=6) yields significantly more mu than beating a domestic newcomer (mu=25, sigma=8.333)
        let domestic_only_matches = vec![make_match(
            1,
            MatchSource::Usab,
            1,
            Discipline::Singles,
            1,
            None,
            2,
            None,
            WinnerSide::A,
            Some("21-15, 21-15"),
            MatchStatus::Completed,
        )];
        let dom_out = replay_all(&players, &domestic_only_matches, &[], &cfg);
        let p1_dom_mu = dom_out
            .ratings
            .iter()
            .find(|r| {
                r.rating_set == RatingSet::Usab
                    && r.discipline == Discipline::Singles
                    && r.player_id == 1
            })
            .unwrap()
            .mu;
        assert!(
            p1_usab.mu > p1_dom_mu + 1.4,
            "intl mu={} vs dom mu={}",
            p1_usab.mu,
            p1_dom_mu
        );
        // Losing club match drops club mu below usab mu
        assert!(p1_club.mu < p1_usab.mu);
    }

    #[test]
    fn retroactive_override_and_nullification_recomputes_downstream_deterministically() {
        let cfg = OpenSkillConfig::default();
        let players = vec![
            make_player(1, false),
            make_player(2, false),
            make_player(3, false),
        ];
        let matches = vec![
            make_match(
                1,
                MatchSource::Usab,
                1,
                Discipline::Singles,
                1,
                None,
                2,
                None,
                WinnerSide::A,
                Some("21-19, 21-19"),
                MatchStatus::Completed,
            ),
            make_match(
                2,
                MatchSource::Usab,
                2,
                Discipline::Singles,
                1,
                None,
                3,
                None,
                WinnerSide::A,
                Some("21-15, 21-15"),
                MatchStatus::Completed,
            ),
        ];

        let base = replay_all(&players, &matches, &[], &cfg);
        let base_p3 = base
            .ratings
            .iter()
            .find(|r| r.rating_set == RatingSet::Usab && r.player_id == 3)
            .unwrap()
            .ordinal;

        // Override match 1 to be a blowout win for B -> p1 enters match 2 weaker -> p3 loses more!
        let ov_blowout = vec![MatchOverride {
            override_id: 1,
            target_source: MatchSource::Usab,
            target_key: "fp_1".into(),
            action: OverrideAction::OverrideScore,
            new_winner: Some(WinnerSide::B),
            new_scores: Some("21-5, 21-5".into()),
            reason: Some("Correction".into()),
        }];
        let edited = replay_all(&players, &matches, &ov_blowout, &cfg);
        let edited_p3 = edited
            .ratings
            .iter()
            .find(|r| r.rating_set == RatingSet::Usab && r.player_id == 3)
            .unwrap()
            .ordinal;
        assert!(edited_p3 < base_p3);

        // Nullify match 1 -> p1 enters match 2 as newcomer; repeating yields identical result (deterministic)
        let ov_null = vec![MatchOverride {
            override_id: 2,
            target_source: MatchSource::Usab,
            target_key: "fp_1".into(),
            action: OverrideAction::Nullify,
            new_winner: None,
            new_scores: None,
            reason: Some("Withdrawn".into()),
        }];
        let n1 = replay_all(&players, &matches, &ov_null, &cfg);
        let n2 = replay_all(&players, &matches, &ov_null, &cfg);
        assert_eq!(n1.ratings.len(), n2.ratings.len());
        for (a, b) in n1.ratings.iter().zip(n2.ratings.iter()) {
            assert_eq!(a.player_id, b.player_id);
            assert_eq!(a.ordinal.to_bits(), b.ordinal.to_bits());
        }
    }

    #[test]
    fn layoff_grows_sigma_before_the_next_match_and_winning_never_lowers_ordinal() {
        let cfg = OpenSkillConfig {
            sigma_decay_annual_tau: 4.0,
            sigma_decay_grace_days: 0,
            ..OpenSkillConfig::production_v1_0_0()
        };
        let players = vec![make_player(1, false), make_player(2, false)];
        let singles = |id: i64| {
            make_match(
                id,
                MatchSource::Usab,
                1,
                Discipline::Singles,
                1,
                None,
                2,
                None,
                WinnerSide::A,
                None,
                MatchStatus::Completed,
            )
        };
        let mut matches: Vec<MatchRecord> = (1..=20).map(singles).collect();
        let mut comeback = singles(21);
        comeback.played_date += chrono::Duration::days(365);
        matches.push(comeback);

        let out = replay_all(&players, &matches, &[], &cfg);
        let hist: Vec<_> = out
            .history
            .iter()
            .filter(|h| h.rating_set == RatingSet::Usab && h.player_id == 1)
            .collect();
        let (before, after) = (hist[19], hist[20]);
        let grown = apply_inactivity_sigma_growth(
            Rating::new(before.mu_after, before.sigma_after),
            cfg.sigma,
            Some(before.played_date),
            after.played_date,
            &cfg,
        );
        assert!(grown.sigma > before.sigma_after + 0.1);

        // The match delta is measured from the grown pre-match rating.
        assert!((after.ordinal_after - after.delta_ordinal - ordinal(grown, &cfg)).abs() < 1e-9);
        assert!(after.sigma_after <= grown.sigma);
        assert!(hist.iter().all(|h| h.delta_ordinal >= 0.0));

        // Same-day matches are unaffected by decay.
        let v1 = replay_all(
            &players,
            &matches[..20],
            &[],
            &OpenSkillConfig::production_v1_0_0(),
        );
        let v1_last = v1
            .history
            .iter()
            .rfind(|h| h.rating_set == RatingSet::Usab && h.player_id == 1)
            .unwrap();
        assert_eq!(
            v1_last.ordinal_after.to_bits(),
            before.ordinal_after.to_bits()
        );
    }

    #[test]
    fn skips_malformed_self_matches_with_duplicate_player_id() {
        let cfg = OpenSkillConfig::default();
        let players = vec![make_player(1, false), make_player(2, false)];
        let matches = vec![
            make_match(
                1,
                MatchSource::Usab,
                1,
                Discipline::Singles,
                1,
                None,
                1,
                None,
                WinnerSide::A,
                Some("21-10, 21-10"),
                MatchStatus::Completed,
            ),
            make_match(
                2,
                MatchSource::Usab,
                2,
                Discipline::Doubles,
                1,
                Some(1),
                2,
                Some(2),
                WinnerSide::A,
                Some("21-10, 21-10"),
                MatchStatus::Completed,
            ),
        ];
        let out = replay_all(&players, &matches, &[], &cfg);
        assert!(out.ratings.is_empty());
        assert!(out.history.is_empty());
    }

    #[test]
    fn replay_is_bit_for_bit_identical_when_sql_identity_ids_are_scrambled() {
        let cfg = OpenSkillConfig::default();
        let players_a = vec![
            make_player(1, false),
            make_player(2, false),
            make_player(3, false),
        ];
        let mut m1_a = make_match(
            10,
            MatchSource::Usab,
            5,
            Discipline::Singles,
            1,
            None,
            2,
            None,
            WinnerSide::A,
            Some("21-15, 21-15"),
            MatchStatus::Completed,
        );
        m1_a.age_group = Some("U11".into());
        m1_a.match_fingerprint = "fp_aaa".into();
        let mut m2_a = make_match(
            20,
            MatchSource::Usab,
            5,
            Discipline::Singles,
            1,
            None,
            3,
            None,
            WinnerSide::B,
            Some("21-12, 21-14"),
            MatchStatus::Completed,
        );
        m2_a.age_group = Some("U13".into());
        m2_a.match_fingerprint = "fp_bbb".into();

        // DB B: reversed match_ids (999 vs 111) and shifted player_ids (+5000) with identical natural keys
        let players_b: Vec<Player> = players_a
            .iter()
            .map(|p| {
                let mut cloned = p.clone();
                cloned.player_id += 5000;
                cloned
            })
            .collect();
        let mut m1_b = m1_a.clone();
        m1_b.match_id = 999;
        m1_b.team_a_p1 += 5000;
        m1_b.team_b_p1 += 5000;
        let mut m2_b = m2_a.clone();
        m2_b.match_id = 111;
        m2_b.team_a_p1 += 5000;
        m2_b.team_b_p1 += 5000;

        let out_a = replay_all(&players_a, &[m1_a, m2_a], &[], &cfg);
        let out_b = replay_all(&players_b, &[m2_b, m1_b], &[], &cfg);

        assert_eq!(out_a.ratings.len(), out_b.ratings.len());
        for (ra, rb) in out_a.ratings.iter().zip(out_b.ratings.iter()) {
            assert_eq!(ra.player_id + 5000, rb.player_id);
            assert_eq!(ra.ordinal.to_bits(), rb.ordinal.to_bits());
            assert_eq!(ra.mu.to_bits(), rb.mu.to_bits());
            assert_eq!(ra.sigma.to_bits(), rb.sigma.to_bits());
            assert_eq!(ra.rank_overall, rb.rank_overall);
        }
    }

    #[test]
    fn replay_80k_synthetic_matches_speed() {
        let cfg = OpenSkillConfig::default();
        let num_players = 4_500i64;
        let players: Vec<Player> = (1..=num_players)
            .map(|id| make_player(id, id % 50 == 0))
            .collect();

        let base_date = NaiveDate::from_ymd_opt(2021, 6, 1).unwrap();
        let mut matches = Vec::with_capacity(80_000);
        let mut seed: u64 = 0x1234_5678_9abc_def0;
        let mut next_u64 = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed
        };

        for i in 1..=80_000i64 {
            let is_doubles = (next_u64() & 1) == 1;
            let day_offset = (i / 50) as u64;
            let played_date = base_date + chrono::Duration::days(day_offset as i64);
            let a1 = (next_u64() % (num_players as u64)) as i64 + 1;
            let b1 = ((a1 + (next_u64() % 200) as i64) % num_players) + 1;
            let (a2, b2, disc) = if is_doubles {
                let a2 = ((a1 + 7) % num_players) + 1;
                let b2 = ((b1 + 11) % num_players) + 1;
                (Some(a2), Some(b2), Discipline::Doubles)
            } else {
                (None, None, Discipline::Singles)
            };
            matches.push(MatchRecord {
                match_id: i,
                source: if i % 10 == 0 {
                    MatchSource::Club
                } else {
                    MatchSource::Usab
                },
                match_fingerprint: format!("syn_{i}"),
                external_key: None,
                tournament_id: Some(i / 200 + 1),
                club_event: None,
                played_date,
                discipline: disc,
                category: None,
                age_group: Some("U17".into()),
                round_name: None,
                round_order: (i % 80) as i32,
                team_a_p1: a1,
                team_a_p2: a2,
                team_b_p1: b1,
                team_b_p2: b2,
                winner_side: if (next_u64() & 1) == 0 {
                    WinnerSide::A
                } else {
                    WinnerSide::B
                },
                raw_score: Some("21-14, 21-17".into()),
                status: MatchStatus::Completed,
                duration_minutes: None,
                updated_at: Utc::now(),
            });
        }

        let start = Instant::now();
        let out = replay_all(&players, &matches, &[], &cfg);
        let elapsed = start.elapsed();
        assert!(!out.ratings.is_empty());
        assert!(out.history.len() > 200_000);
        // In debug mode allow generous budget; release test verifies < 2s cleanly.
        if !cfg!(debug_assertions) {
            assert!(
                elapsed.as_secs_f64() < 2.0,
                "80k-match replay took {:.3}s (limit < 2.0s)",
                elapsed.as_secs_f64()
            );
        }
    }
}
