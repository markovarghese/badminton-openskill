mod locked_rules;

use anyhow::{Result, anyhow};
use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use db::{DbConfig, DbConn, load_replay_inputs, run_migrations};
use domain::{Discipline, OpenSkillConfig, RatingSet, load_and_validate_csv_dir, us_central_today};
use ratings::{
    CalibrationFitReport, EvalMetrics, EvaluateOptions, EvaluationReport, MarginRuleOptions,
    MarginRuleReport, MarginRuleSplit, OpenSkillSweepEntry, RatingDistribution, Round2Config,
    SplitMetrics, TuningSweepReport, evaluate_walk_forward, fit_calibration_curves, judge_locked,
    live_as_of_date, rating_distributions, rehearse_locked, replay_ratings_in_place,
    run_margin_rule_experiment, run_tuning_sweep, score_round2, tune_round2, tune_round3,
};
use server::{ServerConfig, run_server};
use std::path::PathBuf;
use std::str::FromStr;
use sync::{
    FeathersClient, SyncOptions, recompute_ratings_in_db, reconcile_csv_dir, run_feathers_sync,
};
use tracing_subscriber::EnvFilter;

const CLI_VERSION: &str = match option_env!("APP_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser)]
#[command(
    name = "badminton-openskill",
    version = CLI_VERSION,
    about = "OpenSkill v5.2.0 badminton rankings for USAB tournaments and club play"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the read-only Axum web server backed by an in-memory RankingsCache
    Serve,
    /// Apply embedded T-SQL migrations to SQL Server / Azure SQL
    Migrate,
    /// Validate data/*.csv schemas, references, dates, and scores (used in CI)
    ValidateCsv {
        #[arg(long, default_value = "./data")]
        data_dir: PathBuf,
    },
    /// Reconcile data/*.csv into the database and recompute OpenSkill ratings
    ImportCsv {
        #[arg(long, default_value = "./data")]
        data_dir: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// Politely sync tournaments and player match histories from 16feathers.org
    Sync {
        #[arg(long)]
        force: bool,
        #[arg(long)]
        limit_tournaments: Option<usize>,
        #[arg(long)]
        limit_players: Option<usize>,
        #[arg(long, default_value = "150")]
        rolling_sweep: usize,
        #[arg(
            long,
            env = "FEATHERS_BASE_URL",
            default_value = "https://www.16feathers.org"
        )]
        base_url: String,
    },
    /// Run deterministic full OpenSkill v5.2.0 replay across all 4 ladders
    Recompute,
    /// Run walk-forward (prequential, zero-leakage) accuracy evaluation
    Evaluate {
        #[arg(long, default_value = "usab")]
        set: String,
        #[arg(long, default_value_t = 5)]
        warmup: u32,
        #[arg(long)]
        eval_from: Option<NaiveDate>,
        #[arg(long)]
        eval_to: Option<NaiveDate>,
        /// Score margin threshold (omit or pass --no-margin for pure W/L)
        #[arg(long, conflicts_with = "no_margin")]
        margin: Option<f64>,
        #[arg(long, conflicts_with = "margin")]
        no_margin: bool,
        #[arg(long)]
        tau: Option<f64>,
        #[arg(long)]
        beta: Option<f64>,
        #[arg(long)]
        no_limit_sigma: bool,
        #[arg(long)]
        intl_mu: Option<f64>,
        #[arg(long)]
        intl_sigma: Option<f64>,
        /// Annual standard deviation added to sigma during inactivity (0 disables)
        #[arg(long)]
        sigma_decay_annual_tau: Option<f64>,
        /// Days of inactivity before sigma starts growing
        #[arg(long)]
        sigma_decay_grace_days: Option<u32>,
        /// Compare current settings side-by-side against pure W/L baseline
        #[arg(long)]
        compare_wl: bool,
        /// Run the full hyperparameter tuning sweep (val 2021-2024, test 2025-2026)
        #[arg(long)]
        sweep: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Run the hyperparameter tuning sweep (Elo, stock and v1.0.0 baselines + joint grid)
    Tune {
        #[arg(long, default_value = "usab")]
        set: String,
        #[arg(long, default_value_t = 5)]
        warmup: u32,
        #[arg(long, default_value = "2021-01-01")]
        val_from: NaiveDate,
        #[arg(long, default_value = "2024-12-31")]
        val_to: NaiveDate,
        #[arg(long, default_value = "2025-01-01")]
        test_from: NaiveDate,
        #[arg(long)]
        test_to: Option<NaiveDate>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Milestone 4 experiment: compare margin-based and repeat-weighted rating rules (read-only)
    TuneMarginRules {
        #[arg(long, default_value = "usab")]
        set: String,
        #[arg(long, default_value_t = 5)]
        warmup: u32,
        #[arg(long, default_value = "2021-01-01")]
        val_from: NaiveDate,
        #[arg(long, default_value = "2024-12-31")]
        val_to: NaiveDate,
        #[arg(long, default_value = "2025-01-01")]
        test_from: NaiveDate,
        /// Also score each rule's selected config on the test split
        #[arg(long)]
        score_test: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Milestone 4 experiment, round 2: tune rule C with a per-match tau (read-only)
    TuneMarginRound2 {
        /// Score the configs in this file, written by an earlier run, on validation and test.
        /// Without it, sweep on validation and print the selected configs as JSON.
        #[arg(long)]
        score: Option<PathBuf>,
    },
    /// Milestone 4 experiment, round 3: tune rule C with round 1's scale and a per-match tau, on
    /// 2021-2024 only (read-only)
    TuneMarginRound3 {
        /// Configs to compare with, as written by round 2
        #[arg(long)]
        compare: Option<PathBuf>,
    },
    /// Milestone 4: judge the three locked rating rules against today's, once enough matches have
    /// been played after the lock date. Until then, print only the count (read-only)
    JudgeLockedRules {
        /// Check instead that code and data still give the locked results on 2021-2024
        #[arg(long)]
        check: bool,
    },
    /// Fit calibrated Best-of-3 set breakdown and game score-band curves via walk-forward pass
    Calibrate {
        #[arg(long, default_value = "usab")]
        set: String,
        #[arg(long, default_value_t = 5)]
        warmup: u32,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,mssql_tds=warn")),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Serve => {
            let db_cfg = DbConfig::from_env()?;
            let server_cfg = ServerConfig::from_env();
            run_server(db_cfg, server_cfg).await?;
        }
        Commands::Migrate => {
            let db_cfg = DbConfig::from_env()?;
            let applied = run_migrations(&db_cfg).await?;
            println!("Migrations complete ({applied} newly applied).");
        }
        Commands::ValidateCsv { data_dir } => match load_and_validate_csv_dir(&data_dir) {
            Ok(bundle) => {
                println!(
                    "CSV validation passed: {} club players, {} club matches, {} overrides (sha256={})",
                    bundle.club_players.len(),
                    bundle.club_matches.len(),
                    bundle.match_overrides.len(),
                    bundle.bundle_sha256
                );
            }
            Err(errs) => {
                for err in &errs {
                    eprintln!("ERROR: {err}");
                }
                return Err(anyhow!(
                    "CSV validation failed with {} error(s)",
                    errs.len()
                ));
            }
        },
        Commands::ImportCsv { data_dir, force } => {
            let db_cfg = DbConfig::from_env()?;
            run_migrations(&db_cfg).await?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let res =
                reconcile_csv_dir(&mut conn, &data_dir, force, &OpenSkillConfig::default()).await?;
            if res.changed {
                println!(
                    "Imported CSVs (sha256={}): {} players, {} matches, {} overrides.",
                    res.bundle_sha256,
                    res.club_players_upserted,
                    res.club_matches_upserted,
                    res.overrides_applied
                );
            } else {
                println!(
                    "CSV bundle unchanged (sha256={}); skipped.",
                    res.bundle_sha256
                );
            }
        }
        Commands::Sync {
            force,
            limit_tournaments,
            limit_players,
            rolling_sweep,
            base_url,
        } => {
            let db_cfg = DbConfig::from_env()?;
            run_migrations(&db_cfg).await?;
            let client = FeathersClient::polite(base_url)?;
            let opts = SyncOptions {
                force,
                limit_tournaments,
                limit_players,
                rolling_sweep_limit: rolling_sweep,
                known_db_mtime: None,
            };
            let report =
                run_feathers_sync(&db_cfg, &client, &opts, &OpenSkillConfig::default()).await?;
            if report.skipped_unchanged {
                println!(
                    "Sync skipped: 16feathers db-mtime ({}) unchanged.",
                    report.db_mtime
                );
            } else {
                println!(
                    "Sync complete (db_mtime={}): checked {} tournaments ({} changed), synced {} players, upserted {} matches ({} changed, {} nullified).",
                    report.db_mtime,
                    report.tournaments_checked,
                    report.tournaments_changed,
                    report.players_synced,
                    report.matches_upserted,
                    report.matches_changed,
                    report.matches_nullified
                );
            }
        }
        Commands::Recompute => {
            let db_cfg = DbConfig::from_env()?;
            run_migrations(&db_cfg).await?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let stats = recompute_ratings_in_db(&mut conn, &OpenSkillConfig::default()).await?;
            println!(
                "Recompute complete in {}ms: {} players, {} matches -> {} ratings, {} history points.",
                stats.duration_ms,
                stats.players_count,
                stats.matches_count,
                stats.ratings_count,
                stats.history_count
            );
        }
        Commands::Tune {
            set,
            warmup,
            val_from,
            val_to,
            test_from,
            test_to,
            json,
        } => {
            if val_from > val_to {
                return Err(anyhow!(
                    "--val-from ({val_from}) must be <= --val-to ({val_to})"
                ));
            }
            if let Some(tt) = test_to
                && test_from > tt
            {
                return Err(anyhow!(
                    "--test-from ({test_from}) must be <= --test-to ({tt})"
                ));
            }
            let rating_set = RatingSet::from_str(&set).map_err(|e| anyhow!(e))?;
            let db_cfg = DbConfig::from_env()?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let inputs = load_replay_inputs(&mut conn).await?;
            let report = run_tuning_sweep(
                &inputs.players,
                &inputs.matches,
                &inputs.overrides,
                rating_set,
                warmup as i32,
                val_from,
                val_to,
                test_from,
                test_to,
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_tuning_report(&report);
            }
        }
        Commands::TuneMarginRules {
            set,
            warmup,
            val_from,
            val_to,
            test_from,
            score_test,
            json,
        } => {
            if val_from > val_to || test_from <= val_to {
                return Err(anyhow!(
                    "expected --val-from <= --val-to < --test-from, got {val_from}, {val_to}, {test_from}"
                ));
            }
            let options = MarginRuleOptions {
                rating_set: RatingSet::from_str(&set).map_err(|e| anyhow!(e))?,
                warmup_matches: warmup as i32,
                val_from,
                val_to,
                test_from,
                score_test,
            };
            let db_cfg = DbConfig::from_env()?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let inputs = load_replay_inputs(&mut conn).await?;
            let report = run_margin_rule_experiment(
                &inputs.players,
                &inputs.matches,
                &inputs.overrides,
                &options,
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_margin_rule_report(&report);
            }
        }
        Commands::TuneMarginRound2 { score } => {
            let selected: Option<Vec<Round2Config>> = match &score {
                Some(path) => Some(serde_json::from_str(&std::fs::read_to_string(path)?)?),
                None => None,
            };
            let options = milestone4_options(selected.is_some());
            let db_cfg = DbConfig::from_env()?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let i = load_replay_inputs(&mut conn).await?;
            let out = match selected {
                Some(s) => serde_json::to_string_pretty(&score_round2(
                    &i.players,
                    &i.matches,
                    &i.overrides,
                    &options,
                    &s,
                ))?,
                None => serde_json::to_string_pretty(&tune_round2(
                    &i.players,
                    &i.matches,
                    &i.overrides,
                    &options,
                ))?,
            };
            println!("{out}");
        }
        Commands::TuneMarginRound3 { compare } => {
            let others: Vec<Round2Config> = match &compare {
                Some(path) => serde_json::from_str(&std::fs::read_to_string(path)?)?,
                None => Vec::new(),
            };
            let db_cfg = DbConfig::from_env()?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let i = load_replay_inputs(&mut conn).await?;
            let report = tune_round3(
                &i.players,
                &i.matches,
                &i.overrides,
                &milestone4_options(false),
                &others,
            );
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::JudgeLockedRules { check } => {
            let locked = locked_rules::load();
            let options = milestone4_options(false);
            let db_cfg = DbConfig::from_env()?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let i = load_replay_inputs(&mut conn).await?;
            if check {
                let scores =
                    rehearse_locked(&i.players, &i.matches, &i.overrides, &options, &locked);
                println!("{}", serde_json::to_string_pretty(&scores)?);
                for (v, l) in scores.versions.iter().zip(&locked.versions) {
                    let now = v.result.split.metrics.overall.log_loss;
                    if (now - l.val_log_loss).abs() > 1e-6 {
                        return Err(anyhow!(
                            "{}: log-loss on 2021-2024 is {now}, but it was locked at {}",
                            l.name,
                            l.val_log_loss
                        ));
                    }
                }
                eprintln!("OK: all four rules give their locked results on 2021-2024");
                return Ok(());
            }
            let r = judge_locked(&i.players, &i.matches, &i.overrides, &options, &locked);
            eprintln!(
                "Matches after {}: {} rated, {} scored of {} needed (newest match in the database: {})",
                r.cutoff,
                r.new_rated_matches,
                r.scored_matches,
                r.matches_needed,
                r.newest_match.map_or("none".to_string(), |d| d.to_string())
            );
            match &r.scores {
                None => eprintln!("Not enough matches yet, so no scores are shown."),
                Some(s) => eprintln!(
                    "Judged on {} matches, {} to {}. Winner: {}",
                    s.matches,
                    s.first_day,
                    s.last_day,
                    s.winner.as_deref().unwrap_or("none, keep today's rule")
                ),
            }
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        Commands::Calibrate { set, warmup, json } => {
            let rating_set = RatingSet::from_str(&set).map_err(|e| anyhow!(e))?;
            let db_cfg = DbConfig::from_env()?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let inputs = load_replay_inputs(&mut conn).await?;
            let cfg = OpenSkillConfig::default();
            let report = fit_calibration_curves(
                &inputs.players,
                &inputs.matches,
                &inputs.overrides,
                &cfg,
                rating_set,
                warmup as i32,
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_calibration_report(&report);
            }
        }
        Commands::Evaluate {
            set,
            warmup,
            eval_from,
            eval_to,
            margin,
            no_margin,
            tau,
            beta,
            no_limit_sigma,
            intl_mu,
            intl_sigma,
            sigma_decay_annual_tau,
            sigma_decay_grace_days,
            compare_wl,
            sweep,
            json,
        } => {
            if let (Some(f), Some(t)) = (eval_from, eval_to)
                && f > t
            {
                return Err(anyhow!("--eval-from ({f}) must be <= --eval-to ({t})"));
            }
            let rating_set = RatingSet::from_str(&set).map_err(|e| anyhow!(e))?;
            if sweep {
                let val_from = NaiveDate::from_ymd_opt(2021, 1, 1).unwrap();
                let val_to = NaiveDate::from_ymd_opt(2024, 12, 31).unwrap();
                let test_from = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
                if let Some(tt) = eval_to
                    && test_from > tt
                {
                    return Err(anyhow!("--eval-to ({tt}) must be >= {test_from}"));
                }
                let db_cfg = DbConfig::from_env()?;
                let mut conn = DbConn::connect(&db_cfg).await?;
                let inputs = load_replay_inputs(&mut conn).await?;
                let report = run_tuning_sweep(
                    &inputs.players,
                    &inputs.matches,
                    &inputs.overrides,
                    rating_set,
                    warmup as i32,
                    val_from,
                    val_to,
                    test_from,
                    eval_to,
                );
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    print_tuning_report(&report);
                }
                return Ok(());
            }
            let mut cfg = OpenSkillConfig::default();
            if no_margin {
                cfg.margin = None;
            } else if let Some(m) = margin {
                if !m.is_finite() || m <= 0.0 {
                    return Err(anyhow!("--margin must be finite and > 0"));
                }
                cfg.margin = Some(m);
            }
            if let Some(t) = tau {
                if !t.is_finite() || t < 0.0 {
                    return Err(anyhow!("--tau must be finite and >= 0"));
                }
                cfg.tau = t;
            }
            if let Some(b) = beta {
                if !b.is_finite() || b <= 0.0 {
                    return Err(anyhow!("--beta must be finite and > 0"));
                }
                cfg.beta = b;
            }
            if no_limit_sigma {
                cfg.limit_sigma = false;
            }
            if let Some(im) = intl_mu {
                if !im.is_finite() {
                    return Err(anyhow!("--intl-mu must be finite"));
                }
                cfg.international_mu = im;
            }
            if let Some(is) = intl_sigma {
                if !is.is_finite() || is <= 0.0 {
                    return Err(anyhow!("--intl-sigma must be finite and > 0"));
                }
                cfg.international_sigma = is;
            }
            if let Some(at) = sigma_decay_annual_tau {
                if !at.is_finite() || at < 0.0 {
                    return Err(anyhow!("--sigma-decay-annual-tau must be finite and >= 0"));
                }
                cfg.sigma_decay_annual_tau = at;
            }
            if let Some(g) = sigma_decay_grace_days {
                cfg.sigma_decay_grace_days = g;
            }

            let eval_opts = EvaluateOptions {
                rating_set,
                warmup_matches: warmup as i32,
                eval_from,
                eval_to,
            };

            let db_cfg = DbConfig::from_env()?;
            let mut conn = DbConn::connect(&db_cfg).await?;
            let inputs = load_replay_inputs(&mut conn).await?;

            let report = evaluate_walk_forward(
                &inputs.players,
                &inputs.matches,
                &inputs.overrides,
                &cfg,
                &eval_opts,
            );

            let (player_ratings, _) = replay_ratings_in_place(
                &inputs.players,
                &mut inputs.matches.clone(),
                &inputs.overrides,
                &cfg,
            );
            let as_of = live_as_of_date(&player_ratings, rating_set, us_central_today());
            let distributions = rating_distributions(
                &inputs.players,
                &player_ratings,
                rating_set,
                Discipline::Singles,
                as_of,
                &cfg,
            );

            if compare_wl {
                let mut wl_cfg = cfg.clone();
                wl_cfg.margin = None;
                let wl_report = evaluate_walk_forward(
                    &inputs.players,
                    &inputs.matches,
                    &inputs.overrides,
                    &wl_cfg,
                    &eval_opts,
                );
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "primary": report,
                            "pure_wl_baseline": wl_report,
                        }))?
                    );
                } else {
                    print_eval_report("Primary Config", &report);
                    println!();
                    print_eval_report("Pure W/L Baseline (no margin)", &wl_report);
                }
            } else if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "evaluation": report,
                        "as_of_date": as_of,
                        "singles_rating_distribution": distributions,
                    }))?
                );
            } else {
                print_eval_report("Walk-Forward Evaluation", &report);
                print_rating_distributions(as_of, &distributions);
            }
        }
    }

    Ok(())
}

