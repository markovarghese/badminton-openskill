use crate::api::{
    AppState, health_handler, meta_handler, player_detail_by_club_handler,
    player_detail_by_intl_handler, player_detail_by_usab_handler, player_detail_handler,
    player_search_handler, predict_handler, rankings_handler,
};
use crate::cache::RankingsCache;
use crate::rate_limit::{RateLimitConfig, RateLimiter, rate_limit_middleware};
use anyhow::{Context, Result};
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::Html;
use axum::routing::{get, post};
use axum::{Json, Router};
use db::{DbConfig, DbConn, load_snapshot, release_app_lock, run_migrations, try_acquire_app_lock};
use domain::OpenSkillConfig;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use sync::{
    FeathersClient, SyncOptions, ensure_openskill_config_recomputed, reconcile_csv_dir,
    run_feathers_sync,
};
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use tracing::{error, info, warn};

const MAINTENANCE_APP_LOCK: &str = "badminton_openskill_maintenance";

const CSP_POLICY: &str = "default-src 'self'; \
    script-src 'self'; \
    style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; \
    connect-src 'self'; \
    font-src 'self'; \
    object-src 'none'; \
    base-uri 'self'; \
    form-action 'self'; \
    frame-ancestors 'none'";

const CSP_POLICY_WITH_CF_ANALYTICS: &str = "default-src 'self'; \
    script-src 'self' https://static.cloudflareinsights.com; \
    style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; \
    connect-src 'self' https://cloudflareinsights.com; \
    font-src 'self'; \
    object-src 'none'; \
    base-uri 'self'; \
    form-action 'self'; \
    frame-ancestors 'none'";

fn sanitize_cf_web_analytics_token(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let valid = (8..=128).contains(&trimmed.len())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid {
        Some(trimmed.to_string())
    } else {
        warn!(
            "ignoring invalid CF_WEB_ANALYTICS_TOKEN (expected 8-128 ASCII alphanumeric/hyphen/underscore chars)"
        );
        None
    }
}

fn inject_cf_web_analytics(html: &str, token: &str) -> String {
    let snippet = format!(
        "\n    <!-- Cloudflare Web Analytics -->\n    <script defer src=\"https://static.cloudflareinsights.com/beacon.min.js\" data-cf-beacon='{{\"token\": \"{token}\"}}'></script>\n  "
    );
    if let Some(idx) = html.to_ascii_lowercase().rfind("</body>") {
        let mut out = String::with_capacity(html.len() + snippet.len());
        out.push_str(&html[..idx]);
        out.push_str(&snippet);
        out.push_str(&html[idx..]);
        out
    } else {
        format!("{html}{snippet}")
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub frontend_dist_dir: PathBuf,
    pub enable_daily_sync: bool,
    pub sync_interval_hours: u64,
    pub feathers_base_url: String,
    pub app_version: String,
    pub git_sha: String,
    pub cf_web_analytics_token: Option<String>,
}

impl ServerConfig {
    pub fn from_env() -> Self {
        let port = match std::env::var("PORT") {
            Ok(v) => match v.trim().parse::<u16>() {
                Ok(p) => p,
                Err(_) => {
                    warn!(value = %v, "invalid PORT env var; falling back to 8080");
                    8080
                }
            },
            Err(_) => 8080,
        };
        let enable_daily_sync = match std::env::var("ENABLE_DAILY_SYNC") {
            Ok(v) => match v.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                other => {
                    warn!(
                        value = %other,
                        "invalid ENABLE_DAILY_SYNC env var (expected true/false); defaulting to true"
                    );
                    true
                }
            },
            Err(_) => true,
        };
        let sync_interval_hours = match std::env::var("SYNC_INTERVAL_HOURS") {
            Ok(v) => match v.trim().parse::<u64>() {
                Ok(h) if h >= 1 => h,
                _ => {
                    warn!(
                        value = %v,
                        "invalid SYNC_INTERVAL_HOURS env var; falling back to 24"
                    );
                    24
                }
            },
            Err(_) => 24,
        };

        Self {
            host: std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
            port,
            data_dir: PathBuf::from(
                std::env::var("DATA_DIR").unwrap_or_else(|_| "./data".to_string()),
            ),
            frontend_dist_dir: PathBuf::from(
                std::env::var("FRONTEND_DIST_DIR")
                    .unwrap_or_else(|_| "./frontend/dist".to_string()),
            ),
            enable_daily_sync,
            sync_interval_hours,
            feathers_base_url: std::env::var("FEATHERS_BASE_URL")
                .unwrap_or_else(|_| "https://www.16feathers.org".to_string()),
            app_version: option_env!("APP_VERSION")
                .filter(|v| !v.trim().is_empty())
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_string(),
            git_sha: option_env!("GIT_SHA")
                .filter(|v| !v.trim().is_empty())
                .unwrap_or("dev")
                .to_string(),
            cf_web_analytics_token: sanitize_cf_web_analytics_token(
                std::env::var("CF_WEB_ANALYTICS_TOKEN").ok().as_deref(),
            ),
        }
    }
}

