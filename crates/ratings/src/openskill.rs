use chrono::NaiveDate;
use domain::OpenSkillConfig;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, SQRT_2};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rating {
    pub mu: f64,
    pub sigma: f64,
}

impl Rating {
    pub fn new(mu: f64, sigma: f64) -> Self {
        Self { mu, sigma }
    }

    pub fn default_newcomer(config: &OpenSkillConfig) -> Self {
        Self {
            mu: config.mu,
            sigma: config.sigma,
        }
    }

    pub fn international_prior(config: &OpenSkillConfig) -> Self {
        Self {
            mu: config.international_mu,
            sigma: config.international_sigma,
        }
    }

    /// Starting rating for a player with no rated matches on a ladder.
    pub fn prior(is_international: bool, config: &OpenSkillConfig) -> Self {
        if is_international {
            Self::international_prior(config)
        } else {
            Self::default_newcomer(config)
        }
    }
}

/// Grow `σ` for the time elapsed between a player's last rated match and `target_date`:
/// `σ' = min(prior_sigma, sqrt(σ² + annual_tau² / 365.25 × max(0, days − grace_days)))`.
///
/// `μ` is never changed and `σ` never shrinks. `prior_sigma` is the player's starting `σ`
/// (see [`Rating::prior`]), so inactivity never makes a player less certain than a newcomer.
pub fn apply_inactivity_sigma_growth(
    rating: Rating,
    prior_sigma: f64,
    last_match_date: Option<NaiveDate>,
    target_date: NaiveDate,
    config: &OpenSkillConfig,
) -> Rating {
    let Some(last) = last_match_date else {
        return rating;
    };
    let effective_days = (target_date - last).num_days() - i64::from(config.sigma_decay_grace_days);
    if effective_days <= 0 || config.sigma_decay_annual_tau <= 0.0 {
        return rating;
    }
    let daily_variance = config.sigma_decay_annual_tau.powi(2) / 365.25;
    let grown = (rating.sigma.powi(2) + daily_variance * effective_days as f64).sqrt();
    Rating {
        mu: rating.mu,
        sigma: grown.min(prior_sigma).max(rating.sigma),
    }
}

/// Standard normal CDF: Φ(x) = 0.5 * (1 + erf(x / sqrt(2))).
pub fn phi_major(x: f64) -> f64 {
    0.5 * (1.0 + libm::erf(x / SQRT_2))
}

/// Standard normal PDF: φ(x) = exp(-x^2 / 2) / sqrt(2π).
fn phi_minor(x: f64) -> f64 {
    (-0.5 * x * x).exp() / (2.0 * PI).sqrt()
}

/// Inverse standard normal CDF Φ⁻¹(p), Peter Acklam's rational approximation
/// refined with one Halley step to full f64 machine precision.
pub fn phi_major_inverse(p: f64) -> f64 {
    if p <= 0.0 {
        return f64::NEG_INFINITY;
    }
    if p >= 1.0 {
        return f64::INFINITY;
    }
    if (p - 0.5).abs() < f64::EPSILON {
        return 0.0;
    }

    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239e0,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838e0,
        -2.549_732_539_343_734e0,
        4.374_664_141_464_968e0,
        2.938_163_982_698_783e0,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996e0,
        3.754_408_661_907_416e0,
    ];

    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    let mut x = if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };

    // One Halley refinement step for full IEEE-754 precision (guarded against extreme-tail PDF underflow)
    let pdf = phi_minor(x);
    if pdf > 0.0 {
        let e = phi_major(x) - p;
        let u = e / pdf;
        x -= u / (1.0 + 0.5 * x * u);
    }
    x
}

/// Conservative display ordinal: `target + alpha * (mu - z * sigma)`.
pub fn ordinal(r: Rating, config: &OpenSkillConfig) -> f64 {
    config.ordinal_target + config.ordinal_alpha * (r.mu - config.ordinal_z * r.sigma)
}

fn margin_factor(scores: &[f64], i: usize, margin: f64) -> f64 {
    let n = scores.len();
    if n <= 1 {
        return 1.0;
    }
    let si = scores[i];
    let mut acc = 0.0;
    for (j, &sj) in scores.iter().enumerate() {
        if j != i {
            let abs_diff = (si - sj).abs();
            acc += (abs_diff - margin).max(0.0).ln_1p();
        }
    }
    1.0 + acc / ((n - 1) as f64)
}

