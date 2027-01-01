//! Round 2 of the Milestone 4 experiment (`docs/SPEC.md` Section 11.8): rule C with a per-match
//! `tau`, so that `σ` shrinks more slowly.

use super::*;

const TAUS: [f64; 9] = [0.0, 0.1, 0.15, 0.2, 0.25, 0.3, 0.5, 0.8, 1.2];
/// The curves' highest expected margin for singles and doubles, from round 1's rule C.
const MAX_MARGIN: [f64; 2] = [0.707_914_412_995_461_9, 0.678_668_143_165_677_8];
/// `V` is settled when a refit moves `v0` and `v1` by less than this.
pub(super) const CURVE_TOLERANCE: f64 = 1e-6;
const SWEEP_TOLERANCE: f64 = 2e-4;
const MAX_REFITS: usize = 60;

/// A config with everything needed to replay and score it again without fitting.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round2Config {
    pub name: String,
    pub config: MarginRuleConfig,
    pub gamma_singles: f64,
    pub gamma_doubles: f64,
    /// Shown points per `μ`, in place of 20, that make a gap in points mean the same win
    /// probability as it does under production's rule.
    pub points_singles: f64,
    pub points_doubles: f64,
    pub curves: MarginCurves,
    pub val_log_loss: f64,
    pub val_ece: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round2Report {
    /// Configs that one sweep evaluated.
    pub evaluated: usize,
    /// Round 1's rule C, the best config for each `tau`, then the repeat-weighted variants.
    pub selected: Vec<Round2Config>,
    pub validation: Vec<Round2Split>,
    pub pick: String,
    /// The pick with other shapes of `E` and `V`. For information only.
    pub other_forms: Vec<Round2Config>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round2Split {
    pub split: MarginRuleSplit,
    /// Median stored `σ` at the end of the split, for players with at least `warmup` matches.
    pub median_sigma_singles: f64,
    pub median_sigma_doubles: f64,
    /// Among winners whose shown rating fell, in points that mean what they do today.
    pub median_drop: f64,
    pub largest_drop: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round2Result {
    pub config: Round2Config,
    pub validation: Round2Split,
    pub test: Round2Split,
}

/// Round 1's selected rule C.
pub(super) fn round1_c() -> MarginRuleConfig {
    let mut c = MarginRuleConfig::spec_default(MarginRule::C);
    c.base.beta = 5.0;
    c.lambda = 1.5;
    c.margin_sigma = true;
    c.refit = true;
    c.form.mean = MeanForm::Erf;
    c
}

/// One point of the search. `slope` and `lambda` are for singles and doubles, which share no
/// ratings.
#[derive(Debug, Clone, Copy)]
struct Point {
    tau: f64,
    slope: [f64; 2],
    lambda: [f64; 2],
    growth: f64,
    grace: u32,
}

impl Point {
    fn config(&self) -> MarginRuleConfig {
        let mut c = round1_c();
        c.tau = self.tau;
        c.slope = Some(self.slope);
        c.lambda = self.lambda[0];
        c.lambda_doubles = Some(self.lambda[1]);
        c.base.sigma_decay_annual_tau = self.growth;
        c.base.sigma_decay_grace_days = self.grace;
        c.split_gamma = true;
        c.form = CurveForm {
            mean: MeanForm::Tanh,
            variance: VarianceForm::Constant,
        };
        c
    }
}

pub(super) fn experiment(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    options: &MarginRuleOptions,
) -> Experiment {
    let (intl, prepared) = prepare_rated_matches(players, matches, overrides, options.rating_set);
    let val_end = prepared.partition_point(|m| m.played_date <= options.val_to);
    let mut exp = Experiment {
        data: Dataset::new(&intl, prepared),
        warmup: options.warmup_matches,
        val_from: options.val_from,
        test_from: options.test_from,
        val_end,
        production_val: Vec::new(),
    };
    exp.production_val = exp.replay_val(&MarginRuleConfig::spec_default(MarginRule::A), None);
    exp
}

impl Experiment {
    /// Refit `V` from the rule's own ratings until it stops changing.
    pub(super) fn settle(
        &self,
        config: &MarginRuleConfig,
        start: Option<MarginCurves>,
        tolerance: f64,
    ) -> (Option<MarginCurves>, Vec<Scored>) {
        let slope = config.slope.expect("only called with slopes");
        let held = [0, 1].map(|d| Some((MAX_MARGIN[d], slope[d])));
        let fit = |scored: &[Scored], beta| {
            MarginCurves::fit_with(&self.data, scored, beta, config.form, held)
        };
        let mut curves = start.expect("rule C has curves");
        for (d, pair) in [
            [&mut curves.singles_15, &mut curves.singles_21],
            [&mut curves.doubles_15, &mut curves.doubles_21],
        ]
        .into_iter()
        .enumerate()
        {
            for c in pair {
                (c.a, c.b) = (MAX_MARGIN[d], slope[d]);
                (c.v0, c.v1) = (
                    0.07,
                    if config.form.variance == VarianceForm::Saturating {
                        -0.05
                    } else {
                        0.0
                    },
                );
            }
        }
        for refits in 0.. {
            let val = self.replay_val(config, Some(&curves));
            let next = fit(&val, config.base.beta);
            let moved = [
                (&curves.singles_21, &next.singles_21),
                (&curves.doubles_21, &next.doubles_21),
            ]
            .iter()
            .map(|(x, y)| (x.v0 - y.v0).abs().max((x.v1 - y.v1).abs()))
            .fold(0.0, f64::max);
            if moved < tolerance || refits >= MAX_REFITS {
                return (Some(curves), val);
            }
            curves = next;
        }
        unreachable!("the loop returns")
    }

    /// Mean validation Log-Loss for singles and doubles.
    pub(super) fn by_discipline(&self, f: &Fitted) -> [f64; 2] {
        let (mut sum, mut n) = ([0.0; 2], [0usize; 2]);
        for s in &f.val {
            let p = phi_major(f.gamma[s.discipline] * s.z(f.config.base.beta));
            sum[s.discipline] += log_loss(p, self.a_won(s));
            n[s.discipline] += 1;
        }
        [0, 1].map(|d| sum[d] / n[d].max(1) as f64)
    }

    /// How fast the win probability rises per `μ`, at the median uncertainty of its matches.
    fn steepness(&self, scored: &[Scored], beta: f64, gamma: [f64; 2]) -> [f64; 2] {
        [0, 1].map(|d| {
            let variances = scored
                .iter()
                .filter(|s| s.discipline == d)
                .map(|s| s.variance)
                .collect();
            gamma[d] / (2.0 * beta * beta + median(variances)).sqrt()
        })
    }
}

pub(super) fn describe(exp: &Experiment, name: String, config: &MarginRuleConfig) -> Round2Config {
    let f = exp.fit(config);
    let row = exp.row(&f);
    let production = OpenSkillConfig::production_v2_0_0();
    let today = exp.steepness(&exp.production_val, production.beta, [1.0; 2]);
    let own = exp.steepness(&f.val, config.base.beta, f.gamma);
    Round2Config {
        name,
        config: f.config,
        gamma_singles: f.gamma[0],
        gamma_doubles: f.gamma[1],
        points_singles: production.ordinal_alpha * own[0] / today[0],
        points_doubles: production.ordinal_alpha * own[1] / today[1],
        curves: f.curves.expect("rule C has curves"),
        val_log_loss: row.val_log_loss,
        val_ece: row.val_ece,
    }
}

/// For each `tau`, the settings tried, best validation Log-Loss first. Also returns how many
/// configs were evaluated.
fn search(exp: &Experiment) -> (Vec<Vec<Point>>, usize) {
    let mut tried = 0;
    let mut evaluate = |points: &[Point]| -> Vec<[f64; 2]> {
        tried += points.len();
        parallel_map(points, |p| {
            exp.by_discipline(&exp.fit_from(&p.config(), None, SWEEP_TOLERANCE))
        })
    };
    let share = {
        let n = exp.production_val.len().max(1) as f64;
        let doubles = exp.production_val.iter().filter(|s| s.discipline == 1);
        let d = doubles.count() as f64 / n;
        [1.0 - d, d]
    };
    let total = |ll: [f64; 2]| share[0] * ll[0] + share[1] * ll[1];

    let mut grid = Vec::new();
    for tau in TAUS {
        for growth in [1.5, 3.0, 5.0] {
            for slope in [0.8, 1.3, 2.0, 3.0, 4.5] {
                for lambda in [0.4, 0.6, 0.8, 1.1] {
                    grid.push(Point {
                        tau,
                        slope: [slope; 2],
                        lambda: [lambda; 2],
                        growth,
                        grace: 15,
                    });
                }
            }
        }
    }
    let scores = evaluate(&grid);
    // Singles and doubles share no ratings, so each takes its own best from the same runs.
    let mut best: Vec<(Point, [f64; 2])> = Vec::new();
    for tau in TAUS {
        let mut winner: Option<(Point, [f64; 2])> = None;
        for growth in [1.5, 3.0, 5.0] {
            let mut p = None::<(Point, [f64; 2])>;
            for (g, ll) in grid.iter().zip(&scores) {
                if g.tau == tau && g.growth == growth {
                    p = Some(p.map_or((*g, *ll), |b| merge(b, (*g, *ll))));
                }
            }
            let p = p.expect("grid covers every tau");
            if winner.is_none_or(|w| total(p.1) < total(w.1)) {
                winner = Some(p);
            }
        }
        best.push(winner.expect("grid is not empty"));
    }

    let mut trail: Vec<Vec<(Point, f64)>> = best.iter().map(|b| vec![(b.0, total(b.1))]).collect();
    // Then every tau walks downhill in ever smaller steps.
    for (ratio, dl, dg, dd) in [
        (1.2, 0.1, 1.0, 15),
        (1.1, 0.05, 0.5, 10),
        (1.04, 0.02, 0.25, 5),
    ] {
        for _ in 0..8 {
            let tidy = |x: f64| (x * 1000.0).round() / 1000.0;
            let mut near = Vec::new();
            for (p, _) in &best {
                for (up, more) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, -1), (-1, 1)] {
                    near.push(Point {
                        slope: p.slope.map(|b| tidy(b * f64::powi(ratio, up))),
                        lambda: p.lambda.map(|l| tidy(l + f64::from(more) * dl).max(0.02)),
                        ..*p
                    });
                }
                for (g, d) in [
                    (p.growth + dg, p.grace),
                    (p.growth - dg, p.grace),
                    (p.growth, p.grace + dd),
                    (p.growth, p.grace.saturating_sub(dd)),
                ] {
                    near.push(Point {
                        growth: tidy(g).max(0.0),
                        grace: d,
                        ..*p
                    });
                }
            }
            let scores = evaluate(&near);
            let mut improved = false;
            for (i, b) in best.iter_mut().enumerate() {
                let before = total(b.1);
                let mine = i * 10..(i + 1) * 10;
                trail[i].extend(mine.clone().map(|j| (near[j], total(scores[j]))));
                let start = *b;
                let mut next = start;
                for j in mine.clone().take(6) {
                    next = merge(next, (near[j], scores[j]));
                }
                for j in mine.skip(6) {
                    if total(scores[j]) < total(next.1) {
                        next = (near[j], scores[j]);
                    }
                }
                trail[i].push((next.0, total(next.1)));
                if total(next.1) < before - 1e-6 {
                    *b = next;
                    improved = true;
                }
            }
            if !improved {
                break;
            }
        }
    }
    let ranked = trail
        .into_iter()
        .map(|mut t| {
            t.sort_by(|a, b| a.1.total_cmp(&b.1));
            t.into_iter().map(|x| x.0).collect()
        })
        .collect();
    (ranked, tried)
}

