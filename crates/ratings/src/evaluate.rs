use crate::margin_rules::signed_margin_and_target;
use crate::openskill::{Rating, apply_inactivity_sigma_growth, predict_win, rate_plackett_luce};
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
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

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

/// Metrics for matches where at least one participant returned after a layoff. The gap is the
/// longest time since any participant's previous rated match in the discipline; the `ge_*`
/// slices are nested.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComebackGapMetrics {
    pub lt_90d: EvalMetrics,
    pub ge_90d: EvalMetrics,
    pub ge_180d: EvalMetrics,
    pub ge_365d: EvalMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitMetrics {
    pub overall: EvalMetrics,
    pub singles: EvalMetrics,
    pub doubles: EvalMetrics,
    pub international: EvalMetrics,
    pub pt15_2026: EvalMetrics,
    pub pt21_2026: EvalMetrics,
    pub comeback_gaps: ComebackGapMetrics,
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
    pub comeback_gaps: ComebackGapMetrics,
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
    pub comeback_gaps: ComebackGapMetrics,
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
    pub val_log_loss_gain_vs_v1: f64,
    pub test_log_loss_gain_vs_v1: f64,
    pub val_ece_delta_vs_v1: f64,
    pub test_ece_delta_vs_v1: f64,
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
    pub v1_baseline: OpenSkillSweepEntry,
    /// The adopted production config, and whether it meets the gates on both windows.
    pub v2_production: OpenSkillSweepEntry,
    pub v2_meets_all_gates: bool,
    pub axis_sweeps: Vec<OpenSkillSweepEntry>,
    pub joint_candidates: Vec<OpenSkillSweepEntry>,
    /// Alternative growth law (`σ` linear in days) applied to the best joint candidate.
    pub linear_growth_diagnostics: Vec<OpenSkillSweepEntry>,
    pub best_limit_sigma_false_diagnostic: Option<OpenSkillSweepEntry>,
    pub decision: TuningDecision,
}

#[derive(Default)]
pub(crate) struct MetricsAccumulator {
    count: usize,
    log_loss_sum: f64,
    brier_sum: f64,
    correct_sum: f64,
    bucket_counts: [usize; 5],
    bucket_pred_sum: [f64; 5],
    bucket_win_sum: [f64; 5],
}