fn print_eval_report(title: &str, r: &EvaluationReport) {
    println!("=== {title} ===");
    println!(
        "Set: {} | Warmup: {} | Margin: {:?} | Tau: {:.5} | Beta: {:.5} | LimitSigma: {} | IntlPrior: ({:.1}, {:.1}) | SigmaDecay: {:.2}/yr after {}d",
        r.options.rating_set,
        r.options.warmup_matches,
        r.config.margin,
        r.config.tau,
        r.config.beta,
        r.config.limit_sigma,
        r.config.international_mu,
        r.config.international_sigma,
        r.config.sigma_decay_annual_tau,
        r.config.sigma_decay_grace_days,
    );
    println!(
        "{:<15} {:>8} {:>10} {:>10} {:>10} {:>10}",
        "Slice", "Matches", "LogLoss", "Brier", "PickAcc", "ECE"
    );
    for (name, m) in [
        ("Overall", &r.overall),
        ("Singles", &r.singles),
        ("Doubles", &r.doubles),
        ("International", &r.international),
        ("2026 15-pt", &r.pt15_2026),
        ("2026 21-pt", &r.pt21_2026),
        ("Gap <90d", &r.comeback_gaps.lt_90d),
        ("Gap >=90d", &r.comeback_gaps.ge_90d),
        ("Gap >=180d", &r.comeback_gaps.ge_180d),
        ("Gap >=365d", &r.comeback_gaps.ge_365d),
    ] {
        println!(
            "{:<15} {:>8} {:>10.5} {:>10.5} {:>9.2}% {:>10.5}",
            name,
            m.evaluated_matches,
            m.log_loss,
            m.brier_score,
            m.pick_accuracy * 100.0,
            m.ece
        );
    }
    println!("\nCalibration Buckets (Overall):");
    println!(
        "{:<10} {:>8} {:>12} {:>12} {:>10}",
        "Bucket", "Count", "AvgPred", "Empirical", "AbsErr"
    );
    for b in &r.overall.calibration_buckets {
        println!(
            "{:<10} {:>8} {:>11.2}% {:>11.2}% {:>10.5}",
            b.label,
            b.count,
            b.avg_predicted * 100.0,
            b.empirical_win_rate * 100.0,
            b.abs_error
        );
    }
}