/// For two points with the same shared settings: each discipline's better half.
fn merge(a: (Point, [f64; 2]), b: (Point, [f64; 2])) -> (Point, [f64; 2]) {
    let mut out = a;
    for d in 0..2 {
        if b.1[d] < out.1[d] {
            out.0.slope[d] = b.0.slope[d];
            out.0.lambda[d] = b.0.lambda[d];
            out.1[d] = b.1[d];
        }
    }
    out
}

/// Tune rule C on validation. Never replays a test match.
pub fn tune_round2(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    options: &MarginRuleOptions,
) -> Round2Report {
    let exp = experiment(players, matches, overrides, options);
    let (points, evaluated) = search(&exp);
    let mut selected = vec![describe(&exp, "round 1".into(), &round1_c())];
    let production = exp.row(&exp.fit(&MarginRuleConfig::spec_default(MarginRule::A)));
    selected.extend(parallel_map(&points, |ranked| {
        // The best one that is calibrated no worse than production.
        let describe = |p: &Point| describe(&exp, format!("tau={}", p.tau), &p.config());
        ranked
            .iter()
            .map(describe)
            .find(|c| c.val_ece <= production.val_ece)
            .unwrap_or_else(|| describe(&ranked[0]))
    }));
    let pick = selected[1..]
        .iter()
        .min_by(|a, b| a.val_log_loss.total_cmp(&b.val_log_loss))
        .expect("tau grid is not empty")
        .clone();
    let mut variants = vec![selected[1].clone()];
    if pick.name != variants[0].name {
        variants.push(pick.clone());
    }
    for v in variants {
        let mut c = v.config;
        c.sigma_weight = Some(RepeatWeight { num: 1.0, den: 0.0 });
        c.pair_window_days = Some(365);
        selected.push(describe(&exp, format!("{} repeat-sigma", v.name), &c));
    }
    let mut forms = Vec::new();
    for mean in [MeanForm::Tanh, MeanForm::Erf] {
        for variance in [
            VarianceForm::Quadratic,
            VarianceForm::Constant,
            VarianceForm::Saturating,
        ] {
            forms.push(CurveForm { mean, variance });
        }
    }
    let other_forms = parallel_map(&forms, |&form| {
        let mut c = pick.config.clone();
        c.form = form;
        describe(&exp, format!("{:?}/{:?}", form.mean, form.variance), &c)
    });
    let is_doubles = doubles_slots(&exp);
    Round2Report {
        evaluated,
        validation: parallel_map(&selected, |c| {
            score(
                &exp,
                c,
                exp.val_end,
                exp.val_from,
                &exp.production_val,
                &is_doubles,
            )
        }),
        selected,
        pick: pick.name,
        other_forms,
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => 0.0,
        n if n % 2 == 1 => v[n / 2],
        n => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    }
}

