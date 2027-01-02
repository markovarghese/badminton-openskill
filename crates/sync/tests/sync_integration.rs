use db::{
    DbConfig, DbConn, UpsertMatchInput, UpsertUsabPlayerInput, load_all_matches, load_all_players,
    load_all_ratings, load_audit_log_count, load_sync_state, run_migrations, upsert_match,
    upsert_usab_player,
};
use domain::{Discipline, MatchSource, MatchStatus, OpenSkillConfig, WinnerSide};
use serde_json::json;
use std::time::Duration;
use sync::{FeathersClient, SyncOptions, ensure_openskill_config_recomputed, run_feathers_sync};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn test_db_config() -> Option<DbConfig> {
    // Cargo runs tests from the crate directory; dotenvy searches upward to the repo's `.env`.
    let _ = dotenvy::dotenv();
    let mut cfg = if let Ok(raw) = std::env::var("MSSQL_TEST_CONNECTION_STRING") {
        DbConfig::parse_connection_string(&raw).expect("invalid MSSQL_TEST_CONNECTION_STRING")
    } else {
        // These tests drop and recreate databases, so the app's own connection settings are
        // only reused when they point at this machine (never at Azure SQL).
        let local = DbConfig::from_env().ok().filter(|c| {
            ["tcp:127.0.0.1,", "tcp:localhost,"]
                .iter()
                .any(|prefix| c.data_source.starts_with(prefix))
        });
        assert!(
            local.is_some() || std::env::var_os("CI").is_none(),
            "MSSQL_TEST_CONNECTION_STRING must be set in CI so these tests cannot silently skip"
        );
        local?
    };
    cfg.database = "badminton_openskill_sync_test".to_string();
    cfg.wake_retry_budget = Duration::from_secs(20);
    Some(cfg)
}

async fn reset_db(cfg: &DbConfig) {
    let master = cfg.with_database("master");
    let mut conn = DbConn::connect(&master).await.expect("connect master");
    let db = &cfg.database;
    conn.exec(
        format!(
            "IF DB_ID(N'{db}') IS NOT NULL BEGIN \
             ALTER DATABASE [{db}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; \
             DROP DATABASE [{db}]; \
             END;"
        ),
        vec![],
    )
    .await
    .expect("drop sync test db");
}