fn print_rating_distributions(as_of: NaiveDate, groups: &[RatingDistribution]) {
    for g in groups {
        println!(
            "\nSingles ratings as of {as_of}, {} (n={}, {:.1}% at prior sigma):",
            g.group,
            g.players,
            g.share_at_prior_sigma * 100.0
        );
        println!(
            "{:<14} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
            "", "p05", "p10", "p25", "p50", "p75", "p90", "p95", "p99", "max"
        );
        for (name, p) in [
            ("Stored sigma", &g.stored_sigma),
            ("Live sigma", &g.live_sigma),
            ("Live ordinal", &g.live_ordinal),
        ] {
            println!(
                "{:<14} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>8.2}",
                name, p.p05, p.p10, p.p25, p.p50, p.p75, p.p90, p.p95, p.p99, p.max
            );
        }
    }
}

fn print_sweep_row(label: &str, val: &EvalMetrics, test: &EvalMetrics) {
    println!(
        "{:<52} {:>9.5} {:>9.5} {:>7.2}% {:>9.5} | {:>9.5} {:>9.5} {:>7.2}% {:>9.5}",
        label,
        val.log_loss,
        val.brier_score,
        val.pick_accuracy * 100.0,
        val.ece,
        test.log_loss,
        test.brier_score,
        test.pick_accuracy * 100.0,
        test.ece,
    );
}