impl MetricsAccumulator {
    pub(crate) fn record(&mut self, p_team_a: f64, team_a_won: bool) {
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

    pub(crate) fn finalize(&self) -> EvalMetrics {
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
pub(crate) struct SplitAccumulators {
    overall: MetricsAccumulator,
    singles: MetricsAccumulator,
    doubles: MetricsAccumulator,
    international: MetricsAccumulator,
    pt15_2026: MetricsAccumulator,
    pt21_2026: MetricsAccumulator,
    gap_lt_90d: MetricsAccumulator,
    gap_ge_90d: MetricsAccumulator,
    gap_ge_180d: MetricsAccumulator,
    gap_ge_365d: MetricsAccumulator,
}

impl SplitAccumulators {
    pub(crate) fn record(&mut self, m: &PreparedMatch, p_a: f64) {
        let a_won = m.winner_side == WinnerSide::A;
        self.overall.record(p_a, a_won);
        match m.discipline {
            Discipline::Singles => self.singles.record(p_a, a_won),
            Discipline::Doubles => self.doubles.record(p_a, a_won),
        }
        if m.has_intl {
            self.international.record(p_a, a_won);
        }
        match m.format_2026 {
            Some(ScoringFormat::Pt15) => self.pt15_2026.record(p_a, a_won),
            Some(ScoringFormat::Pt21) => self.pt21_2026.record(p_a, a_won),
            None => {}
        }
        if let Some(gap) = m.max_gap_days {
            if gap < 90 {
                self.gap_lt_90d.record(p_a, a_won);
            }
            for (min_gap, acc) in [
                (90, &mut self.gap_ge_90d),
                (180, &mut self.gap_ge_180d),
                (365, &mut self.gap_ge_365d),
            ] {
                if gap >= min_gap {
                    acc.record(p_a, a_won);
                }
            }
        }
    }

    pub(crate) fn finalize(&self) -> SplitMetrics {
        SplitMetrics {
            overall: self.overall.finalize(),
            singles: self.singles.finalize(),
            doubles: self.doubles.finalize(),
            international: self.international.finalize(),
            pt15_2026: self.pt15_2026.finalize(),
            pt21_2026: self.pt21_2026.finalize(),
            comeback_gaps: ComebackGapMetrics {
                lt_90d: self.gap_lt_90d.finalize(),
                ge_90d: self.gap_ge_90d.finalize(),
                ge_180d: self.gap_ge_180d.finalize(),
                ge_365d: self.gap_ge_365d.finalize(),
            },
        }
    }
}

pub(crate) struct PreparedMatch {
    pub(crate) played_date: NaiveDate,
    pub(crate) discipline: Discipline,
    pub(crate) team_a_ids: Vec<i64>,
    pub(crate) team_b_ids: Vec<i64>,
    pub(crate) winner_side: WinnerSide,
    pub(crate) scores: Option<[f64; 2]>,
    /// Mean of `(pts_a - pts_b) / max(pts)` over completed games, and the match's point target.
    /// Present exactly when `scores` is. Only used by the Milestone 4 experiment.
    pub(crate) signed_margin: Option<(f64, ScoringFormat)>,
    has_intl: bool,
    format_2026: Option<ScoringFormat>,
    /// Longest time since any participant's previous rated match in this discipline
    /// (`None` when no participant has played before).
    max_gap_days: Option<i64>,
}

pub(crate) fn prepare_rated_matches(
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
    let mut last_played: HashMap<(Discipline, i64), NaiveDate> = HashMap::new();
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

        let max_gap_days = team_a_ids
            .iter()
            .chain(team_b_ids.iter())
            .filter_map(|&pid| last_played.insert((m.discipline, pid), m.played_date))
            .map(|last| (m.played_date - last).num_days())
            .max();

        prepared.push(PreparedMatch {
            played_date: m.played_date,
            discipline: m.discipline,
            team_a_ids,
            team_b_ids,
            winner_side: m.winner_side,
            scores: match_openskill_scores(m),
            signed_margin: signed_margin_and_target(m),
            has_intl,
            format_2026,
            max_gap_days,
        });
    }

    (intl_map, prepared)
}

fn date_in_window(d: NaiveDate, from: Option<NaiveDate>, to: Option<NaiveDate>) -> bool {
    from.is_none_or(|f| d >= f) && to.is_none_or(|t| d <= t)
}

/// How `σ` grows between matches during evaluation.
#[derive(Clone, Copy)]
enum InactivityGrowth {
    /// The production model: variance grows linearly with time, per the config.
    Variance,
    /// Diagnostic alternative: `σ` itself grows by a fixed amount per day.
    LinearSigma { per_day: f64 },
}

impl InactivityGrowth {
    fn apply(
        self,
        rating: Rating,
        prior_sigma: f64,
        last: Option<NaiveDate>,
        date: NaiveDate,
        config: &OpenSkillConfig,
    ) -> Rating {
        match self {
            Self::Variance => {
                apply_inactivity_sigma_growth(rating, prior_sigma, last, date, config)
            }
            Self::LinearSigma { per_day } => {
                let days = last.map_or(0, |l| (date - l).num_days()).max(0) as f64;
                let grown = (rating.sigma + per_day * days).min(prior_sigma);
                Rating::new(rating.mu, grown.max(rating.sigma))
            }
        }
    }
}

fn evaluate_openskill_windows(
    intl_map: &HashMap<i64, bool>,
    prepared: &[PreparedMatch],
    config: &OpenSkillConfig,
    growth: InactivityGrowth,
    warmup_matches: i32,
    windows: &[(Option<NaiveDate>, Option<NaiveDate>)],
) -> Vec<SplitMetrics> {
    let mut accs: Vec<SplitAccumulators> = (0..windows.len())
        .map(|_| SplitAccumulators::default())
        .collect();
    let mut states: HashMap<(Discipline, i64), (Rating, i32, Option<NaiveDate>)> = HashMap::new();

    for m in prepared {
        let mut min_prior = i32::MAX;
        let mut ratings_before = |ids: &[i64]| -> Vec<Rating> {
            ids.iter()
                .map(|&pid| {
                    let is_intl = intl_map.get(&pid).copied().unwrap_or(false);
                    let prior = Rating::prior(is_intl, config);
                    let st = states
                        .entry((m.discipline, pid))
                        .or_insert((prior, 0, None));
                    min_prior = min_prior.min(st.1);
                    growth.apply(st.0, prior.sigma, st.2, m.played_date, config)
                })
                .collect()
        };
        let team_a_ratings = ratings_before(&m.team_a_ids);
        let team_b_ratings = ratings_before(&m.team_b_ids);

        // STRICT PREQUENTIAL EVALUATION: predict BEFORE updating ratings!
        if min_prior >= warmup_matches {
            let any_window = windows
                .iter()
                .any(|&(from, to)| date_in_window(m.played_date, from, to));
            if any_window {
                let probs = predict_win(&[team_a_ratings.clone(), team_b_ratings.clone()], config);
                let p_a = probs[0];
                for (w_idx, &(from, to)) in windows.iter().enumerate() {
                    if date_in_window(m.played_date, from, to) {
                        accs[w_idx].record(m, p_a);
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
            entry.2 = Some(m.played_date);
        }
        for (idx, &pid) in m.team_b_ids.iter().enumerate() {
            let entry = states.get_mut(&(m.discipline, pid)).unwrap();
            entry.0 = updated[1][idx];
            entry.1 += 1;
            entry.2 = Some(m.played_date);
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
                    accs[w_idx].record(m, p_a);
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
        InactivityGrowth::Variance,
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
        comeback_gaps: split.comeback_gaps,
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
        comeback_gaps: split.comeback_gaps,
    }
}

/// Map `f` over `items` on up to half of the available cores, preserving input order.
pub(crate) fn parallel_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let workers = (cores / 2).clamp(1, items.len().max(1));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(idx) else { break };
                    let result = f(item);
                    results.lock().unwrap().push((idx, result));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|&(idx, _)| idx);
    results.into_iter().map(|(_, r)| r).collect()
}

struct SweepSpec {
    label: String,
    axis: &'static str,
    config: OpenSkillConfig,
    growth: InactivityGrowth,
}

impl SweepSpec {
    fn new(label: impl Into<String>, axis: &'static str, config: OpenSkillConfig) -> Self {
        Self {
            label: label.into(),
            axis,
            config,
            growth: InactivityGrowth::Variance,
        }
    }
}

/// One-parameter variations around production v1.0.0, showing each parameter's own effect.
fn single_axis_specs(v1: &OpenSkillConfig) -> Vec<SweepSpec> {
    let mut specs = Vec::new();
    let mut add = |label: String, axis, edit: &dyn Fn(&mut OpenSkillConfig)| {
        let mut cfg = v1.clone();
        edit(&mut cfg);
        specs.push(SweepSpec::new(label, axis, cfg));
    };
    add("margin=None (pure W/L)".into(), "margin", &|c| {
        c.margin = None;
    });
    for v in [1.5, 2.5, 3.5, 5.0] {
        add(format!("margin={v:.1}"), "margin", &|c| c.margin = Some(v));
    }
    for v in [0.0, 0.25, 0.5, 0.75, 1.0] {
        add(format!("tau={v:.2}"), "tau", &|c| c.tau = v);
    }
    for v in [7.0, 8.0, 9.0, 10.0, 11.0] {
        add(format!("beta={v:.1}"), "beta", &|c| c.beta = v);
    }
    for v in [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0] {
        add(
            format!("annual_tau={v:.1}"),
            "sigma_decay_annual_tau",
            &|c| {
                c.sigma_decay_annual_tau = v;
            },
        );
    }
    for v in [(28.0, 7.0), (32.0, 6.0)] {
        add(
            format!("intl=({:.0},{:.1})", v.0, v.1),
            "intl_prior",
            &|c| {
                (c.international_mu, c.international_sigma) = v;
            },
        );
    }
    specs
}

/// Joint grid over `(margin, beta, tau, annual_tau, grace_days, intl_prior)`.
fn joint_grid_specs(v1: &OpenSkillConfig) -> Vec<SweepSpec> {
    let mut specs = Vec::new();
    let v1_intl = (v1.international_mu, v1.international_sigma);
    for margin in [2.5, 3.0, 3.5, 4.0, 5.0] {
        for beta in [6.0, 7.0, 7.5, 8.0, 8.5, 9.0, 10.0] {
            for tau in [0.0, 0.25, 0.5] {
                for annual_tau in [3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0] {
                    for grace in [0, 14, 30, 45, 60, 90] {
                        for (imu, isig) in [v1_intl, (32.0, 6.0)] {
                            let cfg = OpenSkillConfig {
                                margin: Some(margin),
                                beta,
                                tau,
                                sigma_decay_annual_tau: annual_tau,
                                sigma_decay_grace_days: grace,
                                international_mu: imu,
                                international_sigma: isig,
                                limit_sigma: true,
                                ..v1.clone()
                            };
                            let label = format!(
                                "m={margin:.1}, b={beta:.1}, t={tau:.2}, at={annual_tau:.1}, g={grace}, intl=({imu:.0},{isig:.1})"
                            );
                            specs.push(SweepSpec::new(label, "joint", cfg));
                        }
                    }
                }
            }
        }
    }
    specs
}

const MIN_LOG_LOSS_GAIN: f64 = 0.002;

/// Overall Log-Loss gain and ECE change of a candidate relative to a baseline on one window.
#[derive(Clone, Copy)]
struct AdoptionGates {
    log_loss_gain: f64,
    ece_delta: f64,
}

impl AdoptionGates {
    fn compare(base: &SplitMetrics, candidate: &SplitMetrics) -> Self {
        Self {
            log_loss_gain: base.overall.log_loss - candidate.overall.log_loss,
            ece_delta: candidate.overall.ece - base.overall.ece,
        }
    }

    fn pass(self) -> bool {
        self.log_loss_gain >= MIN_LOG_LOSS_GAIN && self.ece_delta <= 1e-9
    }
}

/// Apply the Section 10.2.3 adoption rule. `candidates` must be sorted by validation Log-Loss.
///
/// As in the v1.0.0 study, the single best candidate that meets the gates on validation is
/// selected first, and only that one is then checked against the same gates on the held-out
/// test window. A failure there rejects it without trying the next candidate.
fn decide_adoption(v1: &OpenSkillSweepEntry, candidates: &[OpenSkillSweepEntry]) -> TuningDecision {
    let Some(selected) = candidates.iter().find(|c| {
        c.config.limit_sigma && AdoptionGates::compare(&v1.validation, &c.validation).pass()
    }) else {
        return TuningDecision {
            adopt_new_config: false,
            selected_label: v1.label.clone(),
            selected_config: v1.config.clone(),
            val_log_loss_gain_vs_v1: 0.0,
            test_log_loss_gain_vs_v1: 0.0,
            val_ece_delta_vs_v1: 0.0,
            test_ece_delta_vs_v1: 0.0,
            reason: "No candidate meets the validation gates; v1.0.0 is retained.".to_string(),
        };
    };

    let val = AdoptionGates::compare(&v1.validation, &selected.validation);
    let test = AdoptionGates::compare(&v1.test, &selected.test);
    let adopt = test.pass();
    let winner = if adopt { selected } else { v1 };
    let verdict = if adopt { "Adopted" } else { "Rejected" };
    TuningDecision {
        adopt_new_config: adopt,
        selected_label: winner.label.clone(),
        selected_config: winner.config.clone(),
        val_log_loss_gain_vs_v1: val.log_loss_gain,
        test_log_loss_gain_vs_v1: test.log_loss_gain,
        val_ece_delta_vs_v1: val.ece_delta,
        test_ece_delta_vs_v1: test.ece_delta,
        reason: format!(
            "{verdict} '{}', the best candidate meeting the validation gates. Log-Loss gain over v1.0.0: {:+.5} validation, {:+.5} test (both must be >= {MIN_LOG_LOSS_GAIN}). ECE change: {:+.5} validation, {:+.5} test (neither may increase).",
            selected.label, val.log_loss_gain, test.log_loss_gain, val.ece_delta, test.ece_delta
        ),
    }
}

/// Run the Section 10.2 tuning sweep: Elo, stock OpenSkill and production v1.0.0 baselines,
/// single-axis sweeps around v1.0.0, and a joint grid that adds calendar-time `σ` growth.
/// Candidates are ranked on the validation window only.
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

    let eval_os = |spec: &SweepSpec| -> OpenSkillSweepEntry {
        let mut res = evaluate_openskill_windows(
            &intl_map,
            &prepared,
            &spec.config,
            spec.growth,
            warmup_matches,
            &windows,
        );
        let test = res.pop().unwrap();
        let validation = res.pop().unwrap();
        OpenSkillSweepEntry {
            label: spec.label.clone(),
            axis: spec.axis.to_string(),
            config: spec.config.clone(),
            validation,
            test,
        }
    };

    let elo_baselines = parallel_map(&[16.0, 24.0, 32.0, 40.0], |&k| {
        let mut res = evaluate_elo_windows(&prepared, k, 1500.0, warmup_matches, &windows);
        let test = res.pop().unwrap();
        let validation = res.pop().unwrap();
        EloSweepEntry {
            label: format!("Elo (K={k:.0})"),
            k_factor: k,
            validation,
            test,
        }
    });

    let v1_cfg = OpenSkillConfig::production_v1_0_0();
    let stock_baseline = eval_os(&SweepSpec::new(
        "Stock OpenSkill v5.2.0",
        "baseline",
        OpenSkillConfig::stock_v5_2_0(),
    ));
    let v1_baseline = eval_os(&SweepSpec::new(
        "Production v1.0.0",
        "baseline",
        v1_cfg.clone(),
    ));

    let v2_production = eval_os(&SweepSpec::new(
        "Production v2.0.0",
        "production",
        OpenSkillConfig::production_v2_0_0(),
    ));
    let v2_meets_all_gates = v2_production.config.limit_sigma
        && AdoptionGates::compare(&v1_baseline.validation, &v2_production.validation).pass()
        && AdoptionGates::compare(&v1_baseline.test, &v2_production.test).pass();

    let axis_sweeps = parallel_map(&single_axis_specs(&v1_cfg), eval_os);
    let mut joint_candidates = parallel_map(&joint_grid_specs(&v1_cfg), eval_os);
    joint_candidates.sort_by(|a, b| {
        a.validation
            .overall
            .log_loss
            .total_cmp(&b.validation.overall.log_loss)
    });

    let decision = decide_adoption(&v1_baseline, &joint_candidates);

    let best = joint_candidates.first();
    let linear_specs: Vec<SweepSpec> = best
        .into_iter()
        .flat_map(|b| {
            [0.001, 0.002, 0.004, 0.006, 0.008, 0.012].map(|per_day| SweepSpec {
                label: format!("sigma += {per_day:.3}/day on best joint"),
                axis: "linear_growth",
                config: b.config.clone(),
                growth: InactivityGrowth::LinearSigma { per_day },
            })
        })
        .collect();
    let linear_growth_diagnostics = parallel_map(&linear_specs, eval_os);
    let best_limit_sigma_false_diagnostic = best.map(|b| {
        let cfg = OpenSkillConfig {
            limit_sigma: false,
            ..b.config.clone()
        };
        eval_os(&SweepSpec::new(
            format!("{} [limit_sigma=false]", b.label),
            "limit_sigma_diagnostic",
            cfg,
        ))
    });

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
        v1_baseline,
        v2_production,
        v2_meets_all_gates,
        axis_sweeps,
        joint_candidates,
        linear_growth_diagnostics,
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
