//! Milestone 4 experiment (`docs/SPEC.md` Section 11): rating rules that move `μ` by how far the
//! actual margin differs from an expected one, and rules that give repeat opponents less weight.
//!
//! Nothing here is used by the site. Production ratings come from `replay.rs`.
//!
//! The sweep only ever sees matches up to the end of validation. Test matches are replayed once
//! per rule, for its selected config, and only when asked for.

use crate::evaluate::{
    EvalMetrics, MetricsAccumulator, PreparedMatch, SplitAccumulators, SplitMetrics, parallel_map,
    prepare_rated_matches,
};
use crate::openskill::{Rating, apply_inactivity_sigma_growth, phi_major, rate_plackett_luce};
use chrono::{Datelike, NaiveDate};
use domain::{
    Discipline, MatchOverride, MatchRecord, MatchStatus, OpenSkillConfig, Player, RatingSet,
    ScoringFormat, WinnerSide, parse_score,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

mod locked;
mod round2;
mod round3;
pub use locked::*;
pub use round2::*;
pub use round3::*;

const MIN_VARIANCE: f64 = 0.005;
const MIN_SLOPE: f64 = 1e-4;
/// A format with fewer validation matches uses its discipline's 21-point curve.
const MIN_CURVE_MATCHES: usize = 500;
const BOOTSTRAP_SAMPLES: usize = 2000;
/// Constants of the display-only limit, `w = 5 / (k + 4)`.
const DISPLAY_WEIGHT: RepeatWeight = RepeatWeight { num: 5.0, den: 4.0 };

/// Side A's mean signed game margin (not clamped) and the match's point target, for completed
/// matches with game scores. Mixed and unclear targets count as 21.
pub(crate) fn signed_margin_and_target(m: &MatchRecord) -> Option<(f64, ScoringFormat)> {
    if m.status != MatchStatus::Completed {
        return None;
    }
    let parsed = parse_score(m.raw_score.as_deref()?).ok()?;
    let games = parsed.completed_games()?;
    let (mut sum, mut count) = (0.0, 0usize);
    let (mut any_15, mut any_21) = (false, false);
    for g in games {
        let hi = g.winner_pts.max(g.loser_pts);
        let lo = g.winner_pts.min(g.loser_pts);
        if hi > 0 {
            sum += (f64::from(g.winner_pts) - f64::from(g.loser_pts)) / f64::from(hi);
            count += 1;
        }
        // 21-19 can end a game to either target, so it decides nothing.
        any_15 |= (15..=20).contains(&hi) || (hi == 21 && lo == 20);
        any_21 |= hi > 21 || (hi == 21 && lo < 19);
    }
    let from_winner = if count == 0 { 0.0 } else { sum / count as f64 };
    let margin_a = match m.winner_side {
        WinnerSide::A => from_winner,
        WinnerSide::B => -from_winner,
    };
    let target = if any_15 && !any_21 {
        ScoringFormat::Pt15
    } else {
        ScoringFormat::Pt21
    };
    Some((margin_a, target))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarginRule {
    /// Today's rule.
    A,
    /// Expected margin from the pair's earlier matches.
    B,
    /// Expected margin from the two current ratings.
    C,
    /// A mix of B and C that leans on the pair's history as it grows.
    D,
    /// Rule A with less weight for repeat opponents.
    E,
    /// Rule E applied to `μ` only.
    EMuOnly,
}

impl MarginRule {
    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::E => "E",
            Self::EMuOnly => "E'",
        }
    }

    fn uses_expected_margin(self) -> bool {
        matches!(self, Self::B | Self::C | Self::D)
    }
}

/// `w(k) = min(1, num / (k + den))` for the pair's `k`-th match.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RepeatWeight {
    pub num: f64,
    pub den: f64,
}