#[tokio::test]
async fn mocked_sync_dedup_international_retroactive_edit_nullification_and_mtime_skip() {
    let Some(cfg) = test_db_config() else {
        eprintln!("Skipping sync integration test (MSSQL env not configured)");
        return;
    };

    reset_db(&cfg).await;
    run_migrations(&cfg).await.expect("migrate");

    let mock_server = MockServer::start().await;
    let client = FeathersClient::fast_for_test(mock_server.uri()).unwrap();
    let os_cfg = OpenSkillConfig::default();

    // --- Pass 1: Initial sync with 2-way singles, 4-way doubles, and PanAm international opponent ---
    Mock::given(method("GET"))
        .and(path("/api/db-mtime"))
        .respond_with(ResponseTemplate::new(200).set_body_string("1700000001"))
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/tournaments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "years": ["2026"],
            "by_year": {
                "2026": [{
                    "id": 9001,
                    "name": "2026 Mock PanAm Open",
                    "type": "PANAM",
                    "start_date": "2026-07-22",
                    "end_date": "2026-07-26",
                    "region": "National",
                    "city": "Apex",
                    "state": "NC"
                }]
            }
        })))
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/tournament/9001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 9001,
            "name": "2026 Mock PanAm Open",
            "start_date": "2026-07-22",
            "end_date": "2026-07-26",
            "type": "PANAM",
            "region": "National",
            "venues": [{"city": "Apex", "state": "NC"}],
            "events": [
                {
                    "category": "BS",
                    "age_group": "U15",
                    "players": [
                        {"player_id": "1001", "country": "USA", "name": "Alice USA", "wins": 2, "losses": 0},
                        {"player_id": "1002", "country": "USA", "name": "Bob USA", "wins": 0, "losses": 1},
                        {"player_id": "bwf_999", "country": "CAN", "name": "Carlos CAN", "wins": 0, "losses": 1}
                    ]
                },
                {
                    "category": "BD",
                    "age_group": "U15",
                    "players": [
                        {"player_id": "1001", "country": "USA", "name": "Alice USA", "wins": 1, "losses": 0},
                        {"player_id": "1002", "country": "USA", "name": "Bob USA", "wins": 1, "losses": 0},
                        {"player_id": "1003", "country": "USA", "name": "Carol USA", "wins": 0, "losses": 1},
                        {"player_id": "1004", "country": "USA", "name": "Dan USA", "wins": 0, "losses": 1}
                    ]
                }
            ]
        })))
        .mount(&mock_server)
        .await;

    // Singles: 1001 beats 1002 (appears on BOTH 1001 and 1002) and 1001 beats bwf_999 (CAN)
    // Doubles: (1001, 1002) beat (1003, 1004) (appears on ALL FOUR profiles!)
    let doubles_win_for_1001 = json!({
        "event_type": "BD U15", "round": "Final", "result": "W", "score": "21-15, 21-12",
        "opponent": "Carol USA / Dan USA", "opponent_names": ["Carol USA [1]", "Dan USA"],
        "opponent_ids": ["1003", "1004"], "opponent_countries": ["", ""],
        "partner": "Bob USA", "partner_id": "1002", "date": "2026-07-24", "duration_minutes": 28
    });
    let doubles_win_for_1002 = json!({
        "event_type": "BD U15", "round": "Final", "result": "W", "score": "21-15, 21-12",
        "opponent": "Dan USA / Carol USA", "opponent_names": ["Dan USA", "Carol USA"],
        "opponent_ids": ["1004", "1003"], "opponent_countries": ["", ""],
        "partner": "Alice USA", "partner_id": "1001", "date": "2026-07-24", "duration_minutes": 28
    });
    let doubles_loss_for_1003 = json!({
        "event_type": "BD U15", "round": "Final", "result": "L", "score": "15-21, 12-21",
        "opponent": "Alice USA / Bob USA", "opponent_names": ["Alice USA", "Bob USA"],
        "opponent_ids": ["1001", "1002"], "opponent_countries": ["", ""],
        "partner": "Dan USA", "partner_id": "1004", "date": "2026-07-24", "duration_minutes": 28
    });
    let doubles_loss_for_1004 = json!({
        "event_type": "BD U15", "round": "Final", "result": "L", "score": "15-21, 12-21",
        "opponent": "Bob USA / Alice USA", "opponent_names": ["Bob USA", "Alice USA"],
        "opponent_ids": ["1002", "1001"], "opponent_countries": ["", ""],
        "partner": "Carol USA", "partner_id": "1003", "date": "2026-07-24", "duration_minutes": 28
    });

    Mock::given(method("GET"))
        .and(path("/api/player/1001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "usab_id": "1001", "name": "Alice USA", "clubs": ["Fortius"], "states": ["GA"],
            "est_birth_year": 2012, "gender": "M", "inactive": false, "alumni": false,
            "tournaments": [{
                "tournament_id": 9001, "name": "2026 Mock PanAm Open", "start_date": "2026-07-22", "type": "PANAM",
                "events": [
                    {
                        "category": "BS", "age_group": "U15",
                        "matches": [
                            {
                                "event_type": "BS U15", "round": "Semi final", "result": "W", "score": "21-16, 21-14",
                                "opponent": "Bob USA", "opponent_names": ["Bob USA [3/4]"], "opponent_ids": ["1002"], "opponent_countries": ["USA"],
                                "partner": "", "partner_id": "", "date": "2026-07-23", "duration_minutes": 22
                            },
                            {
                                "event_type": "BS U15", "round": "Final", "result": "W", "score": "21-18, 21-15",
                                "opponent": "Carlos CAN", "opponent_names": ["Carlos CAN [1]"], "opponent_ids": ["bwf_999"], "opponent_countries": ["CAN"],
                                "partner": "", "partner_id": "", "date": "2026-07-24", "duration_minutes": 30
                            }
                        ]
                    },
                    {"category": "BD", "age_group": "U15", "matches": [doubles_win_for_1001]}
                ]
            }]
        })))
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/player/1002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "usab_id": "1002", "name": "Bob USA", "clubs": ["Synergy"], "states": ["NC"],
            "est_birth_year": 2012, "gender": "M", "inactive": false, "alumni": false,
            "tournaments": [{
                "tournament_id": 9001, "name": "2026 Mock PanAm Open", "start_date": "2026-07-22", "type": "PANAM",
                "events": [
                    {
                        "category": "BS", "age_group": "U15",
                        "matches": [{
                            "event_type": "BS U15", "round": "Semi final", "result": "L", "score": "16-21, 14-21",
                            "opponent": "Alice USA", "opponent_names": ["Alice USA"], "opponent_ids": ["1001"], "opponent_countries": ["USA"],
                            "partner": "", "partner_id": "", "date": "2026-07-23", "duration_minutes": 22
                        }]
                    },
                    {"category": "BD", "age_group": "U15", "matches": [doubles_win_for_1002]}
                ]
            }]
        })))
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/player/1003"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "usab_id": "1003", "name": "Carol USA", "clubs": ["Synergy"], "states": ["NC"],
            "est_birth_year": 2012, "gender": "M", "inactive": false, "alumni": false,
            "tournaments": [{
                "tournament_id": 9001, "name": "2026 Mock PanAm Open", "start_date": "2026-07-22", "type": "PANAM",
                "events": [{"category": "BD", "age_group": "U15", "matches": [doubles_loss_for_1003]}]
            }]
        })))
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/player/1004"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "usab_id": "1004", "name": "Dan USA", "clubs": ["Fortius"], "states": ["GA"],
            "est_birth_year": 2012, "gender": "M", "inactive": false, "alumni": false,
            "tournaments": [{
                "tournament_id": 9001, "name": "2026 Mock PanAm Open", "start_date": "2026-07-22", "type": "PANAM",
                "events": [{"category": "BD", "age_group": "U15", "matches": [doubles_loss_for_1004]}]
            }]
        })))
        .mount(&mock_server)
        .await;

    let rep1 = run_feathers_sync(&cfg, &client, &SyncOptions::default(), &os_cfg)
        .await
        .expect("pass 1 sync");
    assert!(!rep1.skipped_unchanged);
    assert_eq!(rep1.players_synced, 4); // 1001, 1002, 1003, 1004 (bwf_999 NOT fetched as USAB profile!)

    let mut conn = DbConn::connect(&cfg).await.unwrap();
    let players = load_all_players(&mut conn).await.unwrap();
    assert_eq!(players.len(), 5); // 4 USAB + 1 international CAN
    let intl = players.iter().find(|p| p.is_international).unwrap();
    assert_eq!(intl.name, "Carlos CAN");
    assert_eq!(intl.country.as_deref(), Some("CAN"));
    assert!(intl.usab_id.is_none());

    // Canonical deduplication: 2 singles matches + 1 doubles match = EXACTLY 3 matches!
    let matches = load_all_matches(&mut conn).await.unwrap();
    assert_eq!(matches.len(), 3);
    assert_eq!(
        matches
            .iter()
            .filter(|m| m.discipline == Discipline::Singles)
            .count(),
        2
    );
    assert_eq!(
        matches
            .iter()
            .filter(|m| m.discipline == Discipline::Doubles)
            .count(),
        1
    );

    // --- Pass 2: Unchanged db-mtime skips immediately (even with bogus DB config when known_db_mtime matches!) ---
    let unreachable_cfg = DbConfig::parse_connection_string(
        "tcp:127.0.0.1,19999;database=nope;user=sa;password=x;encrypt=off;trust_server_certificate=true",
    )
    .unwrap();
    let rep_skip = run_feathers_sync(
        &unreachable_cfg,
        &client,
        &SyncOptions {
            known_db_mtime: Some("1700000001".into()),
            ..Default::default()
        },
        &os_cfg,
    )
    .await
    .expect("no-op skip should not touch DB");
    assert!(rep_skip.skipped_unchanged);

    // --- Pass 3: New db-mtime with retroactive score edit on BS Semi final AND removal of BD Final -> audit + nullification ---
    mock_server.reset().await;
    Mock::given(method("GET"))
        .and(path("/api/db-mtime"))
        .respond_with(ResponseTemplate::new(200).set_body_string("1700000002"))
        .mount(&mock_server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/tournaments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "years": ["2026"],
            "by_year": {
                "2026": [{"id": 9001, "name": "2026 Mock PanAm Open", "type": "PANAM", "start_date": "2026-07-22", "end_date": "2026-07-26"}]
            }
        })))
        .mount(&mock_server)
        .await;
    // W/L checksum changed because BD Final was removed!
    Mock::given(method("GET"))
        .and(path("/api/tournament/9001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 9001, "name": "2026 Mock PanAm Open", "start_date": "2026-07-22", "end_date": "2026-07-26", "type": "PANAM",
            "events": [
                {
                    "category": "BS", "age_group": "U15",
                    "players": [
                        {"player_id": "1001", "country": "USA", "name": "Alice USA", "wins": 2, "losses": 0},
                        {"player_id": "1002", "country": "USA", "name": "Bob USA", "wins": 0, "losses": 1}
                    ]
                },
                {
                    "category": "BD", "age_group": "U15",
                    "players": [
                        {"player_id": "1001", "country": "USA", "name": "Alice USA", "wins": 0, "losses": 0},
                        {"player_id": "1002", "country": "USA", "name": "Bob USA", "wins": 0, "losses": 0},
                        {"player_id": "1003", "country": "USA", "name": "Carol USA", "wins": 0, "losses": 0},
                        {"player_id": "1004", "country": "USA", "name": "Dan USA", "wins": 0, "losses": 0}
                    ]
                }
            ]
        })))
        .mount(&mock_server)
        .await;

    // 1001 & 1002 now report edited score "21-10, 21-10" on BS Semi final, and NONE of 1001..1004 report the BD Final
    Mock::given(method("GET"))
        .and(path("/api/player/1001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "usab_id": "1001", "name": "Alice USA", "clubs": ["Fortius"], "states": ["GA"],
            "est_birth_year": 2012, "gender": "M", "inactive": false, "alumni": false,
            "tournaments": [{
                "tournament_id": 9001, "name": "2026 Mock PanAm Open", "start_date": "2026-07-22", "type": "PANAM",
                "events": [{
                    "category": "BS", "age_group": "U15",
                    "matches": [
                        {
                            "event_type": "BS U15", "round": "Semi final", "result": "W", "score": "21-10, 21-10",
                            "opponent": "Bob USA", "opponent_names": ["Bob USA"], "opponent_ids": ["1002"], "opponent_countries": ["USA"],
                            "partner": "", "partner_id": "", "date": "2026-07-23", "duration_minutes": 20
                        },
                        {
                            "event_type": "BS U15", "round": "Final", "result": "W", "score": "21-18, 21-15",
                            "opponent": "Carlos CAN", "opponent_names": ["Carlos CAN"], "opponent_ids": ["bwf_999"], "opponent_countries": ["CAN"],
                            "partner": "", "partner_id": "", "date": "2026-07-24", "duration_minutes": 30
                        }
                    ]
                }]
            }]
        })))
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/player/1002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "usab_id": "1002", "name": "Bob USA", "clubs": ["Synergy"], "states": ["NC"],
            "est_birth_year": 2012, "gender": "M", "inactive": false, "alumni": false,
            "tournaments": [{
                "tournament_id": 9001, "name": "2026 Mock PanAm Open", "start_date": "2026-07-22", "type": "PANAM",
                "events": [{
                    "category": "BS", "age_group": "U15",
                    "matches": [{
                        "event_type": "BS U15", "round": "Semi final", "result": "L", "score": "10-21, 10-21",
                        "opponent": "Alice USA", "opponent_names": ["Alice USA"], "opponent_ids": ["1001"], "opponent_countries": ["USA"],
                        "partner": "", "partner_id": "", "date": "2026-07-23", "duration_minutes": 20
                    }]
                }]
            }]
        })))
        .mount(&mock_server)
        .await;

    for uid in ["1003", "1004"] {
        Mock::given(method("GET"))
            .and(path(format!("/api/player/{uid}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "usab_id": uid, "name": format!("Player {uid}"), "clubs": [], "states": [],
                "est_birth_year": 2012, "gender": "M", "inactive": false, "alumni": false,
                "tournaments": []
            })))
            .mount(&mock_server)
            .await;
    }

    let rep3 = run_feathers_sync(&cfg, &client, &SyncOptions::default(), &os_cfg)
        .await
        .expect("pass 3 sync");
    assert_eq!(rep3.matches_nullified, 1);

    let matches_after = load_all_matches(&mut conn).await.unwrap();
    let doubles_m = matches_after
        .iter()
        .find(|m| m.discipline == Discipline::Doubles)
        .unwrap();
    assert_eq!(doubles_m.status, MatchStatus::Nullified);

    let semi_m = matches_after
        .iter()
        .find(|m| m.round_name.as_deref() == Some("Semi final"))
        .unwrap();
    assert_eq!(semi_m.raw_score.as_deref(), Some("21-10, 21-10"));

    // Both the retroactive score edit and the nullification must be logged in match_audit_log!
    assert_eq!(load_audit_log_count(&mut conn).await.unwrap(), 2);
}