fn print_slices(title: &str, slices: impl Fn(&SplitMetrics) -> EvalMetrics, r: &TuningSweepReport) {
    let Some(best_elo) = r.elo_baselines.iter().min_by(|a, b| {
        let ll = |e: &ratings::EloSweepEntry| e.validation.overall.log_loss;
        ll(a).total_cmp(&ll(b))
    }) else {
        return;
    };
    let Some(top) = r.joint_candidates.first() else {
        return;
    };
    let n_val = slices(&r.v1_baseline.validation).evaluated_matches;
    let n_test = slices(&r.v1_baseline.test).evaluated_matches;
    println!("\n[{title}] val n={n_val}, test n={n_test}");
    for (label, val, test) in [
        (&best_elo.label, &best_elo.validation, &best_elo.test),
        (
            &r.stock_baseline.label,
            &r.stock_baseline.validation,
            &r.stock_baseline.test,
        ),
        (
            &r.v1_baseline.label,
            &r.v1_baseline.validation,
            &r.v1_baseline.test,
        ),
        (
            &r.v2_production.label,
            &r.v2_production.validation,
            &r.v2_production.test,
        ),
        (&top.label, &top.validation, &top.test),
    ] {
        print_sweep_row(label, &slices(val), &slices(test));
    }
}

fn print_tuning_report(r: &TuningSweepReport) {
    println!("=== Parameter Tuning Sweep ===");
    println!(
        "Set: {} | Warmup: {} | Players: {} | Matches: {}",
        r.rating_set, r.warmup_matches, r.total_players, r.total_matches
    );
    println!(
        "Validation: {}..={} (n={}) | Held-Out Test: {}..{} (n={})",
        r.val_from,
        r.val_to,
        r.v1_baseline.validation.overall.evaluated_matches,
        r.test_from,
        r.test_to
            .map(|d| d.to_string())
            .unwrap_or_else(|| "latest".to_string()),
        r.v1_baseline.test.overall.evaluated_matches
    );
    println!("\n--- Baselines (Overall) ---");
    println!(
        "{:<52} {:>9} {:>9} {:>8} {:>9} | {:>9} {:>9} {:>8} {:>9}",
        "Model",
        "Val LL",
        "Val Brier",
        "Val Acc",
        "Val ECE",
        "Test LL",
        "Test Brier",
        "Test Acc",
        "Test ECE"
    );
    for e in &r.elo_baselines {
        print_sweep_row(&e.label, &e.validation.overall, &e.test.overall);
    }
    let print_entries = |entries: &mut dyn Iterator<Item = &OpenSkillSweepEntry>| {
        for e in entries {
            print_sweep_row(&e.label, &e.validation.overall, &e.test.overall);
        }
    };
    print_entries(&mut [&r.stock_baseline, &r.v1_baseline, &r.v2_production].into_iter());

    println!("\n--- Single-Axis Sweeps Around v1.0.0 ---");
    print_entries(&mut r.axis_sweeps.iter());

    println!(
        "\n--- Top Joint Candidates of {} (sorted by Val LL) ---",
        r.joint_candidates.len()
    );
    print_entries(&mut r.joint_candidates.iter().take(15));

    println!("\n--- Diagnostics (not eligible for adoption) ---");
    print_entries(&mut r.linear_growth_diagnostics.iter());
    print_entries(&mut r.best_limit_sigma_false_diagnostic.iter());

    println!("\n--- Slices: best Elo, stock, v1.0.0, v2.0.0, top candidate ---");
    print_slices("Overall", |s| s.overall.clone(), r);
    print_slices("Singles", |s| s.singles.clone(), r);
    print_slices("Doubles", |s| s.doubles.clone(), r);
    print_slices("International", |s| s.international.clone(), r);
    print_slices("2026 15-pt", |s| s.pt15_2026.clone(), r);
    print_slices("2026 21-pt", |s| s.pt21_2026.clone(), r);
    print_slices("Gap <90d", |s| s.comeback_gaps.lt_90d.clone(), r);
    print_slices("Gap >=90d", |s| s.comeback_gaps.ge_90d.clone(), r);
    print_slices("Gap >=180d", |s| s.comeback_gaps.ge_180d.clone(), r);
    print_slices("Gap >=365d", |s| s.comeback_gaps.ge_365d.clone(), r);

    println!("\n=== Decision Rule (SPEC Section 10.2.3) ===");
    println!(
        "Production v2.0.0 meets all gates on validation and test: {}",
        r.v2_meets_all_gates
    );
    println!("Automatic selection: {}", r.decision.selected_label);
    println!("{}", r.decision.reason);
}