impl RepeatWeight {
    fn at(self, k: usize) -> f64 {
        (self.num / (k as f64 + self.den)).min(1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeanForm {
    /// `a · tanh(b·z)`
    Tanh,
    /// `a · (2Φ(b·z) − 1)`
    Erf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VarianceForm {
    /// `v0 + v1·z²`
    Quadratic,
    /// `v0`
    Constant,
    /// Round 2: `v0 + v1·(E/a)²`, which stays between `v0` and `v0 + v1`.
    Saturating,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CurveForm {
    pub mean: MeanForm,
    pub variance: VarianceForm,
}

/// Expected margin and its variance as a function of `z = (M_A − M_B) / c`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MarginCurve {
    pub form: CurveForm,
    pub a: f64,
    pub b: f64,
    pub v0: f64,
    pub v1: f64,
    /// Validation matches behind the fit.
    pub matches: usize,
}

impl MarginCurve {
    fn shape(form: MeanForm, x: f64) -> f64 {
        match form {
            MeanForm::Tanh => x.tanh(),
            MeanForm::Erf => 2.0 * phi_major(x) - 1.0,
        }
    }

    pub fn expected(&self, z: f64) -> f64 {
        self.a * Self::shape(self.form.mean, self.b * z)
    }

    pub fn slope(&self, z: f64) -> f64 {
        let x = self.b * z;
        let d = match self.form.mean {
            MeanForm::Tanh => 1.0 - x.tanh().powi(2),
            MeanForm::Erf => 2.0 * (-0.5 * x * x).exp() / (2.0 * std::f64::consts::PI).sqrt(),
        };
        (self.a * self.b * d).max(MIN_SLOPE)
    }

    pub fn variance(&self, z: f64) -> f64 {
        let x = match self.form.variance {
            VarianceForm::Saturating => Self::shape(self.form.mean, self.b * z).powi(2),
            _ => z * z,
        };
        (self.v0 + self.v1 * x).max(MIN_VARIANCE)
    }

    /// Least-squares fit of the mean, then of the squared residuals.
    fn fit(samples: &[(f64, f64)], form: CurveForm, fixed: Option<(f64, f64)>) -> Self {
        // For a given `b` the best `a` has a closed form, so only `b` needs a search.
        let best_a = |b: f64| {
            let (mut tm, mut tt) = (0.0, 0.0);
            for &(z, m) in samples {
                let t = Self::shape(form.mean, b * z);
                tm += t * m;
                tt += t * t;
            }
            if tt > 0.0 { tm / tt } else { 0.0 }
        };
        let b = fixed.map(|f| f.1).unwrap_or_else(|| {
            minimize(0.02, 5.0, |b| {
                let a = best_a(b);
                samples
                    .iter()
                    .map(|&(z, m)| (m - a * Self::shape(form.mean, b * z)).powi(2))
                    .sum()
            })
        });
        let a = fixed.map_or_else(|| best_a(b), |f| f.0);

        let n = samples.len().max(1) as f64;
        let points: Vec<(f64, f64)> = samples
            .iter()
            .map(|&(z, m)| {
                let t = Self::shape(form.mean, b * z);
                let x = match form.variance {
                    VarianceForm::Saturating => t * t,
                    _ => z * z,
                };
                (x, (m - a * t).powi(2))
            })
            .collect();
        let mean_x = points.iter().map(|p| p.0).sum::<f64>() / n;
        let mean_y = points.iter().map(|p| p.1).sum::<f64>() / n;
        let v1 = match form.variance {
            VarianceForm::Constant => 0.0,
            VarianceForm::Quadratic | VarianceForm::Saturating => {
                let sxx: f64 = points.iter().map(|p| (p.0 - mean_x).powi(2)).sum();
                let sxy: f64 = points.iter().map(|p| (p.0 - mean_x) * (p.1 - mean_y)).sum();
                if sxx > 0.0 { sxy / sxx } else { 0.0 }
            }
        };
        Self {
            form,
            a,
            b,
            v0: mean_y - v1 * mean_x,
            v1,
            matches: samples.len(),
        }
    }
}

/// One curve per discipline and point target.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarginCurves {
    pub singles_15: MarginCurve,
    pub singles_21: MarginCurve,
    pub doubles_15: MarginCurve,
    pub doubles_21: MarginCurve,
}

impl MarginCurves {
    fn get(&self, discipline: Discipline, target: ScoringFormat) -> &MarginCurve {
        match (discipline, target) {
            (Discipline::Singles, ScoringFormat::Pt15) => &self.singles_15,
            (Discipline::Singles, ScoringFormat::Pt21) => &self.singles_21,
            (Discipline::Doubles, ScoringFormat::Pt15) => &self.doubles_15,
            (Discipline::Doubles, ScoringFormat::Pt21) => &self.doubles_21,
        }
    }

    /// Fit from scored predictions, with `z` computed for `beta`.
    fn fit(data: &Dataset, scored: &[Scored], beta: f64, form: CurveForm) -> Self {
        Self::fit_with(data, scored, beta, form, [None; 2])
    }

    /// As `fit`, optionally holding `(a, b)` for singles and doubles.
    fn fit_with(
        data: &Dataset,
        scored: &[Scored],
        beta: f64,
        form: CurveForm,
        held: [Option<(f64, f64)>; 2],
    ) -> Self {
        let fit_one = |discipline, target| {
            let samples: Vec<(f64, f64)> = scored
                .iter()
                .filter_map(|s| {
                    let m = &data.matches[s.idx].prepared;
                    let (margin, t) = m.signed_margin?;
                    (m.discipline == discipline && t == target).then(|| (s.z(beta), margin))
                })
                .collect();
            let fixed = held[usize::from(discipline == Discipline::Doubles)];
            MarginCurve::fit(&samples, form, fixed)
        };
        let with_fallback = |c15: MarginCurve, c21: MarginCurve| {
            if c15.matches < MIN_CURVE_MATCHES {
                MarginCurve {
                    matches: c15.matches,
                    ..c21
                }
            } else {
                c15
            }
        };
        let singles_21 = fit_one(Discipline::Singles, ScoringFormat::Pt21);
        let doubles_21 = fit_one(Discipline::Doubles, ScoringFormat::Pt21);
        Self {
            singles_15: with_fallback(
                fit_one(Discipline::Singles, ScoringFormat::Pt15),
                singles_21,
            ),
            singles_21,
            doubles_15: with_fallback(
                fit_one(Discipline::Doubles, ScoringFormat::Pt15),
                doubles_21,
            ),
            doubles_21,
        }
    }
}

/// Golden-section search for the minimum of a single-valley function.
fn minimize(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> f64 {
    let r = (5.0_f64.sqrt() - 1.0) / 2.0;
    let (mut x1, mut x2) = (hi - r * (hi - lo), lo + r * (hi - lo));
    let (mut f1, mut f2) = (f(x1), f(x2));
    while hi - lo > 1e-5 {
        if f1 <= f2 {
            (hi, x2, f2) = (x2, x1, f1);
            x1 = hi - r * (hi - lo);
            f1 = f(x1);
        } else {
            (lo, x1, f1) = (x1, x2, f2);
            x2 = lo + r * (hi - lo);
            f2 = f(x2);
        }
    }
    (lo + hi) / 2.0
}

/// Everything that defines one candidate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarginRuleConfig {
    pub rule: MarginRule,
    /// Rating engine settings. Only `beta` and `margin` are swept.
    pub base: OpenSkillConfig,
    /// Step size of the margin update (B, C, D).
    pub lambda: f64,
    /// Shrink `σ` by the margin update's own information instead of Plackett-Luce's.
    pub margin_sigma: bool,
    /// Fit the curves again from the rule's own ratings, then replay with those.
    pub refit: bool,
    pub form: CurveForm,
    /// Earlier matches at which D trusts the pair's history and the ratings equally.
    pub history_half: f64,
    /// Weight of repeat matches (E, E').
    pub weight: RepeatWeight,
    /// Count only the pair's matches of the last this many days; `None` counts all.
    pub pair_window_days: Option<i64>,
    /// Fit `γ` in `p = Φ(γ·z)` on validation. Otherwise `γ = 1`, as in production.
    pub fit_gamma: bool,
    /// Round 2: `σ² += tau²` before each match, capped at the starting `σ`. Unlike `base.tau`,
    /// the prediction sees it too.
    pub tau: f64,
    /// Round 2: a different `λ` for doubles.
    pub lambda_doubles: Option<f64>,
    /// Round 2: fit `γ` for singles and doubles separately.
    pub split_gamma: bool,
    /// Round 2: hold the curves' `a` and use this `b` for singles and doubles. Only `V` is fitted,
    /// again and again until it matches the ratings it produces.
    pub slope: Option<[f64; 2]>,
    /// Round 2: apply only this share of the `σ²` reduction at the pair's k-th match.
    pub sigma_weight: Option<RepeatWeight>,
}

impl MarginRuleConfig {
    /// The rule with the constants written in the spec.
    pub fn spec_default(rule: MarginRule) -> Self {
        Self {
            rule,
            base: OpenSkillConfig::production_v2_0_0(),
            lambda: 1.0,
            margin_sigma: false,
            refit: false,
            form: CurveForm {
                mean: MeanForm::Tanh,
                variance: VarianceForm::Quadratic,
            },
            history_half: 10.0,
            weight: RepeatWeight { num: 5.0, den: 4.0 },
            pair_window_days: None,
            fit_gamma: rule.uses_expected_margin(),
            tau: 0.0,
            lambda_doubles: None,
            split_gamma: false,
            slope: None,
            sigma_weight: None,
        }
    }

    fn lambda_for(&self, discipline: Discipline) -> f64 {
        match (discipline, self.lambda_doubles) {
            (Discipline::Doubles, Some(l)) => l,
            _ => self.lambda,
        }
    }

    pub fn label(&self) -> String {
        let mut s = format!("{} beta={}", self.rule.label(), self.base.beta);
        match self.rule {
            MarginRule::A => s += &format!(" margin={:?}", self.base.margin),
            MarginRule::E | MarginRule::EMuOnly => {
                s += &format!(" w={}/(k+{})", self.weight.num, self.weight.den);
            }
            _ => {
                s += &format!(
                    " lambda={} sigma={} curve={} {:?}/{:?}",
                    self.lambda,
                    if self.margin_sigma { "margin" } else { "PL" },
                    if self.refit { "refit" } else { "from-A" },
                    self.form.mean,
                    self.form.variance
                );
                if self.rule == MarginRule::D {
                    s += &format!(" half={}", self.history_half);
                }
            }
        }
        if let Some(d) = self.pair_window_days {
            s += &format!(" pair-window={d}d");
        }
        s
    }
}

struct ExperimentMatch {
    prepared: PreparedMatch,
    a: Vec<usize>,
    b: Vec<usize>,
    pair: usize,
    /// Whether side A is the pair key's first team.
    a_first: bool,
}

/// Rated matches in replay order, with players and pairs as dense indices per discipline.
struct Dataset {
    matches: Vec<ExperimentMatch>,
    is_intl: Vec<bool>,
    pairs: usize,
}

type PairKey = (Discipline, Vec<i64>, Vec<i64>);

impl Dataset {
    fn new(intl: &HashMap<i64, bool>, prepared: Vec<PreparedMatch>) -> Self {
        let mut players: HashMap<(Discipline, i64), usize> = HashMap::new();
        let mut pairs: HashMap<PairKey, usize> = HashMap::new();
        let mut is_intl = Vec::new();
        let matches = prepared
            .into_iter()
            .map(|p| {
                let mut slots = |ids: &[i64]| -> Vec<usize> {
                    ids.iter()
                        .map(|&pid| {
                            *players.entry((p.discipline, pid)).or_insert_with(|| {
                                is_intl.push(intl.get(&pid).copied().unwrap_or(false));
                                is_intl.len() - 1
                            })
                        })
                        .collect()
                };
                let a = slots(&p.team_a_ids);
                let b = slots(&p.team_b_ids);
                let (mut ka, mut kb) = (p.team_a_ids.clone(), p.team_b_ids.clone());
                ka.sort_unstable();
                kb.sort_unstable();
                let a_first = ka <= kb;
                let key = if a_first {
                    (p.discipline, ka, kb)
                } else {
                    (p.discipline, kb, ka)
                };
                let next = pairs.len();
                let pair = *pairs.entry(key).or_insert(next);
                ExperimentMatch {
                    prepared: p,
                    a,
                    b,
                    pair,
                    a_first,
                }
            })
            .collect();
        Self {
            matches,
            is_intl,
            pairs: pairs.len(),
        }
    }
}

/// A prediction made before its match was rated.
#[derive(Debug, Clone, Copy)]
struct Scored {
    idx: usize,
    /// 0 for singles, 1 for doubles.
    discipline: usize,
    /// `M_A − M_B`
    mu_gap: f64,
    /// `S_A + S_B`
    variance: f64,
    /// The same two values with every player's rating as it stood before this match day.
    day_mu_gap: f64,
    day_variance: f64,
    /// Which meeting of this pair it is, over all time.
    k: usize,
    /// Winners whose shown rating fell, without and with the display-only limit.
    fell: usize,
    fell_limited: usize,
    /// How far each winner's shown rating fell; 0 if it did not.
    drops: [f64; 2],
    /// Mean of (shown rating with the limit − without) over the match's players, before the match.
    limit_gap: f64,
}

impl Scored {
    fn z(&self, beta: f64) -> f64 {
        self.mu_gap / (2.0 * beta * beta + self.variance).sqrt()
    }

    fn day_z(&self, beta: f64) -> f64 {
        self.day_mu_gap / (2.0 * beta * beta + self.day_variance).sqrt()
    }
}

#[derive(Clone, Copy)]
struct PlayerState {
    rating: Rating,
    /// `σ` used for the shown rating under the display-only limit.
    shown_sigma: f64,
    played: i32,
    last: Option<NaiveDate>,
    /// Pre-match rating at the player's first match of the day `last`.
    day_start: Rating,
}

/// The margin update of Section 11.2. `error` is the actual margin minus the expected one.
fn margin_update(
    teams: [&[Rating]; 2],
    sigma_after: &[Vec<Rating>],
    error: f64,
    z: f64,
    c: f64,
    (curve, lambda): (&MarginCurve, f64),
    cfg: &MarginRuleConfig,
) -> Vec<Vec<Rating>> {
    let variance: f64 = teams
        .iter()
        .flat_map(|t| t.iter())
        .map(|r| r.sigma.powi(2))
        .sum();
    let s = curve.slope(z) / c;
    let d = s * s * variance + curve.variance(z);
    [1.0, -1.0]
        .iter()
        .enumerate()
        .map(|(side, sign)| {
            teams[side]
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let var = r.sigma.powi(2);
                    let sigma = if cfg.margin_sigma {
                        r.sigma * (1.0 - var * s * s / d).max(cfg.base.kappa).sqrt()
                    } else {
                        sigma_after[side][i].sigma
                    };
                    Rating::new(r.mu + sign * lambda * var * s / d * error, sigma)
                })
                .collect()
        })
        .collect()
}

/// Replay `matches[..until]` and return the predictions for matches where everyone has at least
/// `warmup` earlier ones, dated `from` or later.
fn replay(
    data: &Dataset,
    cfg: &MarginRuleConfig,
    curves: Option<&MarginCurves>,
    warmup: i32,
    until: usize,
) -> Vec<Scored> {
    replay_with_states(data, cfg, curves, warmup, until).0
}

/// [`replay`], also returning every player's state after the last match.
fn replay_with_states(
    data: &Dataset,
    cfg: &MarginRuleConfig,
    curves: Option<&MarginCurves>,
    warmup: i32,
    until: usize,
) -> (Vec<Scored>, Vec<PlayerState>) {
    let base = &cfg.base;
    let mut states: Vec<PlayerState> = data
        .is_intl
        .iter()
        .map(|&intl| {
            let rating = Rating::prior(intl, base);
            PlayerState {
                rating,
                shown_sigma: rating.sigma,
                played: 0,
                last: None,
                day_start: rating,
            }
        })
        .collect();
    // Per pair: date and margin (from the key's first team) of each earlier rated match.
    let mut history: Vec<Vec<(NaiveDate, Option<f64>)>> = vec![Vec::new(); data.pairs];
    let mut out = Vec::with_capacity(until);

    for (idx, m) in data.matches[..until].iter().enumerate() {
        let date = m.prepared.played_date;
        // Per player: the rating to use, and `σ` for the shown rating with the display-only limit
        // and without `tau`.
        let before = |slots: &[usize]| -> Vec<(Rating, f64, f64)> {
            slots
                .iter()
                .map(|&slot| {
                    let st = &states[slot];
                    let prior = Rating::prior(data.is_intl[slot], base).sigma;
                    let grow = |r| apply_inactivity_sigma_growth(r, prior, st.last, date, base);
                    let shown = grow(Rating::new(st.rating.mu, st.shown_sigma));
                    let grown = grow(st.rating);
                    let sigma = if cfg.tau > 0.0 {
                        (grown.sigma.powi(2) + cfg.tau.powi(2))
                            .sqrt()
                            .min(prior)
                            .max(grown.sigma)
                    } else {
                        grown.sigma
                    };
                    (Rating::new(grown.mu, sigma), shown.sigma, grown.sigma)
                })
                .collect()
        };
        let (full_a, full_b) = (before(&m.a), before(&m.b));
        let team_a: Vec<Rating> = full_a.iter().map(|x| x.0).collect();
        let team_b: Vec<Rating> = full_b.iter().map(|x| x.0).collect();
        let min_played = m.a.iter().chain(&m.b).map(|&s| states[s].played).min();

        let sum = |t: &[Rating]| -> (f64, f64) {
            (
                t.iter().map(|r| r.mu).sum(),
                t.iter().map(|r| r.sigma.powi(2)).sum(),
            )
        };
        let ((mu_a, var_a), (mu_b, var_b)) = (sum(&team_a), sum(&team_b));
        let day_start = |slots: &[usize], now: &[Rating]| -> Vec<Rating> {
            slots
                .iter()
                .zip(now)
                .map(|(&slot, &r)| {
                    let st = &states[slot];
                    if st.last == Some(date) {
                        st.day_start
                    } else {
                        r
                    }
                })
                .collect()
        };
        let (day_a, day_b) = (day_start(&m.a, &team_a), day_start(&m.b, &team_b));
        let ((day_mu_a, day_var_a), (day_mu_b, day_var_b)) = (sum(&day_a), sum(&day_b));
        let mut scored = Scored {
            idx,
            discipline: usize::from(m.prepared.discipline == Discipline::Doubles),
            drops: [0.0; 2],
            mu_gap: mu_a - mu_b,
            variance: var_a + var_b,
            day_mu_gap: day_mu_a - day_mu_b,
            day_variance: day_var_a + day_var_b,
            k: history[m.pair].len() + 1,
            fell: 0,
            fell_limited: 0,
            limit_gap: 0.0,
        };

        let counted: Vec<Option<f64>> = history[m.pair]
            .iter()
            .filter(|(d, _)| {
                cfg.pair_window_days
                    .is_none_or(|days| (date - *d).num_days() <= days)
            })
            .map(|(_, margin)| *margin)
            .collect();
        let k = counted.len() + 1;
        let orient = if m.a_first { 1.0 } else { -1.0 };
        let past: Vec<f64> = counted.into_iter().flatten().collect();
        let history_mean =
            (!past.is_empty()).then(|| orient * past.iter().sum::<f64>() / past.len() as f64);

        let ranks = match m.prepared.winner_side {
            WinnerSide::A => [1usize, 2],
            WinnerSide::B => [2usize, 1],
        };
        let margin_only = cfg.rule == MarginRule::C
            && cfg.margin_sigma
            && curves.is_some()
            && m.prepared.signed_margin.is_some();
        let standard = if margin_only {
            Vec::new()
        } else {
            rate_plackett_luce(
                &[team_a.clone(), team_b.clone()],
                &ranks,
                m.prepared.scores.as_ref().map(|s| s.as_slice()),
                base,
            )
        };

        let c = (2.0 * base.beta * base.beta + scored.variance).sqrt();
        let z = scored.mu_gap / c;
        let mut updated = match (cfg.rule, m.prepared.signed_margin, curves) {
            (MarginRule::B | MarginRule::C | MarginRule::D, Some((margin, target)), Some(cs)) => {
                let curve = cs.get(m.prepared.discipline, target);
                let from_ratings = curve.expected(z);
                let expected = match (cfg.rule, history_mean) {
                    (MarginRule::C, _) | (MarginRule::D, None) => Some(from_ratings),
                    (MarginRule::D, Some(h)) => {
                        let n = (k - 1) as f64;
                        let share = n / (n + cfg.history_half);
                        Some(share * h + (1.0 - share) * from_ratings)
                    }
                    (_, h) => h,
                };
                match expected {
                    Some(e) => {
                        let step = (curve, cfg.lambda_for(m.prepared.discipline));
                        margin_update([&team_a, &team_b], &standard, margin - e, z, c, step, cfg)
                    }
                    None => standard,
                }
            }
            (MarginRule::E | MarginRule::EMuOnly, _, _) => {
                let w = cfg.weight.at(k);
                [&team_a, &team_b]
                    .iter()
                    .zip(&standard)
                    .map(|(old, new)| {
                        old.iter()
                            .zip(new)
                            .map(|(o, n)| {
                                let (vo, vn) = (o.sigma.powi(2), n.sigma.powi(2));
                                let sigma = if cfg.rule == MarginRule::E {
                                    (vo + w * (vn - vo)).sqrt()
                                } else {
                                    n.sigma
                                };
                                Rating::new(o.mu + w * (n.mu - o.mu), sigma)
                            })
                            .collect()
                    })
                    .collect()
            }
            _ => standard,
        };
        if let Some(weight) = cfg.sigma_weight {
            let w = weight.at(k);
            for (old, new) in [&team_a, &team_b].into_iter().zip(&mut updated) {
                for (o, n) in old.iter().zip(new) {
                    let (vo, vn) = (o.sigma.powi(2), n.sigma.powi(2));
                    n.sigma = (vo + w * (vn - vo)).sqrt();
                }
            }
        }

        let shown = |mu: f64, sigma: f64| {
            base.ordinal_target + base.ordinal_alpha * (mu - base.ordinal_z * sigma)
        };
        let w_display = DISPLAY_WEIGHT.at(scored.k);
        let players = (m.a.len() + m.b.len()) as f64;
        let sides = [(&m.a, &full_a, &day_a), (&m.b, &full_b, &day_b)];
        for (side, (slots, full, day)) in sides.into_iter().enumerate() {
            let won = ranks[side] == 1;
            for (i, &slot) in slots.iter().enumerate() {
                let (old, old_shown, old_sigma) = full[i];
                let new = updated[side][i];
                let limited = (old_shown.powi(2)
                    + w_display * (new.sigma.powi(2) - old.sigma.powi(2)))
                .max(new.sigma.powi(2))
                .sqrt();
                if won {
                    let drop = |before: f64, after: f64| usize::from(after < before - 1e-9);
                    let (was, is) = (shown(old.mu, old_sigma), shown(new.mu, new.sigma));
                    scored.fell += drop(was, is);
                    if drop(was, is) > 0 {
                        scored.drops[i] = was - is;
                    }
                    scored.fell_limited += drop(shown(old.mu, old_shown), shown(new.mu, limited));
                }
                scored.limit_gap += (shown(old.mu, old_shown) - shown(old.mu, old.sigma)) / players;
                let st = &mut states[slot];
                st.rating = new;
                st.shown_sigma = limited;
                st.played += 1;
                st.last = Some(date);
                st.day_start = day[i];
            }
        }
        history[m.pair].push((date, m.prepared.signed_margin.map(|(x, _)| orient * x)));

        if min_played.unwrap_or(0) >= warmup {
            out.push(scored);
        }
    }
    (out, states)
}

fn log_loss(p: f64, a_won: bool) -> f64 {
    let p = p.clamp(1e-12, 1.0 - 1e-12);
    -(if a_won { p } else { 1.0 - p }).ln()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfidenceInterval {
    pub mean: f64,
    pub low: f64,
    pub high: f64,
}

/// Results of one rule on one split. Gains are positive when the rule beats rule A.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarginRuleSplit {
    pub metrics: SplitMetrics,
    pub repeat_share: f64,
    pub repeat: EvalMetrics,
    pub repeat_log_loss_gain: f64,
    /// Mean `|m − E(z)|`, with the curve fitted on validation from this rule's own ratings.
    pub margin_error: f64,
    pub log_loss_gain: f64,
    /// 95% paired bootstrap intervals for the gain.
    pub gain_by_match: ConfidenceInterval,
    pub gain_by_day: ConfidenceInterval,
    /// Leak check: both rules predicting every match from ratings as of the start of its day, so
    /// the order of same-day matches cannot matter.
    pub day_start_log_loss: f64,
    pub day_start_log_loss_gain: f64,
    /// Share of winning players whose shown rating fell, without and with the display-only limit.
    pub winner_fell_share: f64,
    pub winner_fell_share_limited: f64,
    /// Mean change in the shown rating from the display-only limit.
    pub display_limit_mean_change: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepRow {
    pub label: String,
    pub config: MarginRuleConfig,
    pub gamma: f64,
    pub val_log_loss: f64,
    pub val_ece: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarginRuleResult {
    pub name: String,
    pub candidates: usize,
    /// Best candidates by validation Log-Loss, whether or not they meet the ECE gate.
    pub top: Vec<SweepRow>,
    pub spec_default: SweepRow,
    pub selected: SweepRow,
    pub meets_validation_ece_gate: bool,
    /// Curves the selected config uses for its updates (B, C, D).
    pub curves: Option<MarginCurves>,
    /// B, C and D: the best config that keeps Plackett-Luce's `σ`, and its curves. Validation only.
    pub best_with_standard_sigma: Option<(SweepRow, MarginCurves)>,
    pub validation: MarginRuleSplit,
    /// Only filled when the test split was asked for.
    pub test: Option<MarginRuleSplit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarginRuleReport {
    pub players: usize,
    pub matches: usize,
    pub rated_matches: usize,
    pub rules: Vec<MarginRuleResult>,
    /// Best configs when `beta`, `λ` and `margin` may leave the ranges in the spec. Validation
    /// only, and never selected: they show whether the grid's edges matter.
    pub beyond_grid: Vec<SweepRow>,
}

#[derive(Debug, Clone)]
pub struct MarginRuleOptions {
    pub rating_set: RatingSet,
    pub warmup_matches: i32,
    pub val_from: NaiveDate,
    pub val_to: NaiveDate,
    pub test_from: NaiveDate,
    /// Score each rule's selected config on the test split.
    pub score_test: bool,
}

struct Experiment {
    data: Dataset,
    warmup: i32,
    val_from: NaiveDate,
    test_from: NaiveDate,
    /// Matches up to here are all the sweep can see.
    val_end: usize,
    /// Validation predictions of production's rule A, the source of the first curve fit.
    production_val: Vec<Scored>,
}

/// A candidate after fitting on validation.
struct Fitted {
    config: MarginRuleConfig,
    curves: Option<MarginCurves>,
    /// For singles and doubles; equal unless `split_gamma` is set.
    gamma: [f64; 2],
    val: Vec<Scored>,
}

impl Experiment {
    fn replay_val(&self, cfg: &MarginRuleConfig, curves: Option<&MarginCurves>) -> Vec<Scored> {
        let mut scored = replay(&self.data, cfg, curves, self.warmup, self.val_end);
        scored.retain(|s| self.data.matches[s.idx].prepared.played_date >= self.val_from);
        scored
    }

    fn a_won(&self, s: &Scored) -> bool {
        self.data.matches[s.idx].prepared.winner_side == WinnerSide::A
    }

    fn fit(&self, config: &MarginRuleConfig) -> Fitted {
        self.fit_from(config, None, CURVE_TOLERANCE)
    }

    /// `start` and `tolerance` only matter with `slope`.
    fn fit_from(
        &self,
        config: &MarginRuleConfig,
        start: Option<&MarginCurves>,
        tolerance: f64,
    ) -> Fitted {
        let beta = config.base.beta;
        let mut curves = config
            .rule
            .uses_expected_margin()
            .then(|| MarginCurves::fit(&self.data, &self.production_val, beta, config.form));
        let mut val = if config.slope.is_some() {
            Vec::new()
        } else {
            self.replay_val(config, curves.as_ref())
        };
        if config.slope.is_some() {
            (curves, val) = self.settle(config, start.cloned().or(curves), tolerance);
        } else if config.refit && curves.is_some() {
            curves = Some(MarginCurves::fit(&self.data, &val, beta, config.form));
            val = self.replay_val(config, curves.as_ref());
        }
        let fit_gamma = |include: &dyn Fn(&Scored) -> bool| {
            let samples: Vec<(f64, bool)> = val
                .iter()
                .filter(|s| include(s))
                .map(|s| (s.z(beta), self.a_won(s)))
                .collect();
            minimize(0.1, if config.slope.is_some() { 40.0 } else { 4.0 }, |g| {
                samples
                    .iter()
                    .map(|&(z, won)| log_loss(phi_major(g * z), won))
                    .sum()
            })
        };
        let gamma = match (config.fit_gamma, config.split_gamma) {
            (true, true) => [0, 1].map(|d| fit_gamma(&|s| s.discipline == d)),
            (true, false) => [fit_gamma(&|_| true); 2],
            (false, _) => [1.0; 2],
        };
        Fitted {
            config: config.clone(),
            curves,
            gamma,
            val,
        }
    }

    fn row(&self, f: &Fitted) -> SweepRow {
        let mut acc = MetricsAccumulator::default();
        for s in &f.val {
            acc.record(
                phi_major(f.gamma[s.discipline] * s.z(f.config.base.beta)),
                self.a_won(s),
            );
        }
        let m = acc.finalize();
        SweepRow {
            label: f.config.label(),
            config: f.config.clone(),
            gamma: f.gamma[0],
            val_log_loss: m.log_loss,
            val_ece: m.ece,
        }
    }

    fn sweep(&self, configs: &[MarginRuleConfig]) -> Vec<SweepRow> {
        parallel_map(configs, |c| self.row(&self.fit(c)))
    }

    /// Full results on one split. `baseline` holds production's predictions for the same matches.
    fn split(
        &self,
        f: &Fitted,
        own_curves: &MarginCurves,
        scored: &[Scored],
        baseline: &[Scored],
    ) -> MarginRuleSplit {
        assert!(
            scored.len() == baseline.len()
                && scored.iter().zip(baseline).all(|(a, b)| a.idx == b.idx),
            "every rule must score the same matches"
        );
        let beta = f.config.base.beta;
        let base_beta = OpenSkillConfig::production_v2_0_0().beta;
        let mut all = SplitAccumulators::default();
        let mut repeat = MetricsAccumulator::default();
        let (mut repeat_gain, mut repeats) = (0.0, 0usize);
        let (mut error_sum, mut errors) = (0.0, 0usize);
        let (mut day_sum, mut day_gain) = (0.0, 0.0);
        let (mut winners, mut fell, mut fell_limited) = (0usize, 0usize, 0usize);
        let mut gains = Vec::with_capacity(scored.len());
        for (s, b) in scored.iter().zip(baseline) {
            let m = &self.data.matches[s.idx].prepared;
            let won = self.a_won(s);
            let p = phi_major(f.gamma[s.discipline] * s.z(beta));
            all.record(m, p);
            let gain = log_loss(phi_major(b.z(base_beta)), won) - log_loss(p, won);
            gains.push((m.played_date, gain));
            let day = log_loss(phi_major(f.gamma[s.discipline] * s.day_z(beta)), won);
            day_sum += day;
            day_gain += log_loss(phi_major(b.day_z(base_beta)), won) - day;
            if s.k > 1 {
                repeat.record(p, won);
                repeat_gain += gain;
                repeats += 1;
            }
            if let Some((margin, target)) = m.signed_margin {
                let e = own_curves.get(m.discipline, target).expected(s.z(beta));
                error_sum += (margin - e).abs();
                errors += 1;
            }
            winners += m.team_a_ids.len();
            fell += s.fell;
            fell_limited += s.fell_limited;
        }
        let n = scored.len().max(1) as f64;
        let day_groups = {
            let mut days: Vec<(f64, usize)> = Vec::new();
            let mut last = None;
            for &(date, g) in &gains {
                if last != Some(date) {
                    days.push((0.0, 0));
                    last = Some(date);
                }
                let day = days.last_mut().unwrap();
                day.0 += g;
                day.1 += 1;
            }
            days
        };
        let by_match: Vec<(f64, usize)> = gains.iter().map(|&(_, g)| (g, 1)).collect();
        MarginRuleSplit {
            metrics: all.finalize(),
            repeat_share: repeats as f64 / n,
            repeat: repeat.finalize(),
            repeat_log_loss_gain: repeat_gain / repeats.max(1) as f64,
            margin_error: error_sum / errors.max(1) as f64,
            log_loss_gain: gains.iter().map(|g| g.1).sum::<f64>() / n,
            gain_by_match: bootstrap(&by_match),
            gain_by_day: bootstrap(&day_groups),
            day_start_log_loss: day_sum / n,
            day_start_log_loss_gain: day_gain / n,
            winner_fell_share: fell as f64 / winners.max(1) as f64,
            winner_fell_share_limited: fell_limited as f64 / winners.max(1) as f64,
            display_limit_mean_change: scored.iter().map(|s| s.limit_gap).sum::<f64>() / n,
        }
    }
}

/// 95% percentile interval for the mean gain, resampling whole groups of `(sum, count)`.
fn bootstrap(groups: &[(f64, usize)]) -> ConfidenceInterval {
    bootstrap_at(groups, 25)
}

/// As [`bootstrap`], leaving `tail` thousandths out on each side.
fn bootstrap_at(groups: &[(f64, usize)], tail: usize) -> ConfidenceInterval {
    let mean_of = |sum: f64, n: usize| if n == 0 { 0.0 } else { sum / n as f64 };
    let (sum, n) = groups
        .iter()
        .fold((0.0, 0), |acc, g| (acc.0 + g.0, acc.1 + g.1));
    if groups.is_empty() {
        return ConfidenceInterval {
            mean: 0.0,
            low: 0.0,
            high: 0.0,
        };
    }
    // SplitMix64 with a fixed seed, so reports are reproducible.
    let mut state = 0x5EED_u64;
    let mut next = || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = state;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    };
    let mut means: Vec<f64> = (0..BOOTSTRAP_SAMPLES)
        .map(|_| {
            let (mut s, mut c) = (0.0, 0usize);
            for _ in 0..groups.len() {
                let g = groups[(next() % groups.len() as u64) as usize];
                s += g.0;
                c += g.1;
            }
            mean_of(s, c)
        })
        .collect();
    means.sort_by(f64::total_cmp);
    ConfidenceInterval {
        mean: mean_of(sum, n),
        low: means[BOOTSTRAP_SAMPLES * tail / 1000],
        high: means[BOOTSTRAP_SAMPLES * (1000 - tail) / 1000 - 1],
    }
}

const BETAS: [f64; 8] = [5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0];

/// The validation grid for one rule (Section 11.4).
fn grid(rule: MarginRule) -> Vec<MarginRuleConfig> {
    let start = MarginRuleConfig::spec_default(rule);
    let mut out = Vec::new();
    let windows = [None, Some(365)];
    for beta in BETAS {
        let mut at_beta = start.clone();
        at_beta.base.beta = beta;
        match rule {
            MarginRule::A => {
                // The control: today's rule with the same freedom to retune.
                for margin in [2.0, 2.5, 3.0, 3.5, 4.0, 5.0] {
                    let mut c = at_beta.clone();
                    c.base.margin = Some(margin);
                    c.fit_gamma = true;
                    out.push(c);
                }
            }
            MarginRule::E | MarginRule::EMuOnly => {
                for num in [1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0, 50.0] {
                    for den in [0.0, 1.0, 2.0, 4.0, 7.0, 11.0, 19.0, 49.0] {
                        // Keep a pair's first match at 60% weight or more.
                        if num / (1.0 + den) < 0.6 {
                            continue;
                        }
                        for pair_window_days in windows {
                            out.push(MarginRuleConfig {
                                weight: RepeatWeight { num, den },
                                pair_window_days,
                                ..at_beta.clone()
                            });
                        }
                    }
                }
            }
            MarginRule::B | MarginRule::C | MarginRule::D => {
                let halves: &[f64] = if rule == MarginRule::D {
                    &[3.0, 5.0, 10.0, 20.0, 40.0]
                } else {
                    &[10.0]
                };
                let windows: &[Option<i64>] = if rule == MarginRule::C {
                    &[None]
                } else {
                    &windows
                };
                for lambda in [0.5, 0.75, 1.0, 1.25, 1.5] {
                    for margin_sigma in [false, true] {
                        for refit in [false, true] {
                            for &history_half in halves {
                                for &pair_window_days in windows {
                                    out.push(MarginRuleConfig {
                                        lambda,
                                        margin_sigma,
                                        refit,
                                        history_half,
                                        pair_window_days,
                                        ..at_beta.clone()
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Settings outside the spec's ranges for the control and rule C.
fn wider_grid(rule: MarginRule) -> Vec<MarginRuleConfig> {
    let mut out = Vec::new();
    for beta in [1.0, 2.0, 3.0, 4.0, 5.0, 6.0] {
        let mut at_beta = MarginRuleConfig::spec_default(rule);
        at_beta.base.beta = beta;
        at_beta.fit_gamma = true;
        if rule == MarginRule::A {
            for margin in [0.1, 0.5, 1.0, 1.5, 2.0] {
                let mut c = at_beta.clone();
                c.base.margin = Some(margin);
                out.push(c);
            }
            continue;
        }
        for lambda in [1.5, 2.0, 2.5, 3.0, 4.0, 5.0] {
            for margin_sigma in [false, true] {
                for mean in [MeanForm::Tanh, MeanForm::Erf] {
                    out.push(MarginRuleConfig {
                        lambda,
                        margin_sigma,
                        refit: true,
                        form: CurveForm {
                            mean,
                            variance: VarianceForm::Quadratic,
                        },
                        ..at_beta.clone()
                    });
                }
            }
        }
    }
    out
}

/// The other curve shapes, tried on the best few configs of the grid.
fn other_forms(best: &[SweepRow]) -> Vec<MarginRuleConfig> {
    let mut out = Vec::new();
    for row in best {
        for mean in [MeanForm::Tanh, MeanForm::Erf] {
            for variance in [VarianceForm::Quadratic, VarianceForm::Constant] {
                let form = CurveForm { mean, variance };
                if (mean, variance) != (row.config.form.mean, row.config.form.variance) {
                    out.push(MarginRuleConfig {
                        form,
                        ..row.config.clone()
                    });
                }
            }
        }
    }
    out
}

/// Tune every rule on validation, select one config each, and optionally score those on test.
pub fn run_margin_rule_experiment(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    options: &MarginRuleOptions,
) -> MarginRuleReport {
    let (intl, prepared) = prepare_rated_matches(players, matches, overrides, options.rating_set);
    let val_end = prepared.partition_point(|m| m.played_date <= options.val_to);
    let rated_matches = prepared.len();
    let mut exp = Experiment {
        data: Dataset::new(&intl, prepared),
        warmup: options.warmup_matches,
        val_from: options.val_from,
        test_from: options.test_from,
        val_end,
        production_val: Vec::new(),
    };
    let production = MarginRuleConfig::spec_default(MarginRule::A);
    exp.production_val = exp.replay_val(&production, None);
    let exp = exp;
    let production_row = exp.row(&exp.fit(&production));

    let replay_test = |f: &Fitted| {
        let mut scored = replay(
            &exp.data,
            &f.config,
            f.curves.as_ref(),
            exp.warmup,
            exp.data.matches.len(),
        );
        scored.retain(|s| exp.data.matches[s.idx].prepared.played_date >= exp.test_from);
        scored
    };
    let production_test = options
        .score_test
        .then(|| replay_test(&exp.fit(&production)));

    let finish = |name: &str, rows: Vec<SweepRow>, selected: SweepRow, spec_default: SweepRow| {
        let fitted = exp.fit(&selected.config);
        let own = MarginCurves::fit(
            &exp.data,
            &fitted.val,
            fitted.config.base.beta,
            fitted.config.form,
        );
        let best_with_standard_sigma = rows
            .iter()
            .find(|r| !r.config.margin_sigma && r.val_ece <= production_row.val_ece + 1e-9)
            .and_then(|r| Some((r.clone(), exp.fit(&r.config).curves?)));
        MarginRuleResult {
            best_with_standard_sigma,
            name: name.to_string(),
            candidates: rows.len(),
            meets_validation_ece_gate: selected.val_ece <= production_row.val_ece + 1e-9,
            top: rows.into_iter().take(12).collect(),
            spec_default,
            selected,
            validation: exp.split(&fitted, &own, &fitted.val, &exp.production_val),
            test: production_test
                .as_ref()
                .map(|base| exp.split(&fitted, &own, &replay_test(&fitted), base)),
            curves: fitted.curves,
        }
    };

    let mut rules = vec![finish(
        "A (production v2.0.0)",
        vec![production_row.clone()],
        production_row.clone(),
        production_row.clone(),
    )];
    for rule in [
        MarginRule::A,
        MarginRule::B,
        MarginRule::C,
        MarginRule::D,
        MarginRule::E,
        MarginRule::EMuOnly,
    ] {
        let by_log_loss = |rows: &mut Vec<SweepRow>| {
            rows.sort_by(|a, b| a.val_log_loss.total_cmp(&b.val_log_loss));
        };
        let mut rows = exp.sweep(&grid(rule));
        by_log_loss(&mut rows);
        if rule.uses_expected_margin() {
            rows.extend(exp.sweep(&other_forms(&rows[..8])));
            by_log_loss(&mut rows);
        }
        let selected = rows
            .iter()
            .find(|r| r.val_ece <= production_row.val_ece + 1e-9)
            .unwrap_or(&rows[0])
            .clone();
        let spec_default = exp.row(&exp.fit(&MarginRuleConfig::spec_default(rule)));
        let name = match rule {
            MarginRule::A => "A* (control: A retuned)",
            other => other.label(),
        };
        rules.push(finish(name, rows, selected, spec_default));
    }

    let mut beyond_grid = Vec::new();
    for rule in [MarginRule::A, MarginRule::C] {
        let mut rows = exp.sweep(&wider_grid(rule));
        rows.sort_by(|a, b| a.val_log_loss.total_cmp(&b.val_log_loss));
        beyond_grid.extend(rows.into_iter().take(10));
    }

    MarginRuleReport {
        beyond_grid,
        players: players.len(),
        matches: matches.len(),
        rated_matches,
        rules,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::evaluate::{EvaluateOptions, evaluate_walk_forward};
    use chrono::{Days, Utc};
    use domain::MatchSource;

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

    fn game(id: i64, a: &[i64], b: &[i64], winner: WinnerSide, score: &str) -> MatchRecord {
        MatchRecord {
            match_id: id,
            source: MatchSource::Usab,
            match_fingerprint: format!("fp{id:06}"),
            external_key: None,
            tournament_id: Some(1),
            club_event: None,
            played_date: NaiveDate::from_ymd_opt(2022, 1, 1).unwrap() + Days::new(id as u64 * 3),
            discipline: if a.len() == 1 {
                Discipline::Singles
            } else {
                Discipline::Doubles
            },
            category: None,
            age_group: None,
            round_name: None,
            round_order: 0,
            team_a_p1: a[0],
            team_a_p2: a.get(1).copied(),
            team_b_p1: b[0],
            team_b_p2: b.get(1).copied(),
            winner_side: winner,
            raw_score: (!score.is_empty()).then(|| score.to_string()),
            status: parse_score(score).unwrap().inferred_status(),
            duration_minutes: None,
            updated_at: Utc::now(),
        }
    }

    /// Seasons of singles and doubles among eight players, with a few retirements.
    pub(super) fn season(n: i64) -> Vec<MatchRecord> {
        (0..n)
            .map(|i| {
                let (x, y) = (i % 8 + 1, (i * 3 + 4) % 8 + 1);
                let y = if x == y { x % 8 + 1 } else { y };
                let winner = if x < y || i % 5 == 0 {
                    WinnerSide::A
                } else {
                    WinnerSide::B
                };
                let score = match i % 9 {
                    0 => "21-15, 5-2 Ret.",
                    1 => "15-11, 15-8",
                    2 => "21-19, 8-21, 21-19",
                    _ => "21-12, 21-17",
                };
                if i % 4 == 3 {
                    let (p, q) = (x % 8 + 1, y % 8 + 1);
                    if ![x, y].contains(&p) && ![x, y, p].contains(&q) {
                        return game(i, &[x, p], &[q, y], winner, score);
                    }
                }
                game(i, &[x], &[y], winner, score)
            })
            .collect()
    }

    pub(super) fn experiment(matches: &[MatchRecord]) -> Experiment {
        let players: Vec<Player> = (1..=8).map(player).collect();
        let (intl, prepared) = prepare_rated_matches(&players, matches, &[], RatingSet::Usab);
        let start = NaiveDate::from_ymd_opt(2021, 1, 1).unwrap();
        let val_end = prepared.len();
        let mut exp = Experiment {
            data: Dataset::new(&intl, prepared),
            warmup: 5,
            val_from: start,
            test_from: start,
            val_end,
            production_val: Vec::new(),
        };
        exp.production_val = exp.replay_val(&MarginRuleConfig::spec_default(MarginRule::A), None);
        exp
    }

    #[test]
    fn rule_a_matches_the_production_evaluator() {
        let matches = season(400);
        let players: Vec<Player> = (1..=8).map(player).collect();
        let report = evaluate_walk_forward(
            &players,
            &matches,
            &[],
            &OpenSkillConfig::production_v2_0_0(),
            &EvaluateOptions::default(),
        );
        let exp = experiment(&matches);
        let row = exp.row(&exp.fit(&MarginRuleConfig::spec_default(MarginRule::A)));
        assert!(report.overall.evaluated_matches > 300);
        assert_eq!(exp.production_val.len(), report.overall.evaluated_matches);
        assert!((row.val_log_loss - report.overall.log_loss).abs() < 1e-12);
        assert!((row.val_ece - report.overall.ece).abs() < 1e-12);
        assert!(exp.production_val.iter().all(|s| s.fell == 0));
    }

    #[test]
    fn full_repeat_weight_is_rule_a() {
        let exp = experiment(&season(300));
        for rule in [MarginRule::E, MarginRule::EMuOnly] {
            let cfg = MarginRuleConfig {
                weight: RepeatWeight { num: 1e9, den: 0.0 },
                ..MarginRuleConfig::spec_default(rule)
            };
            for (e, a) in exp.replay_val(&cfg, None).iter().zip(&exp.production_val) {
                assert!((e.mu_gap - a.mu_gap).abs() < 1e-9);
                assert!((e.variance - a.variance).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn signed_margin_follows_side_a_and_is_not_clamped() {
        let won = |w, s| signed_margin_and_target(&game(1, &[1], &[2], w, s));
        let (m, t) = won(WinnerSide::B, "21-14, 21-7").unwrap();
        assert!((m + 0.5).abs() < 1e-12);
        assert_eq!(t, ScoringFormat::Pt21);
        // The winner took two close games and lost one badly: negative for the winner.
        assert!(won(WinnerSide::A, "21-19, 8-21, 21-19").unwrap().0 < 0.0);
        assert_eq!(
            won(WinnerSide::A, "15-11, 21-19").unwrap().1,
            ScoringFormat::Pt15
        );
        assert_eq!(
            won(WinnerSide::A, "15-11, 21-10").unwrap().1,
            ScoringFormat::Pt21
        );
        assert!(won(WinnerSide::A, "21-15, 5-2 Ret.").is_none());
        assert!(won(WinnerSide::A, "").is_none());
    }

    #[test]
    fn swapping_sides_changes_nothing_but_the_sign() {
        let matches = season(300);
        let swapped: Vec<MatchRecord> = matches
            .iter()
            .map(|m| {
                let mut s = m.clone();
                // Swap only some, so each pair meets in both orders.
                if m.match_id % 2 == 0 {
                    std::mem::swap(&mut s.team_a_p1, &mut s.team_b_p1);
                    std::mem::swap(&mut s.team_a_p2, &mut s.team_b_p2);
                    s.winner_side = match m.winner_side {
                        WinnerSide::A => WinnerSide::B,
                        WinnerSide::B => WinnerSide::A,
                    };
                }
                s
            })
            .collect();
        let (x, y) = (experiment(&matches), experiment(&swapped));
        for rule in [MarginRule::B, MarginRule::C, MarginRule::D, MarginRule::E] {
            let cfg = MarginRuleConfig::spec_default(rule);
            let curves = rule
                .uses_expected_margin()
                .then(|| MarginCurves::fit(&x.data, &x.production_val, 8.0, cfg.form));
            let (p, q) = (
                x.replay_val(&cfg, curves.as_ref()),
                y.replay_val(&cfg, curves.as_ref()),
            );
            for (s, t) in p.iter().zip(&q) {
                let id = x.data.matches[s.idx].prepared.team_a_ids[0];
                let same = id == y.data.matches[t.idx].prepared.team_a_ids[0];
                let sign = if same { 1.0 } else { -1.0 };
                assert!((s.mu_gap - sign * t.mu_gap).abs() < 1e-9, "{rule:?}");
                assert_eq!((s.k, s.fell), (t.k, t.fell));
            }
        }
    }

    #[test]
    fn margin_update_moves_toward_the_surprise_and_ignores_expected_results() {
        let curve = MarginCurve {
            form: MarginRuleConfig::spec_default(MarginRule::C).form,
            a: 0.6,
            b: 0.8,
            v0: 0.03,
            v1: 0.0,
            matches: 1000,
        };
        let cfg = MarginRuleConfig::spec_default(MarginRule::C);
        let (a, b) = (vec![Rating::new(40.0, 7.0)], vec![Rating::new(25.0, 5.0)]);
        let after = vec![vec![Rating::new(0.0, 6.0)], vec![Rating::new(0.0, 4.5)]];
        let c: f64 = (128.0_f64 + 49.0 + 25.0).sqrt();
        let step = |error| {
            margin_update(
                [&a, &b],
                &after,
                error,
                15.0 / c,
                c,
                (&curve, cfg.lambda),
                &cfg,
            )
        };
        let (up, flat, down) = (step(0.2), step(0.0), step(-0.2));
        assert!(up[0][0].mu > 40.0 && up[1][0].mu < 25.0);
        assert_eq!((flat[0][0].mu, flat[1][0].mu), (40.0, 25.0));
        assert!(down[0][0].mu < 40.0 && down[1][0].mu > 25.0);
        // Each side moves in proportion to its own variance.
        let ratio = (up[0][0].mu - 40.0) / (25.0 - up[1][0].mu);
        assert!((ratio - 49.0 / 25.0).abs() < 1e-9);
        assert_eq!(up[0][0].sigma, 6.0);
    }

    #[test]
    fn curve_fit_recovers_a_known_curve() {
        for mean in [MeanForm::Tanh, MeanForm::Erf] {
            let form = CurveForm {
                mean,
                variance: VarianceForm::Quadratic,
            };
            let samples: Vec<(f64, f64)> = (0..4000)
                .map(|i| {
                    let z = (i / 2) as f64 / 500.0 - 2.0;
                    let noise = (0.04 + 0.01 * z * z).sqrt() * if i % 2 == 0 { 1.0 } else { -1.0 };
                    (z, 0.5 * MarginCurve::shape(mean, 0.9 * z) + noise)
                })
                .collect();
            let c = MarginCurve::fit(&samples, form, None);
            assert!(
                (c.a - 0.5).abs() < 1e-3 && (c.b - 0.9).abs() < 1e-3,
                "{c:?}"
            );
            assert!(
                (c.v0 - 0.04).abs() < 1e-3 && (c.v1 - 0.01).abs() < 1e-3,
                "{c:?}"
            );
            let numeric = (c.expected(0.7001) - c.expected(0.6999)) / 0.0002;
            assert!((c.slope(0.7) - numeric).abs() < 1e-6);
        }
    }

    #[test]
    fn test_split_is_scored_only_when_asked() {
        let players: Vec<Player> = (1..=8).map(player).collect();
        let matches = season(200);
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let mut options = MarginRuleOptions {
            rating_set: RatingSet::Usab,
            warmup_matches: 5,
            val_from: d(2022, 1, 1),
            val_to: d(2022, 12, 31),
            test_from: d(2023, 1, 1),
            score_test: false,
        };
        // Later results must not reach the sweep: drop them and compare.
        let early: Vec<MatchRecord> = matches
            .iter()
            .filter(|m| m.played_date <= options.val_to)
            .cloned()
            .collect();
        assert!(early.len() < matches.len());
        let prepare = |ms: &[MatchRecord]| {
            let (intl, p) = prepare_rated_matches(&players, ms, &[], RatingSet::Usab);
            let end = p.partition_point(|m| m.played_date <= options.val_to);
            (Dataset::new(&intl, p), end)
        };
        let ((full, n), (cut, m)) = (prepare(&matches), prepare(&early));
        assert_eq!(n, m);
        let cfg = MarginRuleConfig::spec_default(MarginRule::E);
        let (x, y) = (
            replay(&full, &cfg, None, 5, n),
            replay(&cut, &cfg, None, 5, m),
        );
        assert!(x.iter().zip(&y).all(|(s, t)| s.mu_gap == t.mu_gap));

        options.warmup_matches = 1_000_000;
        // With nothing scored the sweep has no data, so only check that no test split appears.
        let report = run_margin_rule_experiment(&players, &early[..5], &[], &options);
        assert!(report.rules.iter().all(|r| r.test.is_none()));
    }

    #[test]
    fn repeat_weight_starts_at_one_and_falls() {
        let w = RepeatWeight { num: 5.0, den: 4.0 };
        assert_eq!(w.at(1), 1.0);
        assert!((w.at(6) - 0.5).abs() < 1e-12 && w.at(7) < w.at(6));
    }
}
