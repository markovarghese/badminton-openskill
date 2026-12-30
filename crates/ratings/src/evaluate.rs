use crate::openskill::{Rating, predict_win, rate_plackett_luce};
use crate::replay::{
    apply_overrides, has_duplicate_participants, match_openskill_scores,
    sort_matches_deterministically,
};
use chrono::{Datelike, NaiveDate};
use domain::{
    Discipline, MatchOverride, MatchRecord, MatchSource, MatchStatus, OpenSkillConfig, Player,
    RatingSet, ScoringFormat, WinnerSide, classify_bo3_format, parse_score,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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
pub struct SplitMetrics {
    pub overall: EvalMetrics,
    pub singles: EvalMetrics,
    pub doubles: EvalMetrics,
    pub international: EvalMetrics,
    pub pt15_2026: EvalMetrics,
    pub pt21_2026: EvalMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluationReport {
    pub config: OpenSkillConfig,
    pub options: EvaluateOptions,
    pub overall: EvalMetrics,
    pub singles: EvalMetrics,
    pub doubles: EvalMetrics,
    pub international: EvalMetrics,
    pub pt15_2026: EvalMetrics,
    pub pt21_2026: EvalMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EloEvaluationReport {
    pub k_factor: f64,
    pub initial_rating: f64,
    pub options: EvaluateOptions,
    pub overall: EvalMetrics,
    pub singles: EvalMetrics,
    pub doubles: EvalMetrics,
    pub international: EvalMetrics,
    pub pt15_2026: EvalMetrics,
    pub pt21_2026: EvalMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EloSweepEntry {
    pub label: String,
    pub k_factor: f64,
    pub validation: SplitMetrics,
    pub test: SplitMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenSkillSweepEntry {
    pub label: String,
    pub axis: String,
    pub config: OpenSkillConfig,
    pub validation: SplitMetrics,
    pub test: SplitMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuningDecision {
    pub adopt_new_config: bool,
    pub selected_label: String,
    pub selected_config: OpenSkillConfig,
    pub val_log_loss_gain_vs_stock: f64,
    pub test_log_loss_gain_vs_stock: f64,
    pub val_ece_delta_vs_stock: f64,
    pub test_ece_delta_vs_stock: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuningSweepReport {
    pub rating_set: RatingSet,
    pub warmup_matches: i32,
    pub val_from: NaiveDate,
    pub val_to: NaiveDate,
    pub test_from: NaiveDate,
    pub test_to: Option<NaiveDate>,
    pub total_players: usize,
    pub total_matches: usize,
    pub elo_baselines: Vec<EloSweepEntry>,
    pub stock_baseline: OpenSkillSweepEntry,
    pub pure_wl_baseline: OpenSkillSweepEntry,
    pub axis_sweeps: Vec<OpenSkillSweepEntry>,
    pub joint_candidates: Vec<OpenSkillSweepEntry>,
    pub best_limit_sigma_false_diagnostic: Option<OpenSkillSweepEntry>,
    pub decision: TuningDecision,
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

#[derive(Default)]
struct SplitAccumulators {
    overall: MetricsAccumulator,
    singles: MetricsAccumulator,
    doubles: MetricsAccumulator,
    international: MetricsAccumulator,
    pt15_2026: MetricsAccumulator,
    pt21_2026: MetricsAccumulator,
}

impl SplitAccumulators {
    fn record(
        &mut self,
        discipline: Discipline,
        has_intl: bool,
        format_2026: Option<ScoringFormat>,
        p_a: f64,
        a_won: bool,
    ) {
        self.overall.record(p_a, a_won);
        match discipline {
            Discipline::Singles => self.singles.record(p_a, a_won),
            Discipline::Doubles => self.doubles.record(p_a, a_won),
        }
        if has_intl {
            self.international.record(p_a, a_won);
        }
        match format_2026 {
            Some(ScoringFormat::Pt15) => self.pt15_2026.record(p_a, a_won),
            Some(ScoringFormat::Pt21) => self.pt21_2026.record(p_a, a_won),
            None => {}
        }
    }

    fn finalize(&self) -> SplitMetrics {
        SplitMetrics {
            overall: self.overall.finalize(),
            singles: self.singles.finalize(),
            doubles: self.doubles.finalize(),
            international: self.international.finalize(),
            pt15_2026: self.pt15_2026.finalize(),
            pt21_2026: self.pt21_2026.finalize(),
        }
    }
}

struct PreparedMatch {
    played_date: NaiveDate,
    discipline: Discipline,
    team_a_ids: Vec<i64>,
    team_b_ids: Vec<i64>,
    winner_side: WinnerSide,
    scores: Option<[f64; 2]>,
    has_intl: bool,
    format_2026: Option<ScoringFormat>,
}

fn prepare_rated_matches(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    rating_set: RatingSet,
) -> (HashMap<i64, bool>, Vec<PreparedMatch>) {
    let intl_map: HashMap<i64, bool> = players
        .iter()
        .map(|p| (p.player_id, p.is_international))
        .collect();

    let mut effective = apply_overrides(matches, overrides);
    sort_matches_deterministically(&mut effective);

    let mut prepared = Vec::with_capacity(effective.len());
    for m in &effective {
        if rating_set == RatingSet::Usab && m.source != MatchSource::Usab {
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
        let has_intl = team_a_ids
            .iter()
            .chain(team_b_ids.iter())
            .any(|pid| intl_map.get(pid).copied().unwrap_or(false));

        let format_2026 = if m.played_date.year() == 2026 && m.status == MatchStatus::Completed {
            m.raw_score
                .as_deref()
                .and_then(|s| parse_score(s).ok())
                .and_then(|p| p.completed_games().and_then(classify_bo3_format))
        } else {
            None
        };

        prepared.push(PreparedMatch {
            played_date: m.played_date,
            discipline: m.discipline,
            team_a_ids,
            team_b_ids,
            winner_side: m.winner_side,
            scores: match_openskill_scores(m),
            has_intl,
            format_2026,
        });
    }

    (intl_map, prepared)
}

fn date_in_window(d: NaiveDate, from: Option<NaiveDate>, to: Option<NaiveDate>) -> bool {
    from.is_none_or(|f| d >= f) && to.is_none_or(|t| d <= t)
}

fn evaluate_openskill_windows(
    intl_map: &HashMap<i64, bool>,
    prepared: &[PreparedMatch],
    config: &OpenSkillConfig,
    warmup_matches: i32,
    windows: &[(Option<NaiveDate>, Option<NaiveDate>)],
) -> Vec<SplitMetrics> {
    let mut accs: Vec<SplitAccumulators> = (0..windows.len())
        .map(|_| SplitAccumulators::default())
        .collect();
    let mut states: HashMap<(Discipline, i64), (Rating, i32)> = HashMap::new();

    for m in prepared {
        let mut team_a_ratings = Vec::with_capacity(m.team_a_ids.len());
        let mut team_b_ratings = Vec::with_capacity(m.team_b_ids.len());
        let mut min_prior = i32::MAX;

        for &pid in &m.team_a_ids {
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

        for &pid in &m.team_b_ids {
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

        // STRICT PREQUENTIAL EVALUATION: predict BEFORE updating ratings!
        if min_prior >= warmup_matches {
            let any_window = windows
                .iter()
                .any(|&(from, to)| date_in_window(m.played_date, from, to));
            if any_window {
                let probs = predict_win(&[team_a_ratings.clone(), team_b_ratings.clone()], config);
                let p_a = probs[0];
                let a_won = m.winner_side == WinnerSide::A;
                for (w_idx, &(from, to)) in windows.iter().enumerate() {
                    if date_in_window(m.played_date, from, to) {
                        accs[w_idx].record(m.discipline, m.has_intl, m.format_2026, p_a, a_won);
                    }
                }
            }
        }

        let ranks = match m.winner_side {
            WinnerSide::A => [1usize, 2usize],
            WinnerSide::B => [2usize, 1usize],
        };
        let updated = rate_plackett_luce(
            &[team_a_ratings, team_b_ratings],
            &ranks,
            m.scores.as_ref().map(|s| s.as_slice()),
            config,
        );

        for (idx, &pid) in m.team_a_ids.iter().enumerate() {
            let entry = states.get_mut(&(m.discipline, pid)).unwrap();
            entry.0 = updated[0][idx];
            entry.1 += 1;
        }
        for (idx, &pid) in m.team_b_ids.iter().enumerate() {
            let entry = states.get_mut(&(m.discipline, pid)).unwrap();
            entry.0 = updated[1][idx];
            entry.1 += 1;
        }
    }

    accs.iter().map(SplitAccumulators::finalize).collect()
}

fn evaluate_elo_windows(
    prepared: &[PreparedMatch],
    k_factor: f64,
    initial_rating: f64,
    warmup_matches: i32,
    windows: &[(Option<NaiveDate>, Option<NaiveDate>)],
) -> Vec<SplitMetrics> {
    let mut accs: Vec<SplitAccumulators> = (0..windows.len())
        .map(|_| SplitAccumulators::default())
        .collect();
    let mut states: HashMap<(Discipline, i64), (f64, i32)> = HashMap::new();

    for m in prepared {
        let mut sum_a = 0.0;
        let mut sum_b = 0.0;
        let mut min_prior = i32::MAX;

        for &pid in &m.team_a_ids {
            let entry = states
                .entry((m.discipline, pid))
                .or_insert((initial_rating, 0));
            min_prior = min_prior.min(entry.1);
            sum_a += entry.0;
        }
        for &pid in &m.team_b_ids {
            let entry = states
                .entry((m.discipline, pid))
                .or_insert((initial_rating, 0));
            min_prior = min_prior.min(entry.1);
            sum_b += entry.0;
        }

        let r_a = sum_a / (m.team_a_ids.len() as f64);
        let r_b = sum_b / (m.team_b_ids.len() as f64);
        let p_a = 1.0 / (1.0 + 10.0_f64.powf((r_b - r_a) / 400.0));
        let a_won = m.winner_side == WinnerSide::A;

        if min_prior >= warmup_matches {
            for (w_idx, &(from, to)) in windows.iter().enumerate() {
                if date_in_window(m.played_date, from, to) {
                    accs[w_idx].record(m.discipline, m.has_intl, m.format_2026, p_a, a_won);
                }
            }
        }

        let y = if a_won { 1.0 } else { 0.0 };
        let delta = k_factor * (y - p_a);
        for &pid in &m.team_a_ids {
            let entry = states.get_mut(&(m.discipline, pid)).unwrap();
            entry.0 += delta;
            entry.1 += 1;
        }
        for &pid in &m.team_b_ids {
            let entry = states.get_mut(&(m.discipline, pid)).unwrap();
            entry.0 -= delta;
            entry.1 += 1;
        }
    }

    accs.iter().map(SplitAccumulators::finalize).collect()
}

/// Prequential (walk-forward, zero-leakage) chronological accuracy evaluator for OpenSkill.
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
    let (intl_map, prepared) =
        prepare_rated_matches(players, matches, overrides, options.rating_set);
    let mut splits = evaluate_openskill_windows(
        &intl_map,
        &prepared,
        config,
        options.warmup_matches,
        &[(options.eval_from, options.eval_to)],
    );
    let split = splits.pop().unwrap();

    EvaluationReport {
        config: config.clone(),
        options: options.clone(),
        overall: split.overall,
        singles: split.singles,
        doubles: split.doubles,
        international: split.international,
        pt15_2026: split.pt15_2026,
        pt21_2026: split.pt21_2026,
    }
}

/// Prequential (walk-forward, zero-leakage) chronological accuracy evaluator for standard Elo.
///
/// Uses initial rating `1500.0` per discipline and team-average rating for doubles.
pub fn evaluate_elo_walk_forward(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    k_factor: f64,
    options: &EvaluateOptions,
) -> EloEvaluationReport {
    const INITIAL_ELO: f64 = 1500.0;
    let (_, prepared) = prepare_rated_matches(players, matches, overrides, options.rating_set);
    let mut splits = evaluate_elo_windows(
        &prepared,
        k_factor,
        INITIAL_ELO,
        options.warmup_matches,
        &[(options.eval_from, options.eval_to)],
    );
    let split = splits.pop().unwrap();

    EloEvaluationReport {
        k_factor,
        initial_rating: INITIAL_ELO,
        options: options.clone(),
        overall: split.overall,
        singles: split.singles,
        doubles: split.doubles,
        international: split.international,
        pt15_2026: split.pt15_2026,
        pt21_2026: split.pt21_2026,
    }
}

/// Run the Milestone 2 Section 9.1 parameter tuning sweep across Elo baselines,
/// stock OpenSkill v5.2.0, Pure W/L, single-axis sweeps (`margin`, `tau`, `beta`,
/// `limit_sigma`, `intl_prior`), and a joint grid over top validation candidates.
#[allow(clippy::too_many_arguments)]
pub fn run_tuning_sweep(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    rating_set: RatingSet,
    warmup_matches: i32,
    val_from: NaiveDate,
    val_to: NaiveDate,
    test_from: NaiveDate,
    test_to: Option<NaiveDate>,
) -> TuningSweepReport {
    let (intl_map, prepared) = prepare_rated_matches(players, matches, overrides, rating_set);
    let windows = [(Some(val_from), Some(val_to)), (Some(test_from), test_to)];

    let eval_os = |label: String, axis: &str, cfg: OpenSkillConfig| -> OpenSkillSweepEntry {
        let mut res =
            evaluate_openskill_windows(&intl_map, &prepared, &cfg, warmup_matches, &windows);
        let test = res.pop().unwrap();
        let validation = res.pop().unwrap();
        OpenSkillSweepEntry {
            label,
            axis: axis.to_string(),
            config: cfg,
            validation,
            test,
        }
    };

    // 1. Standard Elo baselines
    let elo_baselines: Vec<EloSweepEntry> = [16.0, 24.0, 32.0, 40.0]
        .into_iter()
        .map(|k| {
            let mut res = evaluate_elo_windows(&prepared, k, 1500.0, warmup_matches, &windows);
            let test = res.pop().unwrap();
            let validation = res.pop().unwrap();
            EloSweepEntry {
                label: format!("Elo (K={k:.0})"),
                k_factor: k,
                validation,
                test,
            }
        })
        .collect();

    // 2. Stock OpenSkill v5.2.0 & Pure W/L baselines
    let stock_cfg = OpenSkillConfig::stock_v5_2_0();
    let stock_baseline = eval_os(
        "Stock OpenSkill v5.2.0".to_string(),
        "baseline",
        stock_cfg.clone(),
    );

    let mut wl_cfg = stock_cfg.clone();
    wl_cfg.margin = None;
    let pure_wl_baseline = eval_os("Pure W/L OpenSkill".to_string(), "baseline", wl_cfg);

    // 3. Single-axis sweeps around stock OpenSkill v5.2.0
    let mut axis_sweeps = Vec::new();

    // 3a. Margin sweep
    let margin_values: [Option<f64>; 5] = [None, Some(1.5), Some(2.5), Some(3.5), Some(5.0)];
    let mut margin_results: Vec<(Option<f64>, f64)> = Vec::new();
    for m in margin_values {
        let mut cfg = stock_cfg.clone();
        cfg.margin = m;
        let label = match m {
            None => "margin=None (pure W/L)".to_string(),
            Some(v) => format!("margin={v:.1}"),
        };
        let entry = eval_os(label, "margin", cfg);
        margin_results.push((m, entry.validation.overall.log_loss));
        axis_sweeps.push(entry);
    }

    // 3b. Tau sweep
    let tau_values: [(&str, f64); 8] = [
        ("tau=0.0000", 0.0),
        ("tau=0.0417 (25/600)", 25.0 / 600.0),
        ("tau=0.0833 (25/300)", 25.0 / 300.0),
        ("tau=0.1500", 0.15),
        ("tau=0.2500", 0.25),
        ("tau=0.4000", 0.40),
        ("tau=0.5000", 0.50),
        ("tau=0.6000", 0.60),
    ];
    let mut tau_results: Vec<(f64, f64)> = Vec::new();
    for (lbl, t) in tau_values {
        let mut cfg = stock_cfg.clone();
        cfg.tau = t;
        let entry = eval_os(lbl.to_string(), "tau", cfg);
        tau_results.push((t, entry.validation.overall.log_loss));
        axis_sweeps.push(entry);
    }

    // 3c. Beta sweep
    let beta_values: [(&str, f64); 8] = [
        ("beta=2.500", 2.5),
        ("beta=3.333 (25/7.5)", 25.0 / 7.5),
        ("beta=4.167 (25/6)", 25.0 / 6.0),
        ("beta=5.500", 5.5),
        ("beta=7.000", 7.0),
        ("beta=9.000", 9.0),
        ("beta=11.000", 11.0),
        ("beta=13.000", 13.0),
    ];
    let mut beta_results: Vec<(f64, f64)> = Vec::new();
    for (lbl, b) in beta_values {
        let mut cfg = stock_cfg.clone();
        cfg.beta = b;
        let entry = eval_os(lbl.to_string(), "beta", cfg);
        beta_results.push((b, entry.validation.overall.log_loss));
        axis_sweeps.push(entry);
    }

    // 3d. limit_sigma diagnostic
    {
        let mut cfg = stock_cfg.clone();
        cfg.limit_sigma = false;
        axis_sweeps.push(eval_os(
            "limit_sigma=false (diagnostic)".to_string(),
            "limit_sigma",
            cfg,
        ));
    }

    // 3e. International prior sweep
    let intl_values: [(&str, f64, f64); 5] = [
        ("intl=(25.0, 8.333) [no prior]", 25.0, 25.0 / 3.0),
        ("intl=(28.0, 7.0)", 28.0, 7.0),
        ("intl=(30.0, 6.0)", 30.0, 6.0),
        ("intl=(32.0, 6.0)", 32.0, 6.0),
        ("intl=(35.0, 5.0)", 35.0, 5.0),
    ];
    let mut intl_results: Vec<((f64, f64), f64)> = Vec::new();
    for (lbl, mu, sig) in intl_values {
        let mut cfg = stock_cfg.clone();
        cfg.international_mu = mu;
        cfg.international_sigma = sig;
        let entry = eval_os(lbl.to_string(), "intl_prior", cfg);
        intl_results.push(((mu, sig), entry.validation.overall.log_loss));
        axis_sweeps.push(entry);
    }

    // 4. Joint grid over top validation values + key margin-beta interactions (limit_sigma = true)
    margin_results.sort_by(|a, b| a.1.total_cmp(&b.1));
    tau_results.sort_by(|a, b| a.1.total_cmp(&b.1));
    beta_results.sort_by(|a, b| a.1.total_cmp(&b.1));
    intl_results.sort_by(|a, b| a.1.total_cmp(&b.1));

    // Always include margin=1.5, 2.5, 3.5, and None in the joint grid because margin and beta
    // interact strongly (lower margin extracts stronger ordering signal once beta scales probabilities).
    let mut top_margins: Vec<Option<f64>> = vec![None, Some(1.5), Some(2.5), Some(3.5)];
    for (m, _) in margin_results.iter().take(2) {
        if !top_margins.contains(m) {
            top_margins.push(*m);
        }
    }
    let top_taus: Vec<f64> = tau_results.iter().take(3).map(|(v, _)| *v).collect();
    let top_betas: Vec<f64> = beta_results.iter().take(4).map(|(v, _)| *v).collect();
    let top_intls: Vec<(f64, f64)> = vec![intl_results[0].0, (32.0, 6.0)];

    let mut seen_hashes: HashSet<String> = HashSet::new();
    seen_hashes.insert(stock_cfg.config_hash_sha256());
    for e in &axis_sweeps {
        seen_hashes.insert(e.config.config_hash_sha256());
    }

    let mut joint_candidates = Vec::new();
    for &m in &top_margins {
        for &t in &top_taus {
            for &b in &top_betas {
                for &(imu, isig) in &top_intls {
                    let mut cfg = stock_cfg.clone();
                    cfg.margin = m;
                    cfg.tau = t;
                    cfg.beta = b;
                    cfg.international_mu = imu;
                    cfg.international_sigma = isig;
                    cfg.limit_sigma = true;
                    let h = cfg.config_hash_sha256();
                    if !seen_hashes.insert(h) {
                        continue;
                    }
                    let m_str = match m {
                        None => "None".to_string(),
                        Some(v) => format!("{v:.1}"),
                    };
                    let label =
                        format!("m={m_str}, tau={t:.4}, beta={b:.3}, intl=({imu:.0},{isig:.1})");
                    joint_candidates.push(eval_os(label, "joint", cfg));
                }
            }
        }
    }
    joint_candidates.sort_by(|a, b| {
        a.validation
            .overall
            .log_loss
            .total_cmp(&b.validation.overall.log_loss)
    });

    // 5. Evaluate Section 9.1.2 decision rule:
    // Candidate must have limit_sigma == true, improve Log-Loss by >= 0.002 on BOTH
    // validation and test, and not degrade overall ECE on validation or test.
    let mut all_valid_candidates: Vec<&OpenSkillSweepEntry> = Vec::new();
    for e in axis_sweeps.iter().chain(joint_candidates.iter()) {
        if e.config.limit_sigma {
            all_valid_candidates.push(e);
        }
    }
    // Sort by validation overall Log-Loss ascending (strictly select on validation, gate on test)
    all_valid_candidates.sort_by(|a, b| {
        a.validation
            .overall
            .log_loss
            .total_cmp(&b.validation.overall.log_loss)
    });

    let best_val_overall = all_valid_candidates.first().copied();
    let best_limit_sigma_false_diagnostic = best_val_overall.map(|best| {
        let mut cfg = best.config.clone();
        cfg.limit_sigma = false;
        eval_os(
            format!("{} [limit_sigma=false diagnostic]", best.label),
            "limit_sigma_diagnostic",
            cfg,
        )
    });

    const MIN_LOG_LOSS_GAIN: f64 = 0.002;
    let stock_val_ll = stock_baseline.validation.overall.log_loss;
    let stock_test_ll = stock_baseline.test.overall.log_loss;
    let stock_val_ece = stock_baseline.validation.overall.ece;
    let stock_test_ece = stock_baseline.test.overall.ece;

    // Strictly select the single best validation candidate first (never peeking at #2/#3 on test),
    // then verify ONLY that candidate against the held-out test gate.
    let val_selected = all_valid_candidates.iter().copied().find(|cand| {
        let val_gain = stock_val_ll - cand.validation.overall.log_loss;
        let val_ece_ok = cand.validation.overall.ece <= stock_val_ece + 1e-9;
        val_gain >= MIN_LOG_LOSS_GAIN && val_ece_ok
    });

    let winner = val_selected.filter(|cand| {
        let test_gain = stock_test_ll - cand.test.overall.log_loss;
        let test_ece_ok = cand.test.overall.ece <= stock_test_ece + 1e-9;
        test_gain >= MIN_LOG_LOSS_GAIN && test_ece_ok
    });

    let decision = if let Some(w) = winner {
        let val_gain = stock_val_ll - w.validation.overall.log_loss;
        let test_gain = stock_test_ll - w.test.overall.log_loss;
        let val_ece_delta = w.validation.overall.ece - stock_val_ece;
        let test_ece_delta = w.test.overall.ece - stock_test_ece;
        TuningDecision {
            adopt_new_config: true,
            selected_label: w.label.clone(),
            selected_config: w.config.clone(),
            val_log_loss_gain_vs_stock: val_gain,
            test_log_loss_gain_vs_stock: test_gain,
            val_ece_delta_vs_stock: val_ece_delta,
            test_ece_delta_vs_stock: test_ece_delta,
            reason: format!(
                "Adopted '{}' because it improves Log-Loss by {:.5} on validation and {:.5} on held-out test (both >= 0.002), without degrading overall ECE (val ΔECE={:+.5}, test ΔECE={:+.5}) while keeping limit_sigma=true.",
                w.label, val_gain, test_gain, val_ece_delta, test_ece_delta
            ),
        }
    } else {
        let best_note = match best_val_overall {
            Some(b) => format!(
                "Best validation candidate '{}' achieved val ΔLogLoss={:+.5}, test ΔLogLoss={:+.5}, val ΔECE={:+.5}, test ΔECE={:+.5}, which does not satisfy all adoption criteria.",
                b.label,
                stock_val_ll - b.validation.overall.log_loss,
                stock_test_ll - b.test.overall.log_loss,
                b.validation.overall.ece - stock_val_ece,
                b.test.overall.ece - stock_test_ece,
            ),
            None => "No alternative candidates evaluated.".to_string(),
        };
        TuningDecision {
            adopt_new_config: false,
            selected_label: stock_baseline.label.clone(),
            selected_config: stock_cfg,
            val_log_loss_gain_vs_stock: 0.0,
            test_log_loss_gain_vs_stock: 0.0,
            val_ece_delta_vs_stock: 0.0,
            test_ece_delta_vs_stock: 0.0,
            reason: format!(
                "Retained stock OpenSkill v5.2.0 defaults per Section 9.1.2 decision rule. {best_note}"
            ),
        }
    };

    TuningSweepReport {
        rating_set,
        warmup_matches,
        val_from,
        val_to,
        test_from,
        test_to,
        total_players: players.len(),
        total_matches: matches.len(),
        elo_baselines,
        stock_baseline,
        pure_wl_baseline,
        axis_sweeps,
        joint_candidates,
        best_limit_sigma_false_diagnostic,
        decision,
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
        let cfg = OpenSkillConfig::stock_v5_2_0();
        let players = vec![player(1, false), player(2, false)];

        let d1 = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2026, 1, 3).unwrap();

        let m1 = match_rec(1, d1, 1, 2, WinnerSide::A, "21-15, 21-15");
        let m2 = match_rec(2, d2, 1, 2, WinnerSide::A, "15-10, 15-12");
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
        assert_eq!(r_d1.pt21_2026.evaluated_matches, 1);
        assert_eq!(r_d1.pt15_2026.evaluated_matches, 0);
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
        assert_eq!(r_without_m3.pt15_2026.evaluated_matches, 1);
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

    #[test]
    fn elo_baseline_and_dual_window_match_single_window_bit_for_bit() {
        let cfg = OpenSkillConfig::stock_v5_2_0();
        let players = vec![player(1, false), player(2, false)];
        let d_val = NaiveDate::from_ymd_opt(2024, 6, 1).unwrap();
        let d_val2 = NaiveDate::from_ymd_opt(2024, 6, 2).unwrap();
        let d_test = NaiveDate::from_ymd_opt(2025, 6, 1).unwrap();
        let matches = vec![
            match_rec(1, d_val, 1, 2, WinnerSide::A, "21-15, 21-15"),
            match_rec(2, d_val2, 1, 2, WinnerSide::A, "21-12, 21-14"),
            match_rec(3, d_test, 1, 2, WinnerSide::B, "21-18, 21-19"),
        ];

        // Elo match 1 at warmup 0: equal 1500 vs 1500 -> p = 0.5 -> log_loss = ln(2)
        let elo_m1 = evaluate_elo_walk_forward(
            &players,
            &matches,
            &[],
            32.0,
            &EvaluateOptions {
                rating_set: RatingSet::Usab,
                warmup_matches: 0,
                eval_from: Some(d_val),
                eval_to: Some(d_val),
            },
        );
        assert_eq!(elo_m1.overall.evaluated_matches, 1);
        assert!((elo_m1.overall.log_loss - 2.0_f64.ln()).abs() < 1e-12);

        // Dual-window sweep must match separate single-window runs bit-for-bit
        let val_from = NaiveDate::from_ymd_opt(2021, 1, 1).unwrap();
        let val_to = NaiveDate::from_ymd_opt(2024, 12, 31).unwrap();
        let test_from = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let sweep = run_tuning_sweep(
            &players,
            &matches,
            &[],
            RatingSet::Usab,
            1,
            val_from,
            val_to,
            test_from,
            None,
        );
        let single_val = evaluate_walk_forward(
            &players,
            &matches,
            &[],
            &cfg,
            &EvaluateOptions {
                rating_set: RatingSet::Usab,
                warmup_matches: 1,
                eval_from: Some(val_from),
                eval_to: Some(val_to),
            },
        );
        let single_test = evaluate_walk_forward(
            &players,
            &matches,
            &[],
            &cfg,
            &EvaluateOptions {
                rating_set: RatingSet::Usab,
                warmup_matches: 1,
                eval_from: Some(test_from),
                eval_to: None,
            },
        );
        assert_eq!(
            sweep.stock_baseline.validation.overall.log_loss.to_bits(),
            single_val.overall.log_loss.to_bits()
        );
        assert_eq!(
            sweep.stock_baseline.test.overall.log_loss.to_bits(),
            single_test.overall.log_loss.to_bits()
        );
    }
}