/// The splits every round of the Milestone 4 experiment uses.
fn milestone4_options(score_test: bool) -> MarginRuleOptions {
    let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).expect("valid date");
    MarginRuleOptions {
        rating_set: RatingSet::Usab,
        warmup_matches: 5,
        val_from: day(2021, 1, 1),
        val_to: day(2024, 12, 31),
        test_from: day(2025, 1, 1),
        score_test,
    }
}

fn print_margin_rule_report(r: &MarginRuleReport) {
    println!("=== Milestone 4 Margin Rule Experiment ===");
    println!(
        "Players: {} | Matches: {} | Rated: {}",
        r.players, r.matches, r.rated_matches
    );
    for rule in &r.rules {
        println!("\n--- {} ({} candidates) ---", rule.name, rule.candidates);
        for row in &rule.top {
            println!(
                "  LL {:.5}  ECE {:.5}  gamma {:.3}  {}",
                row.val_log_loss, row.val_ece, row.gamma, row.label
            );
        }
        for (name, row) in [
            ("spec constants", &rule.spec_default),
            ("selected", &rule.selected),
        ] {
            println!(
                "  {name}: LL {:.5}  ECE {:.5}  gamma {:.4}  {}",
                row.val_log_loss, row.val_ece, row.gamma, row.label
            );
        }
        if let Some((row, _)) = &rule.best_with_standard_sigma {
            println!(
                "  best with PL sigma: LL {:.5}  ECE {:.5}  gamma {:.4}  {}",
                row.val_log_loss, row.val_ece, row.gamma, row.label
            );
        }
        println!(
            "  meets the validation ECE gate: {}",
            rule.meets_validation_ece_gate
        );
        if let Some(c) = &rule.curves {
            for (name, c) in [
                ("singles 15", c.singles_15),
                ("singles 21", c.singles_21),
                ("doubles 15", c.doubles_15),
                ("doubles 21", c.doubles_21),
            ] {
                println!(
                    "  curve {name}: a={:.5} b={:.5} v0={:.5} v1={:.5} (n={})",
                    c.a, c.b, c.v0, c.v1, c.matches
                );
            }
        }
        print_margin_rule_split("validation", &rule.validation);
        if let Some(test) = &rule.test {
            print_margin_rule_split("test", test);
        }
    }
    println!("\n--- Beyond the spec's ranges (validation only, not selectable) ---");
    for row in &r.beyond_grid {
        println!(
            "  LL {:.5}  ECE {:.5}  gamma {:.3}  {}",
            row.val_log_loss, row.val_ece, row.gamma, row.label
        );
    }
}

