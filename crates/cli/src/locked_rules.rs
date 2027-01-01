//! The rating rules locked at the end of Milestone 4 (`docs/SPEC.md` Section 11.10).

use ratings::LockedVersions;

/// The locked file. Its checksum is in `milestone4_locked.sha256` beside it.
const LOCKED_JSON: &str = include_str!("milestone4_locked.json");

pub fn load() -> LockedVersions {
    serde_json::from_str(LOCKED_JSON).expect("the locked file is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Days, NaiveDate};
    use domain::{
        Discipline, MatchRecord, MatchSource, OpenSkillConfig, Player, RatingSet, WinnerSide,
        parse_score,
    };
    use ratings::{LockedReport, MarginRuleOptions, judge_locked};

    fn player(id: i64) -> Player {
        Player {
            player_id: id,
            usab_id: Some(id.to_string()),
            club_player_key: None,
            international_key: None,
            name: format!("Player {id}"),
            gender: None,
            clubs: vec![],
            states: vec![],
            est_birth_year: None,
            country: None,
            is_international: false,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        }
    }

    /// Singles and doubles among eight players, one match every three days from 2022.
    fn season(n: i64) -> Vec<MatchRecord> {
        (0..n)
            .map(|i| {
                let x = i % 8;
                let y = (x + 1 + (i / 8) % 7) % 8;
                let doubles = i % 3 == 2;
                let others: Vec<i64> = (0..8).filter(|p| *p != x && *p != y).collect();
                let winner = if x < y || i % 5 == 0 {
                    WinnerSide::A
                } else {
                    WinnerSide::B
                };
                let score = [
                    "21-12, 21-17",
                    "21-19, 8-21, 21-19",
                    "15-11, 15-8",
                    "21-15, 5-2 Ret.",
                ][(i % 7 % 4) as usize];
                MatchRecord {
                    match_id: i,
                    source: MatchSource::Usab,
                    match_fingerprint: format!("fp{i:06}"),
                    external_key: None,
                    tournament_id: Some(1),
                    club_event: None,
                    played_date: NaiveDate::from_ymd_opt(2022, 1, 1).unwrap()
                        + Days::new(i as u64 * 3),
                    discipline: if doubles {
                        Discipline::Doubles
                    } else {
                        Discipline::Singles
                    },
                    category: None,
                    age_group: None,
                    round_name: None,
                    round_order: 0,
                    team_a_p1: x + 1,
                    team_a_p2: doubles.then(|| others[0] + 1),
                    team_b_p1: y + 1,
                    team_b_p2: doubles.then(|| others[1] + 1),
                    winner_side: winner,
                    raw_score: Some(score.to_string()),
                    status: parse_score(score).unwrap().inferred_status(),
                    duration_minutes: None,
                    updated_at: DateTime::UNIX_EPOCH,
                }
            })
            .collect()
    }

    fn run(needed: usize, matches: &[MatchRecord]) -> LockedReport {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let options = MarginRuleOptions {
            rating_set: RatingSet::Usab,
            warmup_matches: 5,
            val_from: day(2022, 1, 1),
            val_to: day(2023, 1, 1),
            test_from: day(2024, 1, 1),
            score_test: false,
        };
        let players: Vec<Player> = (1..=8).map(player).collect();
        let locked = LockedVersions {
            cutoff: day(2023, 6, 30),
            matches_needed: needed,
            ..load()
        };
        judge_locked(&players, matches, &[], &options, &locked)
    }

    /// The locked configs and the code that runs them must not change. If this fails, the locked
    /// rules no longer mean what they did when they were locked.
    #[test]
    fn locked_rules_still_give_the_same_predictions() {
        let scores = run(100, &season(400)).scores.unwrap();
        let losses: Vec<f64> = scores
            .versions
            .iter()
            .map(|v| v.result.split.metrics.overall.log_loss)
            .collect();
        let expected = [
            0.3899667936650011,
            0.5561175961150654,
            0.5414131046426028,
            0.5735860303752051,
        ];
        assert_eq!(losses.len(), expected.len());
        for (x, y) in losses.iter().zip(expected) {
            assert!((x - y).abs() < 1e-9, "{losses:?}");
        }
    }

    #[test]
    fn nothing_is_scored_early_and_later_matches_do_not_change_the_result() {
        let matches = season(400);
        let early = run(100, &matches[..250]);
        assert!(early.scored_matches > 0 && early.scored_matches < 100);
        assert!(early.scores.is_none());
        let at = run(100, &matches[..300]).scores.unwrap();
        let later = run(100, &matches).scores.unwrap();
        assert_eq!(at.matches, 100);
        assert!(at.first_day > NaiveDate::from_ymd_opt(2023, 6, 30).unwrap());
        assert_eq!(
            serde_json::to_string(&at).unwrap(),
            serde_json::to_string(&later).unwrap()
        );
    }

    #[test]
    fn plan_and_todays_rule_are_locked() {
        let locked = load();
        assert_eq!(locked.matches_needed, 5000);
        assert_eq!(locked.cutoff, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
        assert_eq!(locked.versions.len(), 4);
        assert_eq!(
            locked.versions[0].config.base.config_hash_sha256(),
            OpenSkillConfig::production_v2_0_0().config_hash_sha256()
        );
    }
}