pub(super) fn doubles_slots(exp: &Experiment) -> Vec<bool> {
    let mut out = vec![false; exp.data.is_intl.len()];
    for m in &exp.data.matches {
        for &slot in m.a.iter().chain(&m.b) {
            out[slot] = m.prepared.discipline == Discipline::Doubles;
        }
    }
    out
}

/// Score a config with its stored constants on the matches from `from` up to index `until`.
pub(super) fn score(
    exp: &Experiment,
    c: &Round2Config,
    until: usize,
    from: NaiveDate,
    baseline: &[Scored],
    is_doubles: &[bool],
) -> Round2Split {
    let fitted = Fitted {
        config: c.config.clone(),
        curves: Some(c.curves.clone()),
        gamma: [c.gamma_singles, c.gamma_doubles],
        val: Vec::new(),
    };
    let (mut scored, states) =
        replay_with_states(&exp.data, &c.config, Some(&c.curves), exp.warmup, until);
    scored.retain(|s| exp.data.matches[s.idx].prepared.played_date >= from);
    let sigma = |doubles: bool| {
        median(
            states
                .iter()
                .zip(is_doubles)
                .filter(|(st, d)| **d == doubles && st.played >= exp.warmup)
                .map(|(st, _)| st.rating.sigma)
                .collect(),
        )
    };
    let alpha = c.config.base.ordinal_alpha;
    let points = [c.points_singles / alpha, c.points_doubles / alpha];
    let drops: Vec<f64> = scored
        .iter()
        .flat_map(|s| s.drops.map(|d| d * points[s.discipline]))
        .filter(|&d| d > 0.0)
        .collect();
    Round2Split {
        split: exp.split(&fitted, &c.curves, &scored, baseline),
        median_sigma_singles: sigma(false),
        median_sigma_doubles: sigma(true),
        largest_drop: drops.iter().copied().fold(0.0, f64::max),
        median_drop: median(drops),
    }
}