pub fn build_router(state: AppState, frontend_dist_dir: &Path) -> Router {
    build_router_with_analytics(state, frontend_dist_dir, None)
}

pub fn build_router_with_analytics(
    state: AppState,
    frontend_dist_dir: &Path,
    cf_web_analytics_token: Option<&str>,
) -> Router {
    build_router_with_options(
        state,
        frontend_dist_dir,
        cf_web_analytics_token,
        RateLimitConfig::from_env(),
    )
}

/// Like [`build_router_with_analytics`] with an explicit API rate limit (`None` turns it off).
pub fn build_router_with_options(
    state: AppState,
    frontend_dist_dir: &Path,
    cf_web_analytics_token: Option<&str>,
    rate_limit: Option<RateLimitConfig>,
) -> Router {
    let cf_token = sanitize_cf_web_analytics_token(cf_web_analytics_token);
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT])
        .max_age(Duration::from_secs(3600));

    let api = Router::new()
        .route(
            "/health",
            get(health_handler).layer(SetResponseHeaderLayer::overriding(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            )),
        )
        .route("/meta", get(meta_handler))
        .route("/rankings", get(rankings_handler))
        .route("/players/search", get(player_search_handler))
        .route(
            "/players/usab/{usab_id}",
            get(player_detail_by_usab_handler),
        )
        .route(
            "/players/club/{club_key}",
            get(player_detail_by_club_handler),
        )
        .route(
            "/players/intl/{country}/{slug}",
            get(player_detail_by_intl_handler),
        )
        .route("/players/{id}", get(player_detail_handler))
        .route("/predict", post(predict_handler))
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "API endpoint not found" })),
            )
        });
    // Rate limit inside CORS so 429 responses still carry CORS headers and preflights skip it.
    let api = match rate_limit {
        Some(cfg) => {
            info!(
                per_second = cfg.per_second,
                burst = cfg.burst,
                "API rate limit enabled"
            );
            api.layer(axum::middleware::from_fn_with_state(
                RateLimiter::new(cfg),
                rate_limit_middleware,
            ))
        }
        None => {
            info!("API rate limit disabled");
            api
        }
    }
    .layer(cors);

    let mut router = Router::new().nest("/api", api).with_state(state);

    let index_html = frontend_dist_dir.join("index.html");
    let mut analytics_active = false;
    if frontend_dist_dir.exists() && index_html.exists() {
        info!(dir = %frontend_dist_dir.display(), "serving SPA static assets");

        // Serve Vite hashed assets without HTML fallback so missing chunks return a real 404
        // (and cache valid hashed assets immutably for 1 year).
        let assets_dir = frontend_dist_dir.join("assets");
        if assets_dir.exists() {
            let assets_svc = Router::new()
                .fallback_service(ServeDir::new(assets_dir))
                .layer(SetResponseHeaderLayer::if_not_present(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=31536000, immutable"),
                ));
            router = router.nest("/assets", assets_svc);
        }

        // Serve remaining static files (favicon, robots.txt, og-card.png) and fall back to
        // index.html with HTTP 200 OK + `no-cache` so browsers always pick up new deploys.
        // When CF_WEB_ANALYTICS_TOKEN is configured, inject the cookieless beacon into index.html
        // in memory so the published Docker image contains no hardcoded tracking tokens.
        let spa_svc = if let Some(token) = cf_token.as_deref() {
            match std::fs::read_to_string(&index_html) {
                Ok(raw_html) => {
                    analytics_active = true;
                    info!("Cloudflare Web Analytics beacon enabled");
                    let injected = Arc::new(inject_cf_web_analytics(&raw_html, token));
                    let root_html = Arc::clone(&injected);
                    let index_file_html = Arc::clone(&injected);
                    let fallback_html = Arc::clone(&injected);
                    let dir_svc = ServeDir::new(frontend_dist_dir)
                        .append_index_html_on_directories(false)
                        .fallback(get(move || {
                            let html = Arc::clone(&fallback_html);
                            async move { Html(html.as_ref().clone()) }
                        }));
                    Router::new()
                        .route(
                            "/",
                            get(move || {
                                let html = Arc::clone(&root_html);
                                async move { Html(html.as_ref().clone()) }
                            }),
                        )
                        .route(
                            "/index.html",
                            get(move || {
                                let html = Arc::clone(&index_file_html);
                                async move { Html(html.as_ref().clone()) }
                            }),
                        )
                        .fallback_service(dir_svc)
                        .layer(SetResponseHeaderLayer::if_not_present(
                            header::CACHE_CONTROL,
                            HeaderValue::from_static("no-cache"),
                        ))
                }
                Err(err) => {
                    warn!(
                        error = %err,
                        path = %index_html.display(),
                        "failed to read index.html for Cloudflare Web Analytics injection; serving raw file"
                    );
                    Router::new()
                        .fallback_service(
                            ServeDir::new(frontend_dist_dir).fallback(ServeFile::new(index_html)),
                        )
                        .layer(SetResponseHeaderLayer::if_not_present(
                            header::CACHE_CONTROL,
                            HeaderValue::from_static("no-cache"),
                        ))
                }
            }
        } else {
            Router::new()
                .fallback_service(
                    ServeDir::new(frontend_dist_dir).fallback(ServeFile::new(index_html)),
                )
                .layer(SetResponseHeaderLayer::if_not_present(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("no-cache"),
                ))
        };
        router = router.fallback_service(spa_svc);
    } else {
        warn!(
            dir = %frontend_dist_dir.display(),
            "frontend dist directory not found; serving API-only mode"
        );
    }

    let csp_policy = if analytics_active {
        CSP_POLICY_WITH_CF_ANALYTICS
    } else {
        CSP_POLICY
    };

    // Apply global security, compression, timeout, body-limit, and tracing layers AFTER
    // registering all routes & SPA fallbacks so HTML documents and static assets are covered too.
    router
        .layer(DefaultBodyLimit::max(16 * 1024))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(30),
        ))
        .layer(CompressionLayer::new())
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(csp_policy),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
        ))
        .layer(TraceLayer::new_for_http())
}