#[tokio::test]
async fn openskill_config_hash_auto_recomputes_on_change_and_skips_when_unchanged() {
    let Some(mut cfg) = test_db_config() else {
        eprintln!("Skipping config-hash integration test (MSSQL env not configured)");
        return;
    };
    cfg.database = "badminton_openskill_cfg_test".to_string();

    let master = cfg.with_database("master");
    let mut mconn = DbConn::connect(&master).await.expect("connect master");
    mconn
        .exec(
            "IF DB_ID(N'badminton_openskill_cfg_test') IS NOT NULL BEGIN \
             ALTER DATABASE [badminton_openskill_cfg_test] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; \
             DROP DATABASE [badminton_openskill_cfg_test]; \
             END;",
            vec![],
        )
        .await
        .expect("drop cfg test db");
    drop(mconn);

    assert_eq!(run_migrations(&cfg).await.expect("migrate"), 2);
    assert_eq!(run_migrations(&cfg).await.expect("migrate idempotent"), 0);

    let mut conn = DbConn::connect(&cfg).await.expect("connect cfg test db");

    // Seed 2 players and 1 completed match
    let p1 = upsert_usab_player(
        &mut conn,
        &UpsertUsabPlayerInput {
            usab_id: "7001".into(),
            name: "Config Test A".into(),
            gender: Some("M".into()),
            clubs: vec![],
            states: vec![],
            est_birth_year: Some(2012),
            is_inactive: false,
            is_alumni: false,
        },
    )
    .await
    .unwrap();
    let p2 = upsert_usab_player(
        &mut conn,
        &UpsertUsabPlayerInput {
            usab_id: "7002".into(),
            name: "Config Test B".into(),
            gender: Some("M".into()),
            clubs: vec![],
            states: vec![],
            est_birth_year: Some(2012),
            is_inactive: false,
            is_alumni: false,
        },
    )
    .await
    .unwrap();
    upsert_match(
        &mut conn,
        &UpsertMatchInput {
            source: MatchSource::Usab,
            match_fingerprint: "cfg_test_fp_1".into(),
            external_key: None,
            tournament_id: None,
            club_event: Some("Test".into()),
            played_date: chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
            discipline: Discipline::Singles,
            category: Some("BS".into()),
            age_group: Some("U15".into()),
            round_name: Some("Final".into()),
            round_order: 80,
            team_a_p1: p1,
            team_a_p2: None,
            team_b_p1: p2,
            team_b_p2: None,
            winner_side: WinnerSide::A,
            raw_score: Some("21-10, 21-12".into()),
            status: MatchStatus::Completed,
            duration_minutes: Some(25),
        },
    )
    .await
    .unwrap();

    // 1. Initial NULL hash must trigger recomputation with stock config
    let stock_cfg = OpenSkillConfig::stock_v5_2_0();
    let first_run = ensure_openskill_config_recomputed(&mut conn, &stock_cfg)
        .await
        .expect("initial config recompute");
    assert!(first_run.is_some());
    let st1 = load_sync_state(&mut conn).await.unwrap();
    assert_eq!(
        st1.openskill_config_hash.as_deref(),
        Some(stock_cfg.config_hash_sha256().as_str())
    );
    let ratings_stock = load_all_ratings(&mut conn).await.unwrap();
    let p1_stock_ord = ratings_stock
        .iter()
        .find(|r| r.player_id == p1 && r.rating_set == domain::RatingSet::Usab)
        .unwrap()
        .ordinal;

    // 2. Same config again must be a zero-recompute no-op
    let noop_run = ensure_openskill_config_recomputed(&mut conn, &stock_cfg)
        .await
        .expect("noop config check");
    assert!(noop_run.is_none());

    // 3. Switching to production v1.0.0 config must automatically trigger recompute & update hash + ratings
    let prod_cfg = OpenSkillConfig::production_v1_0_0();
    let second_run = ensure_openskill_config_recomputed(&mut conn, &prod_cfg)
        .await
        .expect("changed config recompute");
    assert!(second_run.is_some());
    let st2 = load_sync_state(&mut conn).await.unwrap();
    assert_eq!(
        st2.openskill_config_hash.as_deref(),
        Some(prod_cfg.config_hash_sha256().as_str())
    );
    let ratings_prod = load_all_ratings(&mut conn).await.unwrap();
    let p1_prod_ord = ratings_prod
        .iter()
        .find(|r| r.player_id == p1 && r.rating_set == domain::RatingSet::Usab)
        .unwrap()
        .ordinal;
    assert_ne!(p1_stock_ord.to_bits(), p1_prod_ord.to_bits());

    // 4. Upgrading v1.0.0 -> v2.0.0 is also detected and recomputed
    let v2_cfg = OpenSkillConfig::production_v2_0_0();
    let upgrade_run = ensure_openskill_config_recomputed(&mut conn, &v2_cfg)
        .await
        .expect("v2 config recompute");
    assert!(upgrade_run.is_some());
    let st3 = load_sync_state(&mut conn).await.unwrap();
    assert_eq!(
        st3.openskill_config_hash.as_deref(),
        Some(v2_cfg.config_hash_sha256().as_str())
    );

    // 5. Subsequent check with production config is a no-op
    let noop_prod = ensure_openskill_config_recomputed(&mut conn, &v2_cfg)
        .await
        .expect("noop prod check");
    assert!(noop_prod.is_none());
}