fn print_margin_rule_split(name: &str, s: &MarginRuleSplit) {
    let m = &s.metrics;
    println!(
        "  [{name}] gain {:+.5} (95% by match {:+.5}..{:+.5}, by day {:+.5}..{:+.5}) | margin error {:.5} | k>1 {:.2}% gain {:+.5} | winner fell {:.2}% (limited {:.2}%) | display limit {:+.1}",
        s.log_loss_gain,
        s.gain_by_match.low,
        s.gain_by_match.high,
        s.gain_by_day.low,
        s.gain_by_day.high,
        s.margin_error,
        s.repeat_share * 100.0,
        s.repeat_log_loss_gain,
        s.winner_fell_share * 100.0,
        s.winner_fell_share_limited * 100.0,
        s.display_limit_mean_change,
    );
    println!(
        "    ratings from the start of the day: LL {:.5}, gain {:+.5}",
        s.day_start_log_loss, s.day_start_log_loss_gain
    );
    for (slice, e) in [
        ("overall", &m.overall),
        ("singles", &m.singles),
        ("doubles", &m.doubles),
        ("international", &m.international),
        ("2026 15-pt", &m.pt15_2026),
        ("2026 21-pt", &m.pt21_2026),
        ("gap <90d", &m.comeback_gaps.lt_90d),
        ("gap >=90d", &m.comeback_gaps.ge_90d),
        ("gap >=180d", &m.comeback_gaps.ge_180d),
        ("gap >=365d", &m.comeback_gaps.ge_365d),
        ("k>1", &s.repeat),
    ] {
        println!(
            "    {slice:<14} n={:<6} LL {:.5}  Brier {:.5}  acc {:.2}%  ECE {:.5}",
            e.evaluated_matches,
            e.log_loss,
            e.brier_score,
            e.pick_accuracy * 100.0,
            e.ece
        );
    }
}

