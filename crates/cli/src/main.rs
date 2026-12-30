use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use db::{load_replay_inputs, run_migrations, DbConfig, DbConn};
use domain::{load_and_validate_csv_dir, OpenSkillConfig, RatingSet};
use ratings::{evaluate_walk_forward, EvaluateOptions, EvaluationReport};
use server::{run_server, ServerConfig};
use std::path::PathBuf;
use std::str::FromStr;
use sync::{
    recompute_ratings_in_db, reconcile_csv_dir, run_feathers_sync, FeathersClient, SyncOptions,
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
        warmup: i32,
        #[arg(long)]
        eval_from: Option<NaiveDate>,
        #[arg(long)]
        eval_to: Option<NaiveDate>,
        /// Score margin threshold (omit or pass --no-margin for pure W/L)
        #[arg(long)]
        margin: Option<f64>,
        #[arg(long)]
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
        /// Compare current settings side-by-side against pure W/L baseline
        #[arg(long)]
        compare_wl: bool,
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
            compare_wl,
            json,
        } => {
            let rating_set = RatingSet::from_str(&set).map_err(|e| anyhow!(e))?;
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

            let eval_opts = EvaluateOptions {
                rating_set,
                warmup_matches: warmup,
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
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_eval_report("Walk-Forward Evaluation", &report);
            }
        }
    }

    Ok(())
}

fn print_eval_report(title: &str, r: &EvaluationReport) {
    println!("=== {title} ===");
    println!(
        "Set: {} | Warmup: {} | Margin: {:?} | Tau: {:.5} | Beta: {:.5} | LimitSigma: {} | IntlPrior: ({:.1}, {:.1})",
        r.options.rating_set,
        r.options.warmup_matches,
        r.config.margin,
        r.config.tau,
        r.config.beta,
        r.config.limit_sigma,
        r.config.international_mu,
        r.config.international_sigma,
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