/// Boot the server:
/// 1. Open short-lived DB connection -> run migrations, acquire session app lock during CSV
///    reconciliation / config-hash recompute, load complete `RankingsCache` snapshot, and drop
///    the DB connection immediately so Azure SQL Serverless can auto-pause.
/// 2. Optionally spawn the daily background sync task (which checks `/api/db-mtime` *before*
///    waking the DB and respects graceful shutdown).
/// 3. Serve HTTP exclusively from `Arc<RankingsCache>` with zero DB queries on web traffic.
pub async fn run_server(db_cfg: DbConfig, server_cfg: ServerConfig) -> Result<()> {
    // Validate bind address up front before waking Azure SQL.
    let addr: SocketAddr = format!("{}:{}", server_cfg.host, server_cfg.port)
        .parse()
        .context("invalid HOST/PORT bind address")?;
    let openskill_cfg = OpenSkillConfig::default();

    // Short-lived startup DB hydration scope
    let initial_cache = {
        run_migrations(&db_cfg).await?;
        let mut conn = DbConn::connect(&db_cfg).await?;
        let locked = try_acquire_app_lock(&mut conn, MAINTENANCE_APP_LOCK, 60_000)
            .await
            .unwrap_or(false);
        let maintenance_res: Result<()> = async {
            if server_cfg.data_dir.exists() {
                match reconcile_csv_dir(&mut conn, &server_cfg.data_dir, false, &openskill_cfg)
                    .await
                {
                    Ok(res) if res.changed => {
                        info!(
                            club_players = res.club_players_upserted,
                            club_matches = res.club_matches_upserted,
                            "startup CSV reconciliation applied"
                        );
                    }
                    Ok(_) => {}
                    Err(e) => {
                        error!(error = %e, "startup CSV reconciliation failed");
                        return Err(e);
                    }
                }
            }
            if let Some(stats) =
                ensure_openskill_config_recomputed(&mut conn, &openskill_cfg).await?
            {
                info!(
                    ratings = stats.ratings_count,
                    history = stats.history_count,
                    duration_ms = stats.duration_ms,
                    "startup automatic recompute applied after OpenSkill config change"
                );
            }
            Ok(())
        }
        .await;
        if locked {
            let _ = release_app_lock(&mut conn, MAINTENANCE_APP_LOCK).await;
        }
        maintenance_res?;

        let snap = load_snapshot(&mut conn).await?;
        // Drop DB connection immediately before building in-memory cache so Azure SQL can auto-pause.
        drop(conn);
        let cfg_clone = openskill_cfg.clone();
        tokio::task::spawn_blocking(move || Arc::new(RankingsCache::from_snapshot(snap, cfg_clone)))
            .await
            .context("RankingsCache hydration task panicked")?
    };

    info!(
        players = initial_cache.players.len(),
        matches = initial_cache.matches_by_id.len(),
        "hydrated in-memory RankingsCache; database connection closed"
    );

    let state = AppState::new(
        initial_cache,
        server_cfg.app_version.clone(),
        server_cfg.git_sha.clone(),
    );

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let sync_handle = if server_cfg.enable_daily_sync {
        Some(spawn_daily_sync_task(
            state.clone(),
            db_cfg,
            server_cfg.clone(),
            openskill_cfg,
            shutdown_rx,
        ))
    } else {
        None
    };

    let app = build_router_with_analytics(
        state,
        &server_cfg.frontend_dist_dir,
        server_cfg.cf_web_analytics_token.as_deref(),
    );
    info!(%addr, version = %server_cfg.app_version, "listening for HTTP traffic");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    let shutdown_tx_clone = shutdown_tx.clone();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = shutdown_tx_clone.send(true);
    })
    .await?;

    let _ = shutdown_tx.send(true);
    if let Some(handle) = sync_handle {
        // Give any in-flight daily sync a brief grace window to finish or exit cleanly
        let _ = tokio::time::timeout(Duration::from_secs(10), handle).await;
    }
    info!("HTTP server shut down cleanly");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {
            info!("received SIGINT; starting graceful shutdown");
        }
        () = terminate => {
            info!("received SIGTERM; starting graceful shutdown");
        }
    }
}

