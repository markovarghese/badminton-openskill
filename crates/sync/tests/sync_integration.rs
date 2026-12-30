use db::{
    DbConfig, DbConn, load_all_matches, load_all_players, load_audit_log_count, run_migrations,
};
use domain::{Discipline, MatchStatus, OpenSkillConfig};
use serde_json::json;
use std::time::Duration;
use sync::{FeathersClient, SyncOptions, run_feathers_sync};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn test_db_config() -> Option<DbConfig> {
    let mut cfg = if let Ok(raw) = std::env::var("MSSQL_TEST_CONNECTION_STRING") {
        DbConfig::parse_connection_string(&raw).ok()?
    } else {
        DbConfig::from_env().ok()?
    };
    cfg.database = "badminton_openskill_sync_test".to_string();
    cfg.wake_retry_budget = Duration::from_secs(20);
    Some(cfg)
}

async fn reset_db(cfg: &DbConfig) {
    let master = cfg.with_database("master");
    let mut conn = DbConn::connect(&master).await.expect("connect master");
    conn.exec(
        "IF DB_ID(N'badminton_openskill_sync_test') IS NOT NULL BEGIN \
         ALTER DATABASE [badminton_openskill_sync_test] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; \
         DROP DATABASE [badminton_openskill_sync_test]; \
         END;",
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