/// Score already selected configs on validation and test, using their stored constants.
pub fn score_round2(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    options: &MarginRuleOptions,
    selected: &[Round2Config],
) -> Vec<Round2Result> {
    let exp = experiment(players, matches, overrides, options);
    let end = exp.data.matches.len();
    let production = MarginRuleConfig::spec_default(MarginRule::A);
    let mut production_test = replay(&exp.data, &production, None, exp.warmup, end);
    production_test.retain(|s| exp.data.matches[s.idx].prepared.played_date >= exp.test_from);
    let is_doubles = doubles_slots(&exp);
    parallel_map(selected, |c| Round2Result {
        config: c.clone(),
        validation: score(
            &exp,
            c,
            exp.val_end,
            exp.val_from,
            &exp.production_val,
            &is_doubles,
        ),
        test: score(&exp, c, end, exp.test_from, &production_test, &is_doubles),
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{experiment, season};
    use super::*;

    #[test]
    fn zero_tau_and_full_sigma_weight_change_nothing() {
        let exp = experiment(&season(400));
        let plain = exp.fit(&round1_c());
        let mut c = round1_c();
        c.sigma_weight = Some(RepeatWeight {
            num: 1000.0,
            den: 0.0,
        });
        let same = exp.fit(&c);
        for (a, b) in plain.val.iter().zip(&same.val) {
            assert!((a.mu_gap - b.mu_gap).abs() < 1e-9);
            assert!((a.variance - b.variance).abs() < 1e-9);
        }
    }

    #[test]
    fn tau_and_repeat_weight_both_keep_sigma_higher() {
        let exp = experiment(&season(400));
        let end_sigma = |c: &MarginRuleConfig| {
            let f = exp.fit(c);
            f.val.last().unwrap().variance
        };
        let plain = end_sigma(&round1_c());
        let mut with_tau = round1_c();
        with_tau.tau = 0.8;
        let mut weighted = round1_c();
        weighted.sigma_weight = Some(RepeatWeight { num: 1.0, den: 0.0 });
        assert!(end_sigma(&with_tau) > plain);
        assert!(end_sigma(&weighted) > plain);
    }

    /// Why the starting `σ` is not tuned: only its ratio to the other scales matters.
    #[test]
    fn scaling_every_rating_constant_changes_no_prediction() {
        let exp = experiment(&season(400));
        let c = Point {
            tau: 0.5,
            slope: [1.3, 2.0],
            lambda: [0.8, 0.6],
            growth: 6.0,
            grace: 30,
        }
        .config();
        let mut scaled = c.clone();
        let f = 1.7;
        scaled.base.beta *= f;
        scaled.base.sigma *= f;
        scaled.base.international_sigma *= f;
        scaled.base.sigma_decay_annual_tau *= f;
        scaled.tau *= f;
        let curves = exp.fit(&c).curves;
        let (x, y) = [&c, &scaled]
            .map(|c| exp.replay_val(c, curves.as_ref()))
            .into();
        for (a, b) in x.iter().zip(&y) {
            assert!((a.z(c.base.beta) - b.z(scaled.base.beta)).abs() < 1e-9);
        }
    }
}