/// What [`load_order_sample`] stored for the two international players and the retired match.
#[derive(Debug, PartialEq)]
struct LoadOrderResult {
    singles_and_mixed_gender: Option<String>,
    mixed_only_gender: Option<String>,
    retired_score: Option<String>,
    retired_status: MatchStatus,
}

/// Load one small tournament into an empty database. Profiles are fetched in USAB ID order, so
/// swapping the two IDs loads the same matches in the opposite order.
///
/// - Mixed doubles: the winner (with "Intl Singles And Mixed") beat the loser (with
///   "Intl Mixed Only") by retirement. It is on both profiles, each from its own side.
/// - Girls singles: the loser beat "Intl Singles And Mixed". It is on the loser's profile only.
async fn load_order_sample(cfg: &DbConfig, winner_id: &str, loser_id: &str) -> LoadOrderResult {
    reset_db(cfg).await;
    run_migrations(cfg).await.expect("migrate");

    let server = MockServer::start().await;
    let get = |p: String, body: serde_json::Value| {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
    };

    Mock::given(method("GET"))
        .and(path("/api/db-mtime"))
        .respond_with(ResponseTemplate::new(200).set_body_string("1700000001"))
        .mount(&server)
        .await;
    get(
        "/api/tournaments".into(),
        json!({
            "years": ["2026"],
            "by_year": {"2026": [{"id": 9101, "name": "Load Order Open", "start_date": "2026-07-22", "end_date": "2026-07-26"}]}
        }),
    )
    .await;
    get(
        "/api/tournament/9101".into(),
        json!({
            "id": 9101, "name": "Load Order Open", "start_date": "2026-07-22", "end_date": "2026-07-26",
            "events": [
                {"category": "XD", "age_group": "U17", "players": [
                    {"player_id": winner_id, "country": "USA", "name": "Winner USA", "wins": 1, "losses": 0},
                    {"player_id": "bwf_1", "country": "CAN", "name": "Intl Singles And Mixed", "wins": 1, "losses": 0},
                    {"player_id": loser_id, "country": "USA", "name": "Loser USA", "wins": 0, "losses": 1},
                    {"player_id": "bwf_2", "country": "CAN", "name": "Intl Mixed Only", "wins": 0, "losses": 1}
                ]},
                {"category": "GS", "age_group": "U17", "players": [
                    {"player_id": loser_id, "country": "USA", "name": "Loser USA", "wins": 1, "losses": 0},
                    {"player_id": "bwf_1", "country": "CAN", "name": "Intl Singles And Mixed", "wins": 0, "losses": 1}
                ]}
            ]
        }),
    )
    .await;

    let profile = |id: &str, name: &str, gender: &str, events: serde_json::Value| {
        json!({
            "usab_id": id, "name": name, "clubs": [], "states": [], "gender": gender,
            "tournaments": [{
                "tournament_id": 9101, "name": "Load Order Open", "start_date": "2026-07-22",
                "events": events
            }]
        })
    };
    get(
        format!("/api/player/{winner_id}"),
        profile(
            winner_id,
            "Winner USA",
            "M",
            json!([{"category": "XD", "age_group": "U17", "matches": [{
                "event_type": "XD U17", "round": "Final", "result": "W", "score": "Retired(21-15, 6-11)",
                "opponent_names": ["Loser USA", "Intl Mixed Only"],
                "opponent_ids": [loser_id, "bwf_2"], "opponent_countries": ["USA", "CAN"],
                "partner": "Intl Singles And Mixed", "partner_id": "bwf_1", "date": "2026-07-24"
            }]}]),
        ),
    )
    .await;
    get(
        format!("/api/player/{loser_id}"),
        profile(
            loser_id,
            "Loser USA",
            "F",
            json!([
                {"category": "GS", "age_group": "U17", "matches": [{
                    "event_type": "GS U17", "round": "Final", "result": "W", "score": "21-18, 21-15",
                    "opponent_names": ["Intl Singles And Mixed"],
                    "opponent_ids": ["bwf_1"], "opponent_countries": ["CAN"],
                    "partner": "", "partner_id": "", "date": "2026-07-24"
                }]},
                {"category": "XD", "age_group": "U17", "matches": [{
                    "event_type": "XD U17", "round": "Final", "result": "L", "score": "Retired(15-21, 11-6)",
                    "opponent_names": ["Winner USA", "Intl Singles And Mixed"],
                    "opponent_ids": [winner_id, "bwf_1"], "opponent_countries": ["USA", "CAN"],
                    "partner": "Intl Mixed Only", "partner_id": "bwf_2", "date": "2026-07-24"
                }]}
            ]),
        ),
    )
    .await;

    let client = FeathersClient::fast_for_test(server.uri()).unwrap();
    run_feathers_sync(
        cfg,
        &client,
        &SyncOptions::default(),
        &OpenSkillConfig::default(),
    )
    .await
    .expect("load-order sync");

    let mut conn = DbConn::connect(cfg).await.unwrap();
    let players = load_all_players(&mut conn).await.unwrap();
    assert_eq!(players.len(), 4);
    let gender_of = |name: &str| {
        let p = players.iter().find(|p| p.name == name).unwrap();
        assert!(p.is_international);
        p.gender.clone()
    };
    let matches = load_all_matches(&mut conn).await.unwrap();
    assert_eq!(matches.len(), 2);
    let retired = matches
        .iter()
        .find(|m| m.category.as_deref() == Some("XD"))
        .unwrap();
    LoadOrderResult {
        singles_and_mixed_gender: gender_of("Intl Singles And Mixed"),
        mixed_only_gender: gender_of("Intl Mixed Only"),
        retired_score: retired.raw_score.clone(),
        retired_status: retired.status,
    }
}