/// OpenSkill v5.2.0 Plackett-Luce `rate()` implementation.
///
/// - `teams`: slice of teams (each team is 1 player for singles or 2 for doubles)
/// - `ranks`: lower rank means better placement (e.g. `[1, 2]` if team 0 won, `[2, 1]` if team 1 won)
/// - `scores`: optional team scores (e.g. `[10.0, 10.0 - 10.0 * avg_margin]`) for margin amplification
/// - `config`: OpenSkill hyperparameters (`beta`, `tau`, `kappa`, `limit_sigma`, `margin`)
pub fn rate_plackett_luce(
    teams: &[Vec<Rating>],
    ranks: &[usize],
    scores: Option<&[f64]>,
    config: &OpenSkillConfig,
) -> Vec<Vec<Rating>> {
    assert_eq!(teams.len(), ranks.len());
    let n = teams.len();
    let tau_sq = config.tau * config.tau;
    let beta_sq = config.beta * config.beta;

    // Step 1: Apply pre-match tau dynamics to every player's sigma
    let processed: Vec<Vec<Rating>> = teams
        .iter()
        .map(|team| {
            team.iter()
                .map(|p| Rating {
                    mu: p.mu,
                    sigma: (p.sigma * p.sigma + tau_sq).sqrt(),
                })
                .collect()
        })
        .collect();

    // Step 2: Sort teams by rank ascending (preserving original indices for unwinding)
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| ranks[i]);

    let ordered_teams: Vec<&Vec<Rating>> = order.iter().map(|&i| &processed[i]).collect();
    let ordered_raw_ranks: Vec<usize> = order.iter().map(|&i| ranks[i]).collect();

    // Compute dense tie-aware ranks matching openskill.js `rankings()`
    let mut dense_ranks = vec![0usize; n];
    let mut s = 0usize;
    for j in 0..n {
        if j > 0 && ordered_raw_ranks[j - 1] < ordered_raw_ranks[j] {
            s = j;
        }
        dense_ranks[j] = s;
    }

    // Aggregate team mu and sigma_sq
    let mut team_mu = vec![0.0_f64; n];
    let mut team_sig_sq = vec![0.0_f64; n];
    for (i, team) in ordered_teams.iter().enumerate() {
        for p in *team {
            team_mu[i] += p.mu;
            team_sig_sq[i] += p.sigma * p.sigma;
        }
    }

    // c = sqrt(sum_q (sigma_q^2 + beta^2))
    let c = team_sig_sq
        .iter()
        .map(|&s2| s2 + beta_sq)
        .sum::<f64>()
        .sqrt();

    // Optional pairwiseMargin adjustment (for completeness; false by default)
    let adjusted_mus: Vec<f64> = if config.pairwise_margin {
        if let (Some(sc), Some(margin)) = (scores, config.margin) {
            if margin > 0.0 && sc.len() == n {
                let ordered_sc: Vec<f64> = order.iter().map(|&i| sc[i]).collect();
                (0..n)
                    .map(|i| {
                        let mut sum_terms = 0.0;
                        let mut count = 0usize;
                        for q in 0..n {
                            if q == i {
                                continue;
                            }
                            let diff = (ordered_sc[i] - ordered_sc[q]).abs();
                            if diff > 0.0 {
                                let divisor = if diff > margin {
                                    1.0 + (diff - margin).ln_1p()
                                } else {
                                    1.0
                                };
                                sum_terms += (team_mu[q] - team_mu[i]) * (divisor - 1.0);
                                count += 1;
                            }
                        }
                        team_mu[i]
                            + if count > 0 {
                                sum_terms / (count as f64)
                            } else {
                                0.0
                            }
                    })
                    .collect()
            } else {
                team_mu.clone()
            }
        } else {
            team_mu.clone()
        }
    } else {
        team_mu.clone()
    };

    // sumQ[q] = sum_{i: dense_ranks[i] >= dense_ranks[q]} exp((adjusted_mus[i] - max_mu) / c)
    // Subtracting max_mu is mathematically identical in ratios exp_mu_c[i] / sum_q[q] and prevents f64 overflow on tiny beta.
    let max_mu = adjusted_mus
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let exp_mu_c: Vec<f64> = adjusted_mus
        .iter()
        .map(|&m| ((m - max_mu) / c).exp())
        .collect();
    let sum_q: Vec<f64> = (0..n)
        .map(|q| {
            (0..n)
                .filter(|&i| dense_ranks[i] >= dense_ranks[q])
                .map(|i| exp_mu_c[i])
                .sum::<f64>()
        })
        .collect();

    // A[q] = count of teams sharing rank with q
    let tie_counts: Vec<f64> = (0..n)
        .map(|i| dense_ranks.iter().filter(|&&r| r == dense_ranks[i]).count() as f64)
        .collect();

    // Step 3: Plackett-Luce updates per ordered team
    let mut ordered_out: Vec<Vec<Rating>> = Vec::with_capacity(n);
    for i in 0..n {
        let mut omega_sum = 0.0;
        let mut delta_sum = 0.0;
        for q in 0..n {
            if dense_ranks[q] > dense_ranks[i] {
                continue;
            }
            let quotient = exp_mu_c[i] / sum_q[q];
            omega_sum += (if i == q { 1.0 - quotient } else { -quotient }) / tie_counts[q];
            delta_sum += (quotient * (1.0 - quotient)) / tie_counts[q];
        }

        let i_sig_sq = team_sig_sq[i];
        let i_gamma = i_sig_sq.sqrt() / c;
        let i_omega = omega_sum * (i_sig_sq / c);
        let i_delta = delta_sum * (i_sig_sq / (c * c)) * i_gamma;

        let updated_team = ordered_teams[i]
            .iter()
            .map(|p| {
                if i_sig_sq <= f64::EPSILON {
                    return *p;
                }
                let sig_sq = p.sigma * p.sigma;
                let mu_new = p.mu + (sig_sq / i_sig_sq) * i_omega;
                let sigma_new = p.sigma
                    * (1.0 - (sig_sq / i_sig_sq) * i_delta)
                        .max(config.kappa)
                        .sqrt();
                Rating {
                    mu: mu_new,
                    sigma: sigma_new,
                }
            })
            .collect();
        ordered_out.push(updated_team);
    }

    // Step 4: Unwind back to original team order
    let mut result: Vec<Vec<Rating>> = vec![Vec::new(); n];
    for (ordered_idx, &orig_idx) in order.iter().enumerate() {
        result[orig_idx] = std::mem::take(&mut ordered_out[ordered_idx]);
    }

    // Step 5: Post-model margin amplification (openskill.js v5.2.0 default when !pairwiseMargin)
    if !config.pairwise_margin
        && let (Some(sc), Some(margin)) = (scores, config.margin)
        && margin > 0.0
        && sc.len() == n
    {
        for (i, team) in result.iter_mut().enumerate() {
            let factor = margin_factor(sc, i, margin);
            for (k, p) in team.iter_mut().enumerate() {
                let prior_mu = processed[i][k].mu;
                p.mu = prior_mu + factor * (p.mu - prior_mu);
            }
        }
    }

    // Step 6: limitSigma clamp against pre-tau sigma
    if config.tau > 0.0 && config.limit_sigma {
        for (i, team) in result.iter_mut().enumerate() {
            for (j, p) in team.iter_mut().enumerate() {
                p.sigma = p.sigma.min(teams[i][j].sigma);
            }
        }
    }

    result
}

