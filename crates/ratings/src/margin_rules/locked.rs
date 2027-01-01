//! The three versions locked at the end of Milestone 4 (`docs/SPEC.md` Section 11.10), judged once
//! against today's rule on matches played after the lock.

use super::round2::{doubles_slots, experiment, score};
use super::*;

/// Thousandths left out on each side of the interval against today's rule: 95% shared by three
/// versions.
const SHARED_TAIL: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedVersions {
    /// Only matches played after this day are scored.
    pub cutoff: NaiveDate,
    /// Scored matches to wait for. Nothing but the count is reported before that.
    pub matches_needed: usize,
    /// Today's rule, then the three versions, in the order that settles a tie.
    pub versions: Vec<Round2Config>,
}

/// A paired Log-Loss difference, resampling whole match days.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDifference {
    pub better: String,
    pub than: String,
    /// 95% interval.
    pub gain: ConfidenceInterval,
    /// The stricter interval the verdict uses against today's rule.
    pub strict_low: f64,
    pub standard_error: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionResult {
    pub name: String,
    pub result: Round2Split,
    pub upsets: UpsetCheck,
    pub passes: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedScores {
    pub matches: usize,
    pub match_days: usize,
    pub first_day: NaiveDate,
    pub last_day: NaiveDate,
    pub versions: Vec<VersionResult>,
    pub differences: Vec<PairedDifference>,
    /// By the rule in the spec. `None` if no version passes.
    pub winner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedReport {
    pub cutoff: NaiveDate,
    pub newest_match: Option<NaiveDate>,
    pub new_rated_matches: usize,
    pub scored_matches: usize,
    pub matches_needed: usize,
    /// Empty until enough matches have been played.
    pub scores: Option<LockedScores>,
}

/// Score `versions` on the matches from `from` up to index `until`.
fn judge(
    exp: &Experiment,
    versions: &[Round2Config],
    from: NaiveDate,
    until: usize,
) -> LockedScores {
    let date = |s: &Scored| exp.data.matches[s.idx].prepared.played_date;
    let is_doubles = doubles_slots(exp);
    let runs: Vec<(Vec<Scored>, Vec<f64>)> = parallel_map(versions, |c| {
        let mut scored = replay(&exp.data, &c.config, Some(&c.curves), exp.warmup, until);
        scored.retain(|s| date(s) >= from);
        let gamma = [c.gamma_singles, c.gamma_doubles];
        let p = scored
            .iter()
            .map(|s| phi_major(gamma[s.discipline] * s.z(c.config.base.beta)))
            .collect();
        (scored, p)
    });
    let baseline = &runs[0].0;
    let days: Vec<NaiveDate> = baseline.iter().map(date).collect();

    let difference = |better: usize, than: usize| {
        let mut groups: Vec<(f64, usize)> = Vec::new();
        for (i, s) in baseline.iter().enumerate() {
            if i == 0 || days[i] != days[i - 1] {
                groups.push((0.0, 0));
            }
            let won = exp.a_won(s);
            let group = groups.last_mut().expect("just pushed");
            group.0 += log_loss(runs[than].1[i], won) - log_loss(runs[better].1[i], won);
            group.1 += 1;
        }
        // Spread of day totals around the mean gain, for a mean over all matches.
        let n: usize = groups.iter().map(|g| g.1).sum();
        let gain = bootstrap(&groups);
        let squares: f64 = groups
            .iter()
            .map(|g| (g.0 - gain.mean * g.1 as f64).powi(2))
            .sum();
        PairedDifference {
            better: versions[better].name.clone(),
            than: versions[than].name.clone(),
            strict_low: bootstrap_at(&groups, SHARED_TAIL).low,
            standard_error: squares.sqrt() / n.max(1) as f64,
            gain,
        }
    };
    let pairs: Vec<(usize, usize)> = (1..versions.len())
        .flat_map(|i| (0..i).map(move |j| (i, j)))
        .collect();
    let differences = parallel_map(&pairs, |&(i, j)| difference(i, j));

    let mut results: Vec<VersionResult> = parallel_map(versions, |c| {
        let i = versions
            .iter()
            .position(|v| v.name == c.name)
            .expect("from the same list");
        VersionResult {
            name: c.name.clone(),
            result: score(exp, c, until, from, baseline, &is_doubles),
            upsets: UpsetCheck::new(
                runs[i]
                    .1
                    .iter()
                    .zip(baseline)
                    .map(|(&p, s)| (p, exp.a_won(s))),
            ),
            passes: false,
        }
    });
    let today = results[0].clone();
    let ece = |r: &VersionResult| r.result.split.metrics.overall.ece;
    for (r, d) in results.iter_mut().skip(1).zip(
        pairs
            .iter()
            .zip(&differences)
            .filter(|(p, _)| p.1 == 0)
            .map(|(_, d)| d),
    ) {
        r.passes = d.gain.mean >= 0.002
            && d.strict_low > 0.0
            && ece(r) <= ece(&today) + 1e-9
            && (r.upsets.passes() || r.upsets.ratio() <= today.upsets.ratio());
    }
    let loss = |i: usize| results[i].result.split.metrics.overall.log_loss;
    let passing: Vec<usize> = (1..results.len()).filter(|&i| results[i].passes).collect();
    let best = passing
        .iter()
        .copied()
        .min_by(|&a, &b| loss(a).total_cmp(&loss(b)));
    // The first listed version that the best one does not clearly beat.
    let winner = best.and_then(|b| {
        passing
            .iter()
            .copied()
            .find(|&i| i == b || difference(b, i).gain.low <= 0.0)
    });
    LockedScores {
        matches: baseline.len(),
        match_days: days.iter().collect::<std::collections::BTreeSet<_>>().len(),
        first_day: *days.first().expect("there are matches"),
        last_day: *days.last().expect("there are matches"),
        winner: winner.map(|i| results[i].name.clone()),
        versions: results,
        differences,
    }
}

/// Replay all history and, once enough matches have been played after the cutoff, judge the locked
/// versions on the first of them. Later matches never change which ones are judged.
pub fn judge_locked(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    options: &MarginRuleOptions,
    locked: &LockedVersions,
) -> LockedReport {
    let exp = experiment(players, matches, overrides, options);
    let all = &exp.data.matches;
    let first_new = all.partition_point(|m| m.prepared.played_date <= locked.cutoff);
    let mut scored = replay(
        &exp.data,
        &locked.versions[0].config,
        None,
        exp.warmup,
        all.len(),
    );
    scored.retain(|s| s.idx >= first_new);
    let scores = (locked.matches_needed > 0)
        .then(|| scored.get(locked.matches_needed - 1))
        .flatten()
        .map(|last| {
            // Finish the match day on which the count was reached.
            let day = all[last.idx].prepared.played_date;
            let until = all.partition_point(|m| m.prepared.played_date <= day);
            let from = locked.cutoff.succ_opt().expect("valid date");
            judge(&exp, &locked.versions, from, until)
        });
    LockedReport {
        cutoff: locked.cutoff,
        newest_match: all.last().map(|m| m.prepared.played_date),
        new_rated_matches: all.len() - first_new,
        scored_matches: scored.len(),
        matches_needed: locked.matches_needed,
        scores,
    }
}

/// Judge the locked versions on validation, which they were tuned on. This only checks that the
/// code and the data still give the locked results.
pub fn rehearse_locked(
    players: &[Player],
    matches: &[MatchRecord],
    overrides: &[MatchOverride],
    options: &MarginRuleOptions,
    locked: &LockedVersions,
) -> LockedScores {
    let exp = experiment(players, matches, overrides, options);
    judge(&exp, &locked.versions, exp.val_from, exp.val_end)
}
