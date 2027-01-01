use crate::openskill::{Rating, apply_inactivity_sigma_growth, ordinal};
use chrono::NaiveDate;
use domain::{Discipline, OpenSkillConfig, Player, PlayerRating, RatingSet};
use serde::Serialize;
use std::collections::HashMap;

/// The date a rating set's live ratings are projected to: its latest rated match, capped at
/// `today`, or `today` if it has no ratings. Nobody drifts while no new matches are played.
pub fn live_as_of_date(
    ratings: &[PlayerRating],
    rating_set: RatingSet,
    today: NaiveDate,
) -> NaiveDate {
    ratings
        .iter()
        .filter(|r| r.rating_set == rating_set)
        .filter_map(|r| r.last_match_date)
        .max()
        .map_or(today, |latest| latest.min(today))
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Percentiles {
    pub p05: f64,
    pub p10: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

/// Spread of `σ` and display ordinal over a ladder's non-provisional players.
#[derive(Debug, Clone, Serialize)]
pub struct RatingDistribution {
    pub group: &'static str,
    pub players: usize,
    /// As stored after each player's last match.
    pub stored_sigma: Percentiles,
    /// After inactivity growth up to the as-of date, as shown on the site.
    pub live_sigma: Percentiles,
    pub live_ordinal: Percentiles,
    /// Share of players whose live `σ` has grown back to their starting prior.
    pub share_at_prior_sigma: f64,
}

fn percentiles(mut values: Vec<f64>) -> Percentiles {
    values.sort_by(f64::total_cmp);
    let at = |q: f64| match values.len() {
        0 => 0.0,
        n => values[((n - 1) as f64 * q).round() as usize],
    };
    Percentiles {
        p05: at(0.05),
        p10: at(0.10),
        p25: at(0.25),
        p50: at(0.50),
        p75: at(0.75),
        p90: at(0.90),
        p95: at(0.95),
        p99: at(0.99),
        max: at(1.0),
    }
}

/// Summarize a ladder's non-provisional players as of `as_of`: everyone, and only those
/// with a rated match in the last 180 days.
pub fn rating_distributions(
    players: &[Player],
    ratings: &[PlayerRating],
    rating_set: RatingSet,
    discipline: Discipline,
    as_of: NaiveDate,
    config: &OpenSkillConfig,
) -> Vec<RatingDistribution> {
    let intl: HashMap<i64, bool> = players
        .iter()
        .map(|p| (p.player_id, p.is_international))
        .collect();
    let summarize = |group: &'static str, max_idle_days: i64| {
        let mut stored_sigma = Vec::new();
        let mut live_sigma = Vec::new();
        let mut live_ordinal = Vec::new();
        let mut at_prior = 0usize;
        for r in ratings {
            let idle = r.last_match_date.map_or(0, |d| (as_of - d).num_days());
            if r.rating_set != rating_set
                || r.discipline != discipline
                || r.is_provisional
                || idle > max_idle_days
            {
                continue;
            }
            let is_intl = intl.get(&r.player_id).copied().unwrap_or(false);
            let prior_sigma = Rating::prior(is_intl, config).sigma;
            let live = apply_inactivity_sigma_growth(
                Rating::new(r.mu, r.sigma),
                prior_sigma,
                r.last_match_date,
                as_of,
                config,
            );
            stored_sigma.push(r.sigma);
            live_sigma.push(live.sigma);
            live_ordinal.push(ordinal(live, config));
            at_prior += usize::from(live.sigma >= prior_sigma - 1e-9);
        }
        let n = live_sigma.len();
        RatingDistribution {
            group,
            players: n,
            stored_sigma: percentiles(stored_sigma),
            live_sigma: percentiles(live_sigma),
            live_ordinal: percentiles(live_ordinal),
            share_at_prior_sigma: at_prior as f64 / n.max(1) as f64,
        }
    };
    vec![
        summarize("all non-provisional", i64::MAX),
        summarize("active in last 180 days", 180),
    ]
}