fn print_calibration_report(r: &CalibrationFitReport) {
    println!("=== Calibration Curve Fitting ===");
    println!(
        "Config: margin={:?} | beta={:.4} | tau={:.4} | limit_sigma={} | intl=({:.1}, {:.3}) | sigma_decay={:.2}/yr after {}d | warmup={}",
        r.config.margin,
        r.config.beta,
        r.config.tau,
        r.config.limit_sigma,
        r.config.international_mu,
        r.config.international_sigma,
        r.config.sigma_decay_annual_tau,
        r.config.sigma_decay_grace_days,
        r.warmup_matches
    );
    println!("\n--- Chronological Held-Out Validation Metrics ---");
    println!(
        "{:<14} {:>7} {:>7} {:>9} {:>9} {:>9} {:>9} {:>9} {:>8} {:>9} {:>9}",
        "Curve",
        "Train",
        "Test",
        "4C-LL",
        "4C-Brier",
        "Pred2-0",
        "Emp2-0",
        "Str-ECE",
        "PtsMAE",
        "IQR-Cont",
        "IQR-Rnd"
    );
    for v in &r.validation {
        let name = format!("{}_{}", v.discipline, v.format.as_str());
        println!(
            "{:<14} {:>7} {:>7} {:>9.5} {:>9.5} {:>8.2}% {:>8.2}% {:>9.5} {:>8.3} {:>8.2}% {:>8.2}%",
            name,
            v.train_matches,
            v.test_matches,
            v.set_4class_log_loss,
            v.set_4class_brier,
            v.predicted_straight_rate * 100.0,
            v.empirical_straight_rate * 100.0,
            v.straight_ece,
            v.loser_pts_mae,
            v.iqr_coverage_continuous * 100.0,
            v.iqr_coverage_rounded * 100.0,
        );
    }

    println!("\n--- Ready-to-Commit Rust Constants ---");
    for c in &r.curves {
        let const_name = match (c.discipline, c.format) {
            (domain::Discipline::Singles, domain::ScoringFormat::Pt15) => "SINGLES_PT15_CURVE",
            (domain::Discipline::Singles, domain::ScoringFormat::Pt21) => "SINGLES_PT21_CURVE",
            (domain::Discipline::Doubles, domain::ScoringFormat::Pt15) => "DOUBLES_PT15_CURVE",
            (domain::Discipline::Doubles, domain::ScoringFormat::Pt21) => "DOUBLES_PT21_CURVE",
        };
        println!(
            "pub const {const_name}: CalibrationCurve = CalibrationCurve {{\n    discipline: Discipline::{:?},\n    format: ScoringFormat::{:?},\n    straight_a: {:.6},\n    straight_b: {:.6},\n    loser_p25: ScoreCurveParams {{ alpha: {:.6}, beta: {:.6} }},\n    loser_p50: ScoreCurveParams {{ alpha: {:.6}, beta: {:.6} }},\n    loser_p75: ScoreCurveParams {{ alpha: {:.6}, beta: {:.6} }},\n    sample_size: {},\n}};\n",
            c.discipline,
            c.format,
            c.straight_a,
            c.straight_b,
            c.loser_p25.alpha,
            c.loser_p25.beta,
            c.loser_p50.alpha,
            c.loser_p50.beta,
            c.loser_p75.alpha,
            c.loser_p75.beta,
            c.sample_size,
        );
    }
}
