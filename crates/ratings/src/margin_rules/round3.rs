//! Round 3 of the Milestone 4 experiment (`docs/SPEC.md` Section 11.9): round 1's rule C with a
//! per-match `tau` ("the blend"). Validation only.

use super::round2::{describe, doubles_slots, experiment, round1_c, score};
use super::*;

const TAUS: [f64; 10] = [0.0, 0.3, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0];
const MIN_TAU: f64 = 0.5;
/// How much validation Log-Loss may be given up for a larger `tau`.
const TAU_TOLERANCE: f64 = 0.001;
const MIN_GAIN: f64 = 0.002;
const MIN_LAMBDA_SPLIT_GAIN: f64 = 0.0005;

/// Upsets of favorites given more than 99%.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct UpsetCheck {
    pub favorites: usize,
    pub upsets: usize,
    pub expected: f64,
    /// Most upsets that chance explains, one-sided 95%.
    pub limit: f64,
}

impl UpsetCheck {
    /// From `(side A's win probability, side A won)`.
    pub(super) fn new(predictions: impl Iterator<Item = (f64, bool)>) -> Self {
        let (mut favorites, mut upsets, mut expected, mut variance) = (0, 0, 0.0, 0.0);
        for (p, won) in predictions {
            let underdog = p.min(1.0 - p);
            if underdog < 0.01 {
                favorites += 1;
                upsets += usize::from((p > 0.5) != won);
                expected += underdog;
                variance += underdog * (1.0 - underdog);
            }
        }
        Self {
            favorites,
            upsets,
            expected,
            limit: expected + 1.645 * variance.sqrt(),
        }
    }

    pub fn passes(&self) -> bool {
        self.upsets as f64 <= self.limit
    }