fn spawn_daily_sync_task(
    state: AppState,
    db_cfg: DbConfig,
    server_cfg: ServerConfig,
    openskill_cfg: OpenSkillConfig,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let interval = Duration::from_secs(server_cfg.sync_interval_hours.max(1).saturating_mul(3600));
    tokio::spawn(async move {
        let client = match FeathersClient::polite(&server_cfg.feathers_base_url) {
            Ok(c) => c,
            Err(e) => {
                error!(error = %e, "failed to initialize 16feathers client for daily sync");
                return;
            }
        };

        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        // First tick is immediate; skip it so startup stays fast and wait one full interval
        ticker.tick().await;

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    info!("daily sync task received shutdown signal; exiting");
                    return;
                }
                _ = ticker.tick() => {}
            }
            if *shutdown_rx.borrow() {
                return;
            }

            let known_mtime = state.snapshot().await.sync_state.feathers_db_mtime.clone();
            let opts = SyncOptions {
                known_db_mtime: known_mtime.clone(),
                ..Default::default()
            };
            match run_feathers_sync(&db_cfg, &client, &opts, &openskill_cfg).await {
                Ok(rep)
                    if rep.skipped_unchanged
                        && known_mtime.as_deref() == Some(rep.db_mtime.as_str()) =>
                {
                    info!(db_mtime = %rep.db_mtime, "daily sync check: unchanged");
                }
                Ok(rep) => {
                    if rep.skipped_unchanged {
                        info!(
                            db_mtime = %rep.db_mtime,
                            "DB already synced externally to newer db-mtime; reloading RankingsCache"
                        );
                    } else {
                        info!(
                            players_synced = rep.players_synced,
                            matches_upserted = rep.matches_upserted,
                            "daily sync updated DB; reloading RankingsCache"
                        );
                    }
                    match DbConn::connect(&db_cfg).await {
                        Ok(mut conn) => match load_snapshot(&mut conn).await {
                            Ok(snap) => {
                                drop(conn);
                                let cfg_clone = openskill_cfg.clone();
                                match tokio::task::spawn_blocking(move || {
                                    Arc::new(RankingsCache::from_snapshot(snap, cfg_clone))
                                })
                                .await
                                {
                                    Ok(new_cache) => {
                                        state.swap_cache(new_cache).await;
                                        info!("atomically swapped RankingsCache after daily sync");
                                    }
                                    Err(e) => error!(error = %e, "cache hydration task panicked"),
                                }
                            }
                            Err(e) => error!(error = %e, "failed reloading snapshot after sync"),
                        },
                        Err(e) => error!(error = %e, "failed reconnecting DB after sync"),
                    }
                }
                Err(e) => {
                    warn!(error = %e, "daily 16feathers sync failed; will retry on next cycle");
                }
            }
        }
    })
}