/// OpenSkill v5.2.0 `predictWin` (default `pairwiseBeta = false`).
pub fn predict_win(teams: &[Vec<Rating>], config: &OpenSkillConfig) -> Vec<f64> {
    let n = teams.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![1.0];
    }

    let beta_sq = config.beta * config.beta;
    let team_stats: Vec<(f64, f64)> = teams
        .iter()
        .map(|team| {
            let mu: f64 = team.iter().map(|p| p.mu).sum();
            let sig_sq: f64 = team.iter().map(|p| p.sigma * p.sigma).sum();
            (mu, sig_sq)
        })
        .collect();

    let denom = ((n * (n - 1)) as f64) / 2.0;
    let mut acc = vec![0.0_f64; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let (mu_a, sig_sq_a) = team_stats[i];
            let (mu_b, sig_sq_b) = team_stats[j];
            let p = phi_major((mu_a - mu_b) / ((n as f64) * beta_sq + sig_sq_a + sig_sq_b).sqrt());
            acc[i] += p;
            acc[j] += 1.0 - p;
        }
    }
    for v in &mut acc {
        *v /= denom;
    }
    acc
}

/// OpenSkill v5.2.0 `predictDraw` (match competitiveness / quality score, default `pairwiseBeta = false`).
pub fn predict_draw(teams: &[Vec<Rating>], config: &OpenSkillConfig) -> f64 {
    let n = teams.len();
    if n < 2 {
        return 1.0;
    }
    let total_players: usize = teams.iter().map(|t| t.len()).sum();
    if total_players == 0 {
        return 0.0;
    }

    let total_f = total_players as f64;
    let draw_prob = 1.0 / total_f;
    let draw_margin = total_f.sqrt() * config.beta * phi_major_inverse((1.0 + draw_prob) / 2.0);
    let beta_variance = total_f * config.beta * config.beta;

    let team_stats: Vec<(f64, f64)> = teams
        .iter()
        .map(|team| {
            let mu: f64 = team.iter().map(|p| p.mu).sum();
            let sig_sq: f64 = team.iter().map(|p| p.sigma * p.sigma).sum();
            (mu, sig_sq)
        })
        .collect();

    let mut total = 0.0;
    let mut count = 0usize;
    for i in 0..n {
        for j in (i + 1)..n {
            let (mu_a, sig_sq_a) = team_stats[i];
            let (mu_b, sig_sq_b) = team_stats[j];
            let shared_denom = (beta_variance + sig_sq_a + sig_sq_b).sqrt();
            total += phi_major((draw_margin - mu_a + mu_b) / shared_denom)
                - phi_major((mu_b - mu_a - draw_margin) / shared_denom);
            count += 1;
        }
    }
    total / (count as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
        let diff = (actual - expected).abs();
        assert!(
            diff < tol,
            "{label}: expected {expected:.12}, got {actual:.12} (diff {diff:.3e} >= {tol:.3e})"
        );
    }

    /// Golden vectors generated directly from `openskill@5.2.0` (`philihp/openskill.js`).
    #[test]
    fn golden_vectors_match_openskill_v5_2_0_within_1e_6() {
        let cfg = OpenSkillConfig::stock_v5_2_0();
        let tol = 1e-6;

        let r1 = Rating::default_newcomer(&cfg);
        let r2 = Rating::default_newcomer(&cfg);
        let r_intl = Rating::international_prior(&cfg);
        let r_vet1 = Rating::new(30.5, 3.2);
        let r_vet2 = Rating::new(27.1, 4.5);
        let r_vet3 = Rating::new(28.8, 2.9);
        let r_vet4 = Rating::new(24.0, 5.1);

        // 1. Ordinal
        assert_close(ordinal(r1, &cfg), 1500.0, tol, "newcomer_ordinal");
        assert_close(
            ordinal(Rating::new(25.0, 2.0), &cfg),
            1880.0,
            tol,
            "settled_ordinal",
        );

        // 2. 1v1 pure W/L
        let s1 = rate_plackett_luce(&[vec![r1], vec![r2]], &[1, 2], None, &cfg);
        assert_close(s1[0][0].mu, 27.635389493140497, tol, "s1 winner mu");
        assert_close(s1[0][0].sigma, 8.06590141354368, tol, "s1 winner sigma");
        assert_close(s1[1][0].mu, 22.364610506859503, tol, "s1 loser mu");
        assert_close(s1[1][0].sigma, 8.06590141354368, tol, "s1 loser sigma");

        // 3. 1v1 close margin (21-17 -> diff = 1.9048 <= 2.5 -> factor 1.0)
        let close_scores = [10.0, 10.0 - 10.0 * ((21.0 - 17.0) / 21.0)];
        let s2 = rate_plackett_luce(
            &[vec![r_vet1], vec![r_vet2]],
            &[1, 2],
            Some(&close_scores),
            &cfg,
        );
        assert_close(s2[0][0].mu, 31.002789933140054, tol, "s2 winner mu");
        assert_close(s2[0][0].sigma, 3.177152221121453, tol, "s2 winner sigma");
        assert_close(s2[1][0].mu, 26.106046358691252, tol, "s2 loser mu");
        assert_close(s2[1][0].sigma, 4.4066062753174995, tol, "s2 loser sigma");

        // 4. 1v1 blowout margin (21-7 -> diff = 6.6667 > 2.5 -> amplified mu, unchanged sigma)
        let blowout_scores = [10.0, 10.0 - 10.0 * ((21.0 - 7.0) / 21.0)];
        let s3 = rate_plackett_luce(
            &[vec![r_vet1], vec![r_vet2]],
            &[1, 2],
            Some(&blowout_scores),
            &cfg,
        );
        assert_close(s3[0][0].mu, 31.82848550635071, tol, "s3 winner mu");
        assert_close(s3[0][0].sigma, 3.177152221121453, tol, "s3 winner sigma");
        assert_close(s3[1][0].mu, 24.473748121374246, tol, "s3 loser mu");
        assert_close(s3[1][0].sigma, 4.4066062753174995, tol, "s3 loser sigma");

        // 5. 2v2 upset doubles with margin
        let d_scores = [10.0, 10.0 - 10.0 * 0.45];
        let s4 = rate_plackett_luce(
            &[vec![r_vet2, r_vet4], vec![r_vet1, r_vet3]],
            &[1, 2],
            Some(&d_scores),
            &cfg,
        );
        assert_close(s4[0][0].mu, 30.05759392249278, tol, "s4 t0p0 mu");
        assert_close(s4[0][0].sigma, 4.434152103018612, tol, "s4 t0p0 sigma");
        assert_close(s4[0][1].mu, 27.798576679802483, tol, "s4 t0p1 mu");
        assert_close(s4[0][1].sigma, 5.003505648052464, tol, "s4 t0p1 sigma");
        assert_close(s4[1][0].mu, 29.003905626234673, tol, "s4 t1p0 mu");
        assert_close(s4[1][0].sigma, 3.1859399597526252, tol, "s4 t1p0 sigma");
        assert_close(s4[1][1].mu, 27.571092856421615, tol, "s4 t1p1 mu");
        assert_close(s4[1][1].sigma, 2.8899270937612536, tol, "s4 t1p1 sigma");

        // 6. International experienced prior
        let intl_scores = [10.0, 10.0 - 10.0 * 0.35];
        let s5 = rate_plackett_luce(&[vec![r1], vec![r_intl]], &[1, 2], Some(&intl_scores), &cfg);
        assert_close(s5[0][0].mu, 31.39262506832464, tol, "s5 usab winner mu");
        assert_close(
            s5[0][0].sigma,
            7.993509681688884,
            tol,
            "s5 usab winner sigma",
        );
        assert_close(s5[1][0].mu, 28.685755326541017, tol, "s5 intl loser mu");
        assert_close(
            s5[1][0].sigma,
            5.910313945931433,
            tol,
            "s5 intl loser sigma",
        );

        // 7. limitSigma prevents sigma increase on expected blowout
        let s6 = rate_plackett_luce(
            &[vec![Rating::new(35.0, 1.0)], vec![Rating::new(10.0, 1.0)]],
            &[1, 2],
            None,
            &cfg,
        );
        assert_close(s6[0][0].mu, 35.002643349195914, tol, "s6 mu");
        assert_close(s6[0][0].sigma, 1.0, tol, "s6 limit_sigma winner");
        assert_close(s6[1][0].mu, 9.997356650804084, tol, "s6 loser mu");
        assert_close(s6[1][0].sigma, 1.0, tol, "s6 limit_sigma loser");

        // 8. predictWin & predictDraw (1v1 and 2v2)
        let pw1 = predict_win(&[vec![r_vet1], vec![r_vet2]], &cfg);
        assert_close(pw1[0], 0.6631338989778527, tol, "predict_win 1v1[0]");
        assert_close(pw1[1], 0.3368661010221473, tol, "predict_win 1v1[1]");

        let pd1 = predict_draw(&[vec![r_vet1], vec![r_vet2]], &cfg);
        assert_close(pd1, 0.34778757637081825, tol, "predict_draw 1v1");

        let pw2 = predict_win(&[vec![r_vet1, r_vet2], vec![r_vet3, r_vet4]], &cfg);
        assert_close(pw2[0], 0.6847009215892853, tol, "predict_win 2v2[0]");
        assert_close(pw2[1], 0.3152990784107147, tol, "predict_win 2v2[1]");

        let pd2 = predict_draw(&[vec![r_vet1, r_vet2], vec![r_vet3, r_vet4]], &cfg);
        assert_close(pd2, 0.1665542593354028, tol, "predict_draw 2v2");
    }

    #[test]
    fn inactivity_growth_respects_grace_cap_and_monotonicity() {
        let cfg = OpenSkillConfig {
            sigma_decay_annual_tau: 4.0,
            sigma_decay_grace_days: 30,
            ..OpenSkillConfig::production_v1_0_0()
        };
        let last = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let r = Rating::new(31.0, 5.0);
        let after = |days: i64, sigma0: f64| {
            let target = last + chrono::Duration::days(days);
            apply_inactivity_sigma_growth(r, sigma0, Some(last), target, &cfg)
        };

        // No change on the same day, within the grace period, before the last match,
        // without a last match, or with decay disabled.
        for days in [-5, 0, 1, 30] {
            assert_eq!(after(days, cfg.sigma), r);
        }
        let far = last + chrono::Duration::days(900);
        assert_eq!(
            apply_inactivity_sigma_growth(r, cfg.sigma, None, far, &cfg),
            r
        );
        let v1 = OpenSkillConfig::production_v1_0_0();
        assert_eq!(
            apply_inactivity_sigma_growth(r, v1.sigma, Some(last), far, &v1),
            r
        );

        // Exact value after the grace period, with μ untouched.
        let grown = after(130, cfg.sigma);
        assert_eq!(grown.mu, r.mu);
        assert_close(
            grown.sigma,
            (25.0_f64 + 16.0 / 365.25 * 100.0).sqrt(),
            1e-12,
            "grown sigma",
        );

        // Never decreases with time and stops at the player's own prior.
        let mut prev = r.sigma;
        for days in 0..3000 {
            let s = after(days, cfg.sigma).sigma;
            assert!(s >= prev && s <= cfg.sigma);
            prev = s;
        }
        assert_eq!(prev, cfg.sigma);
        assert_eq!(after(3000, 6.0).sigma, 6.0);
        assert_eq!(after(3000, 4.0).sigma, r.sigma);
    }

    #[test]
    fn config_hash_changes_with_each_inactivity_parameter() {
        let base = OpenSkillConfig::production_v1_0_0();
        let tau = OpenSkillConfig {
            sigma_decay_annual_tau: 3.0,
            ..base.clone()
        };
        let grace = OpenSkillConfig {
            sigma_decay_grace_days: 30,
            ..base.clone()
        };
        assert_ne!(base.config_hash_sha256(), tau.config_hash_sha256());
        assert_ne!(base.config_hash_sha256(), grace.config_hash_sha256());
        assert_ne!(tau.config_hash_sha256(), grace.config_hash_sha256());
    }

    #[test]
    fn rank_2_1_unwinds_identically_to_rank_1_2() {
        let cfg = OpenSkillConfig::default();
        let a = Rating::new(28.0, 4.0);
        let b = Rating::new(26.0, 5.0);
        let sc_ab = [10.0, 6.0];
        let sc_ba = [6.0, 10.0];

        let r_ab = rate_plackett_luce(&[vec![a], vec![b]], &[1, 2], Some(&sc_ab), &cfg);
        let r_ba = rate_plackett_luce(&[vec![b], vec![a]], &[2, 1], Some(&sc_ba), &cfg);

        assert_close(r_ab[0][0].mu, r_ba[1][0].mu, 1e-12, "unwind winner mu");
        assert_close(
            r_ab[0][0].sigma,
            r_ba[1][0].sigma,
            1e-12,
            "unwind winner sigma",
        );
        assert_close(r_ab[1][0].mu, r_ba[0][0].mu, 1e-12, "unwind loser mu");
        assert_close(
            r_ab[1][0].sigma,
            r_ba[0][0].sigma,
            1e-12,
            "unwind loser sigma",
        );
    }

    #[test]
    fn extreme_beta_and_zero_sigma_stay_finite() {
        let cfg = OpenSkillConfig {
            beta: 0.001,
            tau: 0.0,
            ..Default::default()
        };

        let tiny_beta = rate_plackett_luce(
            &[
                vec![Rating::new(200.0, 2.0)],
                vec![Rating::new(-100.0, 2.0)],
            ],
            &[1, 2],
            None,
            &cfg,
        );
        for team in &tiny_beta {
            for r in team {
                assert!(r.mu.is_finite(), "mu overflowed/NaN: {}", r.mu);
                assert!(r.sigma.is_finite(), "sigma overflowed/NaN: {}", r.sigma);
            }
        }

        let zero_sigma = rate_plackett_luce(
            &[vec![Rating::new(25.0, 0.0)], vec![Rating::new(25.0, 5.0)]],
            &[1, 2],
            None,
            &cfg,
        );
        assert_eq!(zero_sigma[0][0].mu, 25.0);
        assert_eq!(zero_sigma[0][0].sigma, 0.0);
        assert!(zero_sigma[1][0].mu.is_finite());
        assert!(zero_sigma[1][0].sigma.is_finite());
    }

    #[test]
    fn production_v2_0_0_is_default_and_winning_never_lowers_ordinal() {
        let v2 = OpenSkillConfig::production_v2_0_0();
        assert_eq!(OpenSkillConfig::default(), v2);
        assert_eq!((v2.margin, v2.beta, v2.tau), (Some(3.5), 8.0, 0.0));
        assert_eq!(v2.sigma_decay_annual_tau, 6.0);
        assert_eq!(v2.sigma_decay_grace_days, 30);
        assert!(v2.limit_sigma);
        assert_ne!(
            v2.config_hash_sha256(),
            OpenSkillConfig::production_v1_0_0().config_hash_sha256()
        );

        let last = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let back = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        for (mu, sigma) in [(36.0, 5.0), (25.0, 7.0), (15.0, 8.0)] {
            let rested = apply_inactivity_sigma_growth(
                Rating::new(mu, sigma),
                v2.sigma,
                Some(last),
                back,
                &v2,
            );
            assert!(rested.sigma > sigma && rested.sigma <= v2.sigma);
            let out = rate_plackett_luce(
                &[vec![rested], vec![Rating::new(20.0, 6.0)]],
                &[1, 2],
                None,
                &v2,
            );
            assert!(out[0][0].sigma <= rested.sigma);
            assert!(ordinal(out[0][0], &v2) >= ordinal(rested, &v2));
        }
    }

    #[test]
    fn production_v1_0_0_config_invariants_and_hash_distinct_from_stock() {
        let prod = OpenSkillConfig::production_v1_0_0();
        let stock = OpenSkillConfig::stock_v5_2_0();

        assert_eq!(prod.sigma_decay_annual_tau, 0.0);
        assert_eq!(stock.sigma_decay_annual_tau, 0.0);
        assert_eq!(prod.beta, 9.0);
        assert_eq!(prod.tau, 0.5);
        assert_eq!(prod.margin, Some(2.5));
        assert!(prod.limit_sigma);
        assert_eq!(prod.international_mu, 25.0);
        assert!((prod.international_sigma - 25.0 / 3.0).abs() < 1e-12);
        assert_ne!(prod.config_hash_sha256(), stock.config_hash_sha256());
        assert_eq!(prod.config_hash_sha256().len(), 64);

        // Verify limit_sigma monotonicity holds under production config (winning never lowers ordinal)
        let strong = Rating::new(36.0, 1.5);
        let weak = Rating::new(15.0, 2.0);
        let updated = rate_plackett_luce(&[vec![strong], vec![weak]], &[1, 2], None, &prod);
        assert!(updated[0][0].sigma <= strong.sigma);
        assert!(ordinal(updated[0][0], &prod) >= ordinal(strong, &prod));
    }
}