#[tokio::test]
async fn stored_gender_and_retired_score_do_not_depend_on_load_order() {
    let Some(mut cfg) = test_db_config() else {
        eprintln!("Skipping load-order integration test (MSSQL env not configured)");
        return;
    };
    cfg.database = "badminton_openskill_load_order_test".to_string();

    let winner_first = load_order_sample(&cfg, "1001", "1002").await;
    let loser_first = load_order_sample(&cfg, "1002", "1001").await;

    assert_eq!(winner_first, loser_first);
    assert_eq!(
        winner_first,
        LoadOrderResult {
            singles_and_mixed_gender: Some("F".into()),
            mixed_only_gender: None,
            retired_score: Some("21-15, 6-11 Ret.".into()),
            retired_status: MatchStatus::Retired,
        }
    );
}

/// The tournament lists only 1001. The others are found through profiles: 1001 played 1002, who
/// played 1003, who played 1004, whose profile is missing at first.
#[tokio::test]
async fn full_sync_fetches_profiles_of_players_first_seen_as_opponents() {
    let Some(mut cfg) = test_db_config() else {
        eprintln!("Skipping opponent-profile integration test (MSSQL env not configured)");
        return;
    };
    cfg.database = "badminton_openskill_opponent_profile_test".to_string();
    reset_db(&cfg).await;
    run_migrations(&cfg).await.expect("migrate");

    let server = MockServer::start().await;
    let client = FeathersClient::fast_for_test(server.uri()).unwrap();
    let os_cfg = OpenSkillConfig::default();
    let get = |p: &str, body: serde_json::Value| {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
    };
    let mtime = |value: &str| {
        Mock::given(method("GET"))
            .and(path("/api/db-mtime"))
            .respond_with(ResponseTemplate::new(200).set_body_string(value))
            .up_to_n_times(1)
            .mount(&server)
    };
    // `matches`: (round, result, opponent ID)
    let profile = |id: &str, matches: &[(&str, &str, &str)]| {
        let matches: Vec<_> = matches
            .iter()
            .map(|(round, result, opp)| {
                json!({
                    "event_type": "GS U17", "round": round, "result": result,
                    "score": if *result == "W" { "21-10, 21-10" } else { "10-21, 10-21" },
                    "opponent_names": [format!("Player {opp}")], "opponent_ids": [opp],
                    "opponent_countries": ["USA"], "partner": "", "partner_id": "",
                    "date": "2026-07-24"
                })
            })
            .collect();
        json!({
            "usab_id": id, "name": format!("Player {id}"), "clubs": ["Club"], "states": ["GA"],
            "gender": "F",
            "tournaments": [{
                "tournament_id": 9201, "name": "Opponent Open", "start_date": "2026-07-22",
                "events": [{"category": "GS", "age_group": "U17", "matches": matches}]
            }]
        })
    };

    get(
        "/api/tournaments",
        json!({
            "years": ["2026"],
            "by_year": {"2026": [{"id": 9201, "name": "Opponent Open", "start_date": "2026-07-22", "end_date": "2026-07-26"}]}
        }),
    )
    .await;
    get(
        "/api/tournament/9201",
        json!({
            "id": 9201, "name": "Opponent Open", "start_date": "2026-07-22", "end_date": "2026-07-26",
            "events": [{"category": "GS", "age_group": "U17", "players": [
                {"player_id": "1001", "country": "USA", "name": "Player 1001", "wins": 1, "losses": 0}
            ]}]
        }),
    )
    .await;
    get(
        "/api/player/1001",
        profile("1001", &[("Final", "W", "1002")]),
    )
    .await;
    get(
        "/api/player/1002",
        profile(
            "1002",
            &[("Final", "L", "1001"), ("Semi final", "W", "1003")],
        ),
    )
    .await;
    get(
        "/api/player/1003",
        profile(
            "1003",
            &[("Semi final", "L", "1002"), ("Quarter final", "W", "1004")],
        ),
    )
    .await;

    // A limited sync stays limited
    mtime("1700000001").await;
    let limited = SyncOptions {
        limit_tournaments: Some(1),
        rolling_sweep_limit: 0,
        ..Default::default()
    };
    let rep = run_feathers_sync(&cfg, &client, &limited, &os_cfg)
        .await
        .expect("limited sync");
    assert_eq!(rep.players_synced, 1);

    // A full sync picks up 1002, stored without a profile by the sync above, then finds 1003
    // and 1004 on the way. 1004's missing profile (404) doesn't leave the sync incomplete.
    let full = SyncOptions {
        rolling_sweep_limit: 0,
        ..Default::default()
    };
    mtime("1700000001").await;
    let rep = run_feathers_sync(&cfg, &client, &full, &os_cfg)
        .await
        .expect("full sync");
    assert_eq!(rep.players_synced, 2);
    assert_eq!(rep.matches_nullified, 0);

    let mut conn = DbConn::connect(&cfg).await.unwrap();
    let genders = |players: Vec<domain::Player>| -> Vec<(String, Option<String>)> {
        let mut v: Vec<_> = players
            .into_iter()
            .map(|p| (p.usab_id.unwrap(), p.gender))
            .collect();
        v.sort();
        v
    };
    let f = || Some("F".to_string());
    assert_eq!(
        genders(load_all_players(&mut conn).await.unwrap()),
        vec![
            ("1001".into(), f()),
            ("1002".into(), f()),
            ("1003".into(), f()),
            ("1004".into(), None),
        ]
    );
    assert_eq!(load_all_matches(&mut conn).await.unwrap().len(), 3);
    assert_eq!(
        load_sync_state(&mut conn)
            .await
            .unwrap()
            .feathers_db_mtime
            .as_deref(),
        Some("1700000001")
    );

    // The next sync retries only 1004, whose profile now exists
    get(
        "/api/player/1004",
        profile("1004", &[("Quarter final", "L", "1003")]),
    )
    .await;
    mtime("1700000002").await;
    let rep = run_feathers_sync(&cfg, &client, &full, &os_cfg)
        .await
        .expect("retry sync");
    assert_eq!(rep.players_synced, 1);
    assert!(
        load_all_players(&mut conn)
            .await
            .unwrap()
            .iter()
            .all(|p| p.gender.as_deref() == Some("F"))
    );
}