    pub fn ratio(&self) -> f64 {
        self.upsets as f64 / self.expected.max(1e-12)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round3Row {
    pub config: Round2Config,
    pub gain: f64,
    pub gain_2021_2022: f64,
    pub gain_2023_2024: f64,
    pub upsets: UpsetCheck,
    pub meets_marks: bool,
    pub not_getting_worse: bool,
    pub validation: Round2Split,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round3Report {
    /// Today's rule, round 1's rule C and the configs passed in, for comparison.
    pub compared: Vec<Round3Row>,
    /// The best `λ` for each `tau`.
    pub blends: Vec<Round3Row>,
    /// Every `λ` tried: `tau`, `λ`, then Log-Loss for singles and doubles.
    pub sweep: Vec<(f64, f64, f64, f64)>,
    /// Whether no config passed the overconfidence check, so the ratio was used instead.
    pub used_ratio_instead: bool,
    pub chosen: Option<String>,
}

fn blend(tau: f64, singles: f64, doubles: Option<f64>) -> MarginRuleConfig {
    let mut c = round1_c();
    c.tau = tau;
    c.lambda = singles;
    c.lambda_doubles = doubles;
    c.split_gamma = true;
    c.slope = Some([0.441_087_770_077_288_05, 0.331_051_368_259_621_1]);
    c
}

/// Today's rule in the form of a round 2 config. Its curves are only used for the margin error.
fn todays_rule(exp: &Experiment) -> Round2Config {
    let config = MarginRuleConfig::spec_default(MarginRule::A);
    let f = exp.fit(&config);
    let row = exp.row(&f);
    Round2Config {
        name: "today".into(),
        gamma_singles: 1.0,
        gamma_doubles: 1.0,
        points_singles: config.base.ordinal_alpha,
        points_doubles: config.base.ordinal_alpha,
        curves: MarginCurves::fit(&exp.data, &f.val, config.base.beta, config.form),
        val_log_loss: row.val_log_loss,
        val_ece: row.val_ece,
        config,
    }
}

/// Tune the blend on validation, apply the choice rule, and compare it with `others`.
/// Never replays a match after validation.
pub fn tune_round3(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    options: &MarginRuleOptions,
    others: &[Round2Config],
) -> Round3Report {
    let exp = experiment(players, matches, overrides, options);
    let is_doubles = doubles_slots(&exp);
    let today = todays_rule(&exp);
    let production: Vec<f64> = exp
        .production_val
        .iter()
        .map(|s| log_loss(phi_major(s.z(today.config.base.beta)), exp.a_won(s)))
        .collect();

    let row = |c: Round2Config| -> Round3Row {
        let gamma = [c.gamma_singles, c.gamma_doubles];
        let val = exp.replay_val(&c.config, Some(&c.curves));
        let p = |s: &Scored| phi_major(gamma[s.discipline] * s.z(c.config.base.beta));
        let gain_in = |years: std::ops::RangeInclusive<i32>| {
            let gains: Vec<f64> = val
                .iter()
                .zip(&production)
                .filter(|(s, _)| {
                    years.contains(&exp.data.matches[s.idx].prepared.played_date.year())
                })
                .map(|(s, base)| base - log_loss(p(s), exp.a_won(s)))
                .collect();
            gains.iter().sum::<f64>() / gains.len().max(1) as f64
        };
        let gain = today.val_log_loss - c.val_log_loss;
        let (early, late) = (gain_in(2021..=2022), gain_in(2023..=2024));
        Round3Row {
            gain,
            gain_2021_2022: early,
            gain_2023_2024: late,
            upsets: UpsetCheck::new(val.iter().map(|s| (p(s), exp.a_won(s)))),
            meets_marks: gain >= MIN_GAIN && c.val_ece <= today.val_ece + 1e-9,
            not_getting_worse: late >= early - MIN_GAIN,
            validation: score(
                &exp,
                &c,
                exp.val_end,
                exp.val_from,
                &exp.production_val,
                &is_doubles,
            ),
            config: c,
        }
    };

    let lambdas: Vec<f64> = (5..=25).map(|i| f64::from(i) / 10.0).collect();
    let points: Vec<(f64, f64)> = TAUS
        .iter()
        .flat_map(|&t| lambdas.iter().map(move |&l| (t, l)))
        .collect();
    let scores = parallel_map(&points, |&(tau, lambda)| {
        exp.by_discipline(&exp.fit(&blend(tau, lambda, None)))
    });
    let doubles = exp.production_val.iter().filter(|s| s.discipline == 1);
    let share = doubles.count() as f64 / exp.production_val.len().max(1) as f64;
    let configs: Vec<MarginRuleConfig> = TAUS
        .iter()
        .map(|&tau| {
            let best = |of: &dyn Fn([f64; 2]) -> f64| -> (f64, f64) {
                points
                    .iter()
                    .zip(&scores)
                    .filter(|(p, _)| p.0 == tau)
                    .map(|(p, s)| (p.1, of(*s)))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .expect("every tau has a grid")
            };
            let shared = best(&|s| (1.0 - share) * s[0] + share * s[1]);
            let (singles, doubles) = (best(&|s| s[0]), best(&|s| s[1]));
            let split = (1.0 - share) * singles.1 + share * doubles.1;
            if split <= shared.1 - MIN_LAMBDA_SPLIT_GAIN {
                blend(tau, singles.0, Some(doubles.0))
            } else {
                blend(tau, shared.0, None)
            }
        })
        .collect();
    let blends = parallel_map(&configs, |c| {
        row(describe(&exp, format!("blend tau={}", c.tau), c))
    });

    let mut compared = vec![today.clone(), describe(&exp, "round 1".into(), &round1_c())];
    compared.extend(others.iter().cloned());
    let compared: Vec<Round3Row> = compared.into_iter().map(row).collect();

    let eligible = |r: &&Round3Row, calibrated: &dyn Fn(&Round3Row) -> bool| {
        r.meets_marks && calibrated(r) && r.not_getting_worse && r.config.config.tau >= MIN_TAU
    };
    let marked = |r: &Round3Row| r.meets_marks && r.upsets.passes();
    let used_ratio_instead = !blends.iter().any(marked);
    let todays_ratio = compared[0].upsets.ratio();
    let left: Vec<&Round3Row> = blends
        .iter()
        .filter(|r| {
            eligible(r, &|r| {
                if used_ratio_instead {
                    r.upsets.ratio() <= todays_ratio
                } else {
                    r.upsets.passes()
                }
            })
        })
        .collect();
    let best = left
        .iter()
        .map(|r| r.config.val_log_loss)
        .fold(f64::INFINITY, f64::min);
    let chosen = left
        .iter()
        .filter(|r| r.config.val_log_loss <= best + TAU_TOLERANCE)
        .max_by(|a, b| a.config.config.tau.total_cmp(&b.config.config.tau))
        .map(|r| r.config.name.clone());
    Round3Report {
        compared,
        blends,
        sweep: points
            .iter()
            .zip(&scores)
            .map(|(p, s)| (p.0, p.1, s[0], s[1]))
            .collect(),
        used_ratio_instead,
        chosen,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upset_check_flags_only_more_upsets_than_predicted() {
        // 1,000 favorites at 99.5%: 5 upsets expected, about 8.7 allowed.
        let check = |upsets: usize| {
            UpsetCheck::new((0..1000).map(|i| {
                (
                    if i % 2 == 0 { 0.995 } else { 0.005 },
                    (i % 2 == 0) == (i >= upsets),
                )
            }))
        };
        assert_eq!((check(5).favorites, check(5).upsets), (1000, 5));
        assert!((check(5).expected - 5.0).abs() < 1e-9);
        assert!(check(8).passes());
        assert!(!check(9).passes());
        // Favorites below 99% are not counted.
        assert_eq!(UpsetCheck::new([(0.98, false)].into_iter()).favorites, 0);
    }
}
