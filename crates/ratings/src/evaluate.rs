use crate::openskill::{Rating, predict_win, rate_plackett_luce};
use crate::replay::{
    apply_overrides, has_duplicate_participants, match_openskill_scores,
    sort_matches_deterministically,
};
use chrono::NaiveDate;
use domain::{
    Discipline, MatchOverride, MatchRecord, MatchSource, OpenSkillConfig, Player, RatingSet,
    WinnerSide,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluateOptions {
    pub rating_set: RatingSet,
    pub warmup_matches: i32,
    pub eval_from: Option<NaiveDate>,
    pub eval_to: Option<NaiveDate>,
}

impl Default for EvaluateOptions {
    fn default() -> Self {
        Self {
            rating_set: RatingSet::Usab,
            warmup_matches: 5,
            eval_from: None,
            eval_to: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationBucket {
    pub label: String,
    pub min_prob: f64,
    pub max_prob: f64,
    pub count: usize,
    pub avg_predicted: f64,
    pub empirical_win_rate: f64,
    pub abs_error: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalMetrics {
    pub evaluated_matches: usize,
    pub log_loss: f64,
    pub brier_score: f64,
    pub pick_accuracy: f64,
    pub ece: f64,
    pub calibration_buckets: Vec<CalibrationBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluationReport {
    pub config: OpenSkillConfig,
    pub options: EvaluateOptions,
    pub overall: EvalMetrics,
    pub singles: EvalMetrics,
    pub doubles: EvalMetrics,
    pub international: EvalMetrics,
}

#[derive(Default)]
struct MetricsAccumulator {
    count: usize,
    log_loss_sum: f64,
    brier_sum: f64,
    correct_sum: f64,
    bucket_counts: [usize; 5],
    bucket_pred_sum: [f64; 5],
    bucket_win_sum: [f64; 5],
}

impl MetricsAccumulator {
    fn record(&mut self, p_team_a: f64, team_a_won: bool) {
        let y = if team_a_won { 1.0 } else { 0.0 };
        let p = p_team_a.clamp(1e-12, 1.0 - 1e-12);
        let ll = -(y * p.ln() + (1.0 - y) * (1.0 - p).ln());
        let brier = (p_team_a - y).powi(2);

        let (p_fav, fav_won) = if (p_team_a - 0.5).abs() < 1e-12 {
            (0.5, 0.5)
        } else if p_team_a > 0.5 {
            (p_team_a, y)
        } else {
            (1.0 - p_team_a, 1.0 - y)
        };

        self.count += 1;
        self.log_loss_sum += ll;
        self.brier_sum += brier;
        self.correct_sum += fav_won;

        let bucket_idx = (((p_fav - 0.5) / 0.1).floor() as isize).clamp(0, 4) as usize;
        self.bucket_counts[bucket_idx] += 1;
        self.bucket_pred_sum[bucket_idx] += p_fav;
        self.bucket_win_sum[bucket_idx] += fav_won;
    }

    fn finalize(&self) -> EvalMetrics {
        let labels = ["50-60%", "60-70%", "70-80%", "80-90%", "90-100%"];
        let mut buckets = Vec::with_capacity(5);
        let mut ece = 0.0;

        for (idx, label) in labels.iter().enumerate() {
            let c = self.bucket_counts[idx];
            let min_prob = 0.5 + (idx as f64) * 0.1;
            let max_prob = min_prob + 0.1;
            let (avg_pred, emp_rate, abs_err) = if c > 0 {
                let ap = self.bucket_pred_sum[idx] / (c as f64);
                let er = self.bucket_win_sum[idx] / (c as f64);
                let ae = (er - ap).abs();
                if self.count > 0 {
                    ece += ((c as f64) / (self.count as f64)) * ae;
                }
                (ap, er, ae)
            } else {
                (0.0, 0.0, 0.0)
            };

            buckets.push(CalibrationBucket {
                label: (*label).to_string(),
                min_prob,
                max_prob,
                count: c,
                avg_predicted: avg_pred,
                empirical_win_rate: emp_rate,
                abs_error: abs_err,
            });
        }

        if self.count == 0 {
            EvalMetrics {
                evaluated_matches: 0,
                log_loss: 0.0,
                brier_score: 0.0,
                pick_accuracy: 0.0,
                ece: 0.0,
                calibration_buckets: buckets,
            }
        } else {
            let n = self.count as f64;
            EvalMetrics {
                evaluated_matches: self.count,
                log_loss: self.log_loss_sum / n,
                brier_score: self.brier_sum / n,
                pick_accuracy: self.correct_sum / n,
                ece,
                calibration_buckets: buckets,
            }
        }
    }
}

/// Prequential (walk-forward, zero-leakage) chronological accuracy evaluator.
///
/// For every rated match in chronological order:
/// 1. If all participating players have at least `options.warmup_matches` prior rated matches
///    (and the match date falls within `[eval_from, eval_to]` when provided), evaluates
///    `predict_win` *strictly before* calling `rate_plackett_luce`.
/// 2. Updates ratings with `rate_plackett_luce` so future matches observe the result.
pub fn evaluate_walk_forward(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    config: &OpenSkillConfig,
    options: &EvaluateOptions,
) -> EvaluationReport {
    let intl_map: HashMap<i64, bool> = players
        .iter()
        .map(|p| (p.player_id, p.is_international))
        .collect();

    let mut effective = apply_overrides(matches, overrides);
    sort_matches_deterministically(&mut effective);

    let mut overall = MetricsAccumulator::default();
    let mut singles = MetricsAccumulator::default();
    let mut doubles = MetricsAccumulator::default();
    let mut international = MetricsAccumulator::default();

    // Maintain separate rating state per discipline
    let mut states: HashMap<(Discipline, i64), (Rating, i32)> = HashMap::new();

    for m in &effective {
        if options.rating_set == RatingSet::Usab && m.source != MatchSource::Usab {
            continue;
        }
        if !m.status.is_rated() {
            continue;
        }
        if m.discipline == Discipline::Doubles && (m.team_a_p2.is_none() || m.team_b_p2.is_none()) {
            continue;
        }
        if has_duplicate_participants(m) {
            continue;
        }

        let team_a_ids = m.team_a_ids();
        let team_b_ids = m.team_b_ids();

        let mut team_a_ratings = Vec::with_capacity(team_a_ids.len());
        let mut team_b_ratings = Vec::with_capacity(team_b_ids.len());
        let mut min_prior = i32::MAX;

        for &pid in &team_a_ids {
            let entry = states.entry((m.discipline, pid)).or_insert_with(|| {
                let r = if intl_map.get(&pid).copied().unwrap_or(false) {
                    Rating::international_prior(config)
                } else {
                    Rating::default_newcomer(config)
                };
                (r, 0)
            });
            min_prior = min_prior.min(entry.1);
            team_a_ratings.push(entry.0);
        }

        for &pid in &team_b_ids {
            let entry = states.entry((m.discipline, pid)).or_insert_with(|| {
                let r = if intl_map.get(&pid).copied().unwrap_or(false) {
                    Rating::international_prior(config)
                } else {
                    Rating::default_newcomer(config)
                };
                (r, 0)
            });
            min_prior = min_prior.min(entry.1);
            team_b_ratings.push(entry.0);
        }

        let in_date_window = options.eval_from.is_none_or(|from| m.played_date >= from)
            && options.eval_to.is_none_or(|to| m.played_date <= to);

        // STRICT PREQUENTIAL EVALUATION: predict BEFORE updating ratings!
        if min_prior >= options.warmup_matches && in_date_window {
            let probs = predict_win(&[team_a_ratings.clone(), team_b_ratings.clone()], config);
            let p_a = probs[0];
            let a_won = m.winner_side == WinnerSide::A;

            overall.record(p_a, a_won);
            match m.discipline {
                Discipline::Singles => singles.record(p_a, a_won),
                Discipline::Doubles => doubles.record(p_a, a_won),
            }
            let has_intl = team_a_ids
                .iter()
                .chain(team_b_ids.iter())
                .any(|pid| intl_map.get(pid).copied().unwrap_or(false));
            if has_intl {
                international.record(p_a, a_won);
            }
        }

        // Now update ratings with the match outcome
        let ranks = match m.winner_side {
            WinnerSide::A => [1usize, 2usize],
            WinnerSide::B => [2usize, 1usize],
        };
        let scores = match_openskill_scores(m);
        let updated = rate_plackett_luce(
            &[team_a_ratings, team_b_ratings],
            &ranks,
            scores.as_ref().map(|s| s.as_slice()),
            config,
        );

        for (idx, &pid) in team_a_ids.iter().enumerate() {
            let entry = states.get_mut(&(m.discipline, pid)).unwrap();
            entry.0 = updated[0][idx];
            entry.1 += 1;
        }
        for (idx, &pid) in team_b_ids.iter().enumerate() {
            let entry = states.get_mut(&(m.discipline, pid)).unwrap();
            entry.0 = updated[1][idx];
            entry.1 += 1;
        }
    }

    EvaluationReport {
        config: config.clone(),
        options: options.clone(),
        overall: overall.finalize(),
        singles: singles.finalize(),
        doubles: doubles.finalize(),
        international: international.finalize(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use domain::MatchStatus;

    fn player(id: i64, is_intl: bool) -> Player {
        Player {
            player_id: id,
            usab_id: if is_intl {
                None
            } else {
                Some(format!("u{id}"))
            },
            club_player_key: None,
            international_key: if is_intl {
                Some(format!("intl:CAN:p{id}"))
            } else {
                None
            },
            name: format!("P{id}"),
            gender: Some("M".into()),
            clubs: vec![],
            states: vec![],
            est_birth_year: None,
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

    fn match_rec(
        id: i64,
        date: NaiveDate,
        a: i64,
        b: i64,
        winner: WinnerSide,
        score: &str,
    ) -> MatchRecord {
        MatchRecord {
            match_id: id,
            source: MatchSource::Usab,
            match_fingerprint: format!("fp_{id}"),
            external_key: None,
            tournament_id: Some(1),
            club_event: None,
            played_date: date,
            discipline: Discipline::Singles,
            category: Some("BS".into()),
            age_group: Some("U15".into()),
            round_name: None,
            round_order: id as i32,
            team_a_p1: a,
            team_a_p2: None,
            team_b_p1: b,
            team_b_p2: None,
            winner_side: winner,
            raw_score: Some(score.into()),
            status: MatchStatus::Completed,
            duration_minutes: None,
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn verifies_exact_metrics_and_zero_future_leakage() {
        let cfg = OpenSkillConfig::default();
        let players = vec![player(1, false), player(2, false)];

        // Match 1 on day 1 with warmup=0 -> both newcomers have equal rating -> p = 0.5
        // Match 2 on day 2 -> player 1 beat player 2 in match 1, so p_a > 0.5
        let d1 = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2026, 1, 3).unwrap();

        let m1 = match_rec(1, d1, 1, 2, WinnerSide::A, "21-15, 21-15");
        let m2 = match_rec(2, d2, 1, 2, WinnerSide::A, "21-15, 21-15");
        let m3_future_upset = match_rec(3, d3, 1, 2, WinnerSide::B, "21-1, 21-1");

        // Evaluate only match 1 (warmup=0, eval_to=d1): exact p = 0.5 -> log_loss = ln(2), brier = 0.25, acc = 0.5
        let r_d1 = evaluate_walk_forward(
            &players,
            &[m1.clone(), m2.clone(), m3_future_upset.clone()],
            &[],
            &cfg,
            &EvaluateOptions {
                rating_set: RatingSet::Usab,
                warmup_matches: 0,
                eval_from: Some(d1),
                eval_to: Some(d1),
            },
        );
        assert_eq!(r_d1.overall.evaluated_matches, 1);
        assert!((r_d1.overall.log_loss - 2.0_f64.ln()).abs() < 1e-12);
        assert!((r_d1.overall.brier_score - 0.25).abs() < 1e-12);
        assert!((r_d1.overall.pick_accuracy - 0.5).abs() < 1e-12);
        assert!((r_d1.overall.ece - 0.0).abs() < 1e-12);

        // Zero future leakage: adding m3 on d3 MUST NOT affect evaluation of [d1..=d2]
        let r_without_m3 = evaluate_walk_forward(
            &players,
            &[m1.clone(), m2.clone()],
            &[],
            &cfg,
            &EvaluateOptions {
                rating_set: RatingSet::Usab,
                warmup_matches: 1,
                eval_from: None,
                eval_to: Some(d2),
            },
        );
        let r_with_m3 = evaluate_walk_forward(
            &players,
            &[m1, m2, m3_future_upset],
            &[],
            &cfg,
            &EvaluateOptions {
                rating_set: RatingSet::Usab,
                warmup_matches: 1,
                eval_from: None,
                eval_to: Some(d2),
            },
        );
        assert_eq!(r_without_m3.overall.evaluated_matches, 1);
        assert_eq!(
            r_without_m3.overall.log_loss.to_bits(),
            r_with_m3.overall.log_loss.to_bits()
        );
        assert_eq!(
            r_without_m3.overall.brier_score.to_bits(),
            r_with_m3.overall.brier_score.to_bits()
        );
        assert_eq!(r_with_m3.overall.pick_accuracy, 1.0);
    }
}