/// 16feathers.org sometimes links an opponent to someone else with the same name, which used to store
/// one match under two players. In the sample, 1001 lists four opponents:
///
/// - "Sam Lee" as 2001, but 2002 is the Sam Lee with the match on their own profile.
/// - "Kim Park" as a foreign ID with no country, but 2003 has the match on their own profile.
/// - "Lone Foreigner", whose country only a later tournament gives.
/// - "Ann Wu" twice in one round with the same score: 2004 and 2005 both have it, so both are real.
#[tokio::test]
async fn match_linked_to_a_same_named_player_is_counted_once() {
    let Some(mut cfg) = test_db_config() else {
        eprintln!("Skipping same-name integration test (MSSQL env not configured)");
        return;
    };
    cfg.database = "badminton_openskill_same_name_test".to_string();
    reset_db(&cfg).await;
    run_migrations(&cfg).await.expect("migrate");

    let server = MockServer::start().await;
    let client = FeathersClient::fast_for_test(server.uri()).unwrap();
    let os_cfg = OpenSkillConfig::default();
    let get = |p: &str, body: serde_json::Value| {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
    };
    let mtime = |value: &str| {
        Mock::given(method("GET"))
            .and(path("/api/db-mtime"))
            .respond_with(ResponseTemplate::new(200).set_body_string(value))
            .up_to_n_times(1)
            .mount(&server)
    };
    // `matches`: (round, result, opponent name, opponent ID)
    let profile = |id: &str, name: &str, matches: &[(&str, &str, &str, &str)]| {
        let matches: Vec<_> = matches
            .iter()
            .map(|(round, result, opp_name, opp_id)| {
                json!({
                    "event_type": "GS U17", "round": round, "result": result,
                    "score": if *result == "W" { "21-10, 21-10" } else { "10-21, 10-21" },
                    "opponent_names": [opp_name], "opponent_ids": [opp_id],
                    "opponent_countries": [""], "partner": "", "partner_id": "",
                    "date": "2026-07-24"
                })
            })
            .collect();
        json!({
            "usab_id": id, "name": name, "clubs": [], "states": [], "gender": "F",
            "tournaments": [{
                "tournament_id": 9301, "name": "Same Name Open", "start_date": "2026-07-22",
                "events": [{"category": "GS", "age_group": "U17", "matches": matches}]
            }]
        })
    };

    get(
        "/api/tournaments",
        json!({
            "years": ["2026"],
            "by_year": {"2026": [
                {"id": 9301, "name": "Same Name Open", "start_date": "2026-07-22", "end_date": "2026-07-26"},
                {"id": 9302, "name": "Later Open", "start_date": "2026-09-22", "end_date": "2026-09-26"}
            ]}
        }),
    )
    .await;
    get(
        "/api/tournament/9301",
        json!({
            "id": 9301, "name": "Same Name Open", "start_date": "2026-07-22", "end_date": "2026-07-26",
            "events": [{"category": "GS", "age_group": "U17", "players": [
                {"player_id": "1001", "country": "USA", "name": "Olive USA", "wins": 5, "losses": 0},
                {"player_id": "2002", "country": "USA", "name": "Sam Lee", "wins": 0, "losses": 1},
                {"player_id": "2003", "country": "USA", "name": "Kim Park", "wins": 0, "losses": 1}
            ]}]
        }),
    )
    .await;
    get(
        "/api/tournament/9302",
        json!({
            "id": 9302, "name": "Later Open", "start_date": "2026-09-22", "end_date": "2026-09-26",
            "events": [{"category": "GS", "age_group": "U17", "players": [
                {"player_id": "bwf_7", "country": "CAN", "name": "Lone Foreigner", "wins": 0, "losses": 0},
                {"player_id": "bwf_5", "country": "CAN", "name": "Kim Park", "wins": 0, "losses": 0}
            ]}]
        }),
    )
    .await;
    get(
        "/api/player/1001",
        profile(
            "1001",
            "Olive USA",
            &[
                ("Round of 16", "W", "Sam Lee", "2001"),
                ("Quarter final", "W", "Kim Park", "bwf_5"),
                ("Semi final", "W", "Lone Foreigner", "bwf_7"),
                ("Round robin", "W", "Ann Wu", "2004"),
                ("Round robin", "W", "Ann Wu", "2005"),
            ],
        ),
    )
    .await;
    get("/api/player/2001", profile("2001", "Sam Lee", &[])).await;
    for (id, name, round) in [
        ("2002", "Sam Lee", "Round of 16"),
        ("2003", "Kim Park", "Quarter final"),
        ("2004", "Ann Wu", "Round robin"),
        ("2005", "Ann Wu", "Round robin"),
    ] {
        get(
            &format!("/api/player/{id}"),
            profile(id, name, &[(round, "L", "Olive USA", "1001")]),
        )
        .await;
    }

    // Who beat whom: the opponents of 1001 in active matches, by USAB ID or international key
    async fn active_opponents(conn: &mut DbConn) -> Vec<String> {
        let players = load_all_players(conn).await.unwrap();
        let key = |pid: i64| {
            let p = players.iter().find(|p| p.player_id == pid).unwrap();
            p.usab_id.clone().or(p.international_key.clone()).unwrap()
        };
        let mut opponents: Vec<String> = load_all_matches(conn)
            .await
            .unwrap()
            .iter()
            .filter(|m| m.status != MatchStatus::Nullified)
            .flat_map(|m| [key(m.team_a_p1), key(m.team_b_p1)])
            .filter(|k| k != "1001")
            .collect();
        opponents.sort();
        opponents
    }
    let expected = vec!["2002", "2003", "2004", "2005", "intl:INTL:lone foreigner"];

    let forced = SyncOptions {
        force: true,
        rolling_sweep_limit: 0,
        ..Default::default()
    };
    mtime("1700000001").await;
    let rep = run_feathers_sync(&cfg, &client, &forced, &os_cfg)
        .await
        .expect("first load");
    assert_eq!(rep.matches_nullified, 2);
    let mut conn = DbConn::connect(&cfg).await.unwrap();
    assert_eq!(active_opponents(&mut conn).await, expected);

    // A repeat load changes nothing and logs nothing
    let audit_count = load_audit_log_count(&mut conn).await.unwrap();
    mtime("1700000001").await;
    let rep = run_feathers_sync(&cfg, &client, &forced, &os_cfg)
        .await
        .expect("repeat load");
    assert_eq!((rep.matches_changed, rep.matches_nullified), (0, 0));
    assert_eq!(active_opponents(&mut conn).await, expected);
    assert_eq!(load_audit_log_count(&mut conn).await.unwrap(), audit_count);

    // Nor does a limited one, which doesn't look for duplicates
    mtime("1700000001").await;
    let limited = SyncOptions {
        limit_players: Some(1),
        ..forced.clone()
    };
    let rep = run_feathers_sync(&cfg, &client, &limited, &os_cfg)
        .await
        .expect("limited load");
    assert_eq!((rep.players_synced, rep.matches_changed), (1, 0));
    assert_eq!(active_opponents(&mut conn).await, expected);

    // A database that already has the duplicates is repaired by an ordinary sync, even though no
    // tournament changed
    conn.exec(
        "UPDATE dbo.matches SET status = N'completed' WHERE status = N'nullified';",
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(active_opponents(&mut conn).await.len(), 7);
    mtime("1700000002").await;
    let ordinary = SyncOptions {
        rolling_sweep_limit: 0,
        ..Default::default()
    };
    let rep = run_feathers_sync(&cfg, &client, &ordinary, &os_cfg)
        .await
        .expect("repair sync");
    assert_eq!(rep.tournaments_changed, 0);
    assert_eq!(rep.matches_nullified, 2);
    assert_eq!(active_opponents(&mut conn).await, expected);
}

/// ID, name and country.
type SitePlayer<'a> = (&'a str, &'a str, &'a str);
/// ID, date and players.
type SiteTournament<'a> = (i64, &'a str, &'a [SitePlayer<'a>]);
/// Result, partner (ID and name) and opponents.
type SiteDoubles<'a> = (&'a str, (&'a str, &'a str), [SitePlayer<'a>; 2]);

/// Replace everything the mock site serves.
async fn serve_site(
    server: &MockServer,
    mtime: &str,
    tournaments: &[SiteTournament<'_>],
    profiles: &[serde_json::Value],
) {
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/api/db-mtime"))
        .respond_with(ResponseTemplate::new(200).set_body_string(mtime))
        .mount(server)
        .await;
    let get = |p: String, body: serde_json::Value| {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
    };
    let list: Vec<_> = tournaments
        .iter()
        .map(|(id, date, _)| json!({"id": id, "name": format!("Open {id}"), "start_date": date, "end_date": date}))
        .collect();
    get(
        "/api/tournaments".into(),
        json!({"years": ["2026"], "by_year": {"2026": list}}),
    )
    .await;
    for (id, date, players) in tournaments {
        // The mtime stands in for the win count, so that each new mtime changes the checksum
        let wins: i64 = mtime.parse().unwrap();
        let players: Vec<_> = players
            .iter()
            .map(|(pid, name, country)| {
                json!({"player_id": pid, "name": name, "country": country, "wins": wins, "losses": 0})
            })
            .collect();
        get(
            format!("/api/tournament/{id}"),
            json!({
                "id": id, "name": format!("Open {id}"), "start_date": date, "end_date": date,
                "events": [{"category": "BD", "age_group": "U17", "players": players}]
            }),
        )
        .await;
    }
    for profile in profiles {
        let id = profile["usab_id"].as_str().unwrap();
        get(format!("/api/player/{id}"), profile.clone()).await;
    }
}

/// A profile with one boys' doubles match in tournament 9401, or none.
fn doubles_profile(id: &str, name: &str, doubles: Option<SiteDoubles<'_>>) -> serde_json::Value {
    let matches: Vec<_> = doubles
        .iter()
        .map(|(result, partner, opponents)| {
            json!({
                "event_type": "BD U17", "round": "Final", "result": result,
                "score": if *result == "W" { "21-10, 21-10" } else { "10-21, 10-21" },
                "opponent_ids": opponents.map(|o| o.0), "opponent_names": opponents.map(|o| o.1),
                "opponent_countries": opponents.map(|o| o.2),
                "partner_id": partner.0, "partner": partner.1, "date": "2026-07-24"
            })
        })
        .collect();
    json!({
        "usab_id": id, "name": name, "clubs": [], "states": [], "gender": "M",
        "tournaments": [{
            "tournament_id": 9401, "name": "Open 9401", "start_date": "2026-07-24",
            "events": [{"category": "BD", "age_group": "U17", "matches": matches}]
        }]
    })
}

/// The players of each active match, by USAB ID or international key.
async fn active_lineups(cfg: &DbConfig) -> Vec<Vec<String>> {
    let mut conn = DbConn::connect(cfg).await.unwrap();
    let players = load_all_players(&mut conn).await.unwrap();
    load_all_matches(&mut conn)
        .await
        .unwrap()
        .iter()
        .filter(|m| m.status != MatchStatus::Nullified)
        .map(|m| {
            let mut keys: Vec<String> = [
                Some(m.team_a_p1),
                m.team_a_p2,
                Some(m.team_b_p1),
                m.team_b_p2,
            ]
            .into_iter()
            .flatten()
            .map(|pid| {
                let p = players.iter().find(|p| p.player_id == pid).unwrap();
                p.usab_id.clone().or(p.international_key.clone()).unwrap()
            })
            .collect();
            keys.sort();
            keys
        })
        .collect()
}

#[tokio::test]
async fn same_name_duplicates_survive_upstream_corrections_and_partial_syncs() {
    let Some(mut cfg) = test_db_config() else {
        eprintln!("Skipping same-name corrections integration test (MSSQL env not configured)");
        return;
    };
    cfg.database = "badminton_openskill_same_name_fix_test".to_string();
    let server = MockServer::start().await;
    let client = FeathersClient::fast_for_test(server.uri()).unwrap();
    let os_cfg = OpenSkillConfig::default();
    let ordinary = SyncOptions {
        rolling_sweep_limit: 0,
        ..Default::default()
    };
    let sync = async |opts: &SyncOptions| {
        run_feathers_sync(&cfg, &client, opts, &os_cfg)
            .await
            .expect("sync")
    };
    let fresh_db = async || {
        reset_db(&cfg).await;
        run_migrations(&cfg).await.expect("migrate");
    };
    let (pat, quin, rae) = (("1001", "Pat"), ("1002", "Quin"), ("3001", "Rae"));
    let usa = |p: (&'static str, &'static str)| (p.0, p.1, "USA");

    // --- A nullified copy is restored when the other copy vanishes: Sky's country is known, then not
    fresh_db().await;
    let sky = ("bwf_9", "Sky", "");
    let profiles = [
        doubles_profile("1001", "Pat", Some(("W", quin, [usa(rae), sky]))),
        doubles_profile("1002", "Quin", Some(("W", pat, [usa(rae), sky]))),
        doubles_profile(
            "3001",
            "Rae",
            Some(("L", ("bwf_9", "Sky"), [usa(pat), usa(quin)])),
        ),
    ];
    let listed =
        |sky_country: &'static str| [usa(pat), usa(quin), usa(rae), ("bwf_9", "Sky", sky_country)];
    for (mtime, country, key) in [
        ("1", "", "intl:INTL:sky"),
        ("2", "CAN", "intl:CAN:sky"),
        ("3", "", "intl:INTL:sky"),
    ] {
        serve_site(
            &server,
            mtime,
            &[(9401, "2026-07-24", &listed(country))],
            &profiles,
        )
        .await;
        sync(&ordinary).await;
        assert_eq!(active_lineups(&cfg).await, [["1001", "1002", "3001", key]]);
    }

    // --- A limited sync reuses the country stored for a tournament it doesn't fetch
    fresh_db().await;
    let older = (9401, "2026-07-24", &listed("CAN")[..]);
    serve_site(&server, "1", &[older], &profiles).await;
    sync(&ordinary).await;
    let newer = (9402, "2026-09-24", &[usa(rae)][..]);
    serve_site(&server, "2", &[older, newer], &profiles).await;
    let rep = sync(&SyncOptions {
        limit_tournaments: Some(1),
        ..ordinary.clone()
    })
    .await;
    assert_eq!(rep.players_synced, 1);
    assert_eq!(
        active_lineups(&cfg).await,
        [["1001", "1002", "3001", "intl:CAN:sky"]]
    );

    // --- A USAB player whose own profile lost the match isn't preferred over the corrected link,
    // even though only one other player's profile was fetched
    fresh_db().await;
    let sam = ("2003", "Sam");
    let only_pat = [usa(pat)];
    serve_site(
        &server,
        "1",
        &[(9401, "2026-07-24", &only_pat)],
        &[
            doubles_profile("1001", "Pat", Some(("W", quin, [usa(rae), usa(sam)]))),
            doubles_profile("1002", "Quin", Some(("W", pat, [usa(rae), usa(sam)]))),
            doubles_profile("3001", "Rae", Some(("L", sam, [usa(pat), usa(quin)]))),
            doubles_profile("2003", "Sam", Some(("L", rae, [usa(pat), usa(quin)]))),
        ],
    )
    .await;
    sync(&ordinary).await;
    assert_eq!(
        active_lineups(&cfg).await,
        [["1001", "1002", "2003", "3001"]]
    );
    serve_site(
        &server,
        "2",
        &[(9401, "2026-07-24", &only_pat)],
        &[
            doubles_profile(
                "1001",
                "Pat",
                Some(("W", quin, [usa(rae), ("bwf_3", "Sam", "")])),
            ),
            doubles_profile("2003", "Sam", None),
        ],
    )
    .await;
    assert_eq!(sync(&ordinary).await.players_synced, 2);
    assert_eq!(
        active_lineups(&cfg).await,
        [["1001", "1002", "3001", "intl:INTL:sam"]]
    );

    // --- A player's own profile counts even if it has the wrong partner. Rae's lists the other Sky
    // (3003), and Pat's lists a Canadian Rae.
    fresh_db().await;
    let sky = ("3002", "Sky");
    serve_site(
        &server,
        "1",
        &[(
            9401,
            "2026-07-24",
            &[usa(pat), usa(quin), usa(rae), usa(sky)],
        )],
        &[
            doubles_profile(
                "1001",
                "Pat",
                Some(("W", quin, [("bwf_8", "Rae", "CAN"), usa(sky)])),
            ),
            doubles_profile("1002", "Quin", Some(("W", pat, [usa(rae), usa(sky)]))),
            doubles_profile(
                "3001",
                "Rae",
                Some(("L", ("3003", "Sky"), [usa(pat), usa(quin)])),
            ),
            doubles_profile("3002", "Sky", Some(("L", rae, [usa(pat), usa(quin)]))),
            doubles_profile("3003", "Sky", None),
        ],
    )
    .await;
    assert_eq!(sync(&ordinary).await.matches_nullified, 2);
    assert_eq!(
        active_lineups(&cfg).await,
        [["1001", "1002", "3001", "3002"]]
    );
}
