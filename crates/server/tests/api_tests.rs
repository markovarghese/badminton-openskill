use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use chrono::{NaiveDate, Utc};
use db::DatabaseSnapshot;
use domain::{
    Discipline, MatchRecord, MatchSource, MatchStatus, OpenSkillConfig, Player, PlayerRating,
    RatingSet, SyncState, Tournament, WinnerSide, us_central_date,
};
use ratings::{Rating, ordinal, replay_all};
use serde_json::{Value, json};
use server::{
    AppState, DateClock, RankingsCache, RateLimitConfig, build_router, build_router_with_analytics,
    build_router_with_options,
};
use std::path::Path;
use std::sync::Arc;
use tower::ServiceExt;

fn sample_snapshot() -> DatabaseSnapshot {
    let cfg = OpenSkillConfig::default();
    let players = vec![
        Player {
            player_id: 1,
            usab_id: Some("100001".into()),
            club_player_key: Some("jordan".into()),
            international_key: None,
            name: "Jordan Lee".into(),
            gender: Some("M".into()),
            clubs: vec!["Northside".into()],
            states: vec!["GA".into()],
            est_birth_year: Some(2016),
            country: Some("USA".into()),
            is_international: false,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        },
        Player {
            player_id: 2,
            usab_id: None,
            club_player_key: Some("alex".into()),
            international_key: None,
            name: "Alex Chen".into(),
            gender: Some("M".into()),
            clubs: vec!["Metro".into()],
            states: vec!["TX".into()],
            est_birth_year: Some(1994),
            country: Some("USA".into()),
            is_international: false,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        },
        Player {
            player_id: 3,
            usab_id: None,
            club_player_key: None,
            international_key: Some("intl:CAN:sam rivera".into()),
            name: "Sam Rivera".into(),
            gender: Some("M".into()),
            clubs: vec![],
            states: vec![],
            est_birth_year: Some(2013),
            country: Some("CAN".into()),
            is_international: true,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        },
        Player {
            player_id: 4,
            usab_id: Some("100002".into()),
            club_player_key: None,
            international_key: None,
            name: "Casey Kim".into(),
            gender: Some("M".into()),
            clubs: vec!["Westside".into()],
            states: vec!["NC".into()],
            est_birth_year: Some(2014),
            country: Some("USA".into()),
            is_international: false,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        },
    ];

    let matches = vec![
        MatchRecord {
            match_id: 1,
            source: MatchSource::Usab,
            match_fingerprint: "fp1".into(),
            external_key: None,
            tournament_id: Some(26028),
            club_event: None,
            played_date: NaiveDate::from_ymd_opt(2026, 7, 23).unwrap(),
            discipline: Discipline::Singles,
            category: Some("BS".into()),
            age_group: Some("U13".into()),
            round_name: Some("Final".into()),
            round_order: 80,
            team_a_p1: 1,
            team_a_p2: None,
            team_b_p1: 3,
            team_b_p2: None,
            winner_side: WinnerSide::A,
            raw_score: Some("21-15, 21-14".into()),
            status: MatchStatus::Completed,
            duration_minutes: Some(24),
            updated_at: Utc::now(),
        },
        MatchRecord {
            match_id: 2,
            source: MatchSource::Club,
            match_fingerprint: "fp2".into(),
            external_key: Some("c1".into()),
            tournament_id: None,
            club_event: Some("Friday Ladder".into()),
            played_date: NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
            discipline: Discipline::Singles,
            category: None,
            age_group: None,
            round_name: None,
            round_order: 0,
            team_a_p1: 2,
            team_a_p2: None,
            team_b_p1: 1,
            team_b_p2: None,
            winner_side: WinnerSide::A,
            raw_score: Some("21-18, 21-17".into()),
            status: MatchStatus::Completed,
            duration_minutes: None,
            updated_at: Utc::now(),
        },
    ];

    let tournaments = vec![Tournament {
        tournament_id: 26028,
        source: MatchSource::Usab,
        name: "2026 Pan Am Junior".into(),
        tournament_type: Some("PANAM".into()),
        start_date: Some(NaiveDate::from_ymd_opt(2026, 7, 22).unwrap()),
        end_date: Some(NaiveDate::from_ymd_opt(2026, 7, 26).unwrap()),
        region: None,
        city: Some("Joao Pessoa".into()),
        state: Some("Brazil".into()),
        wl_checksum_sha256: None,
        last_synced_at: None,
    }];

    let replay = replay_all(&players, &matches, &[], &cfg);
    DatabaseSnapshot {
        players,
        tournaments,
        matches,
        overrides: vec![],
        ratings: replay.ratings,
        history: replay.history,
        sync_state: SyncState::default(),
    }
}

fn sample_app_state() -> AppState {
    let cache = RankingsCache::from_snapshot(sample_snapshot(), OpenSkillConfig::default());
    AppState::new(Arc::new(cache), "0.1.0".into(), "testsha".into())
}

async fn get_json(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (status, val)
}

/// Fails if any object key anywhere in `v` could expose an exact age or birth date.
/// Age groups (`age_group`, `age_groups`) are fine; birth years, birth dates and ages are not.
fn assert_no_birth_data(v: &Value, endpoint: &str) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                let key = k.to_ascii_lowercase();
                assert!(
                    !(key.contains("birth")
                        || key == "dob"
                        || key == "age"
                        || key.ends_with("_age")),
                    "{endpoint} exposes `{k}`; only age groups may be public"
                );
                assert_no_birth_data(child, endpoint);
            }
        }
        Value::Array(items) => items.iter().for_each(|i| assert_no_birth_data(i, endpoint)),
        _ => {}
    }
}

#[tokio::test]
async fn serves_all_read_only_api_endpoints_from_in_memory_cache() {
    let app = build_router(sample_app_state(), Path::new("./nonexistent-dist"));

    // 1. /api/health
    let (st, health) = get_json(&app, "/api/health").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["app_version"], "0.1.0");
    assert_eq!(health["players_count"], 4);

    // 2. /api/meta
    let (st, meta) = get_json(&app, "/api/meta").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(meta["club_matches_count"], 1);
    assert_eq!(meta["openskill"]["limit_sigma"], true);
    assert_eq!(meta["openskill"]["beta"], 8.0);
    assert_eq!(meta["openskill"]["tau"], 0.0);
    assert!(
        meta["model_validation"]["heldout_matches"]
            .as_u64()
            .unwrap()
            > 20_000
    );
    assert!(
        meta["model_validation"]["openskill_log_loss"]
            .as_f64()
            .unwrap()
            < 0.47
    );
    assert!(
        meta["model_validation"]["openskill_log_loss"]
            .as_f64()
            .unwrap()
            < meta["model_validation"]["elo_log_loss"].as_f64().unwrap()
    );

    // 3. /api/rankings with international filter
    let (st, r_all) = get_json(&app, "/api/rankings?set=usab&discipline=singles").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r_all["total"], 2);
    assert!(r_all["items"][0].get("age_group").is_some());
    assert_no_birth_data(&r_all, "/api/rankings");

    let (st, r_no_intl) = get_json(
        &app,
        "/api/rankings?set=usab&discipline=singles&include_international=false",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r_no_intl["total"], 1);
    assert_eq!(
        r_no_intl["items"][0]["feathers_url"],
        "https://www.16feathers.org/#player/100001"
    );

    // 4. /api/players/1 and natural-key routes (/usab/, /club/, /intl/)
    let (st, detail) = get_json(&app, "/api/players/1").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(detail["name"], "Jordan Lee");
    assert_eq!(detail["player_key"], "usab:100001");
    assert_eq!(detail["player_url"], "/players/usab/100001");
    assert_eq!(detail["ratings"]["usab_singles"]["ladder_total"], 2);
    assert_eq!(detail["matches"].as_array().unwrap().len(), 2);

    let (st, by_usab) = get_json(&app, "/api/players/usab/100001").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(by_usab["player_id"], 1);
    // Estimated birth years stay internal: the public API exposes only the age group.
    assert!(by_usab.get("est_birth_year").is_none());
    assert!(by_usab.get("age_group").is_some());
    assert_no_birth_data(&detail, "/api/players/{id}");
    assert_no_birth_data(&by_usab, "/api/players/usab/{usab_id}");

    let (st, by_club) = get_json(&app, "/api/players/club/alex").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(by_club["player_id"], 2);
    assert_eq!(by_club["player_url"], "/players/club/alex");

    let (st, by_intl) = get_json(&app, "/api/players/intl/can/sam-rivera").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(by_intl["player_id"], 3);
    assert_eq!(by_intl["player_url"], "/players/intl/can/sam-rivera");
    assert_no_birth_data(&by_club, "/api/players/club/{club_key}");
    assert_no_birth_data(&by_intl, "/api/players/intl/{country}/{slug}");

    // 5. /api/players/search
    let (st, search) = get_json(
        &app,
        "/api/players/search?q=jordan&set=club&discipline=singles",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(search.as_array().unwrap().len(), 1);
    assert_no_birth_data(&search, "/api/players/search");

    // 6. POST /api/predict (1v1 and 2v2)
    let pred_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/predict")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "set": "club",
                        "discipline": "doubles",
                        "team_a": [1, 2],
                        "team_b": [3, 4]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pred_resp.status(), StatusCode::OK);
    let bytes = to_bytes(pred_resp.into_body(), 1024 * 1024).await.unwrap();
    let pred: Value = serde_json::from_slice(&bytes).unwrap();
    let p_a = pred["team_a_win_prob"].as_f64().unwrap();
    let p_b = pred["team_b_win_prob"].as_f64().unwrap();
    assert!((p_a + p_b - 1.0).abs() < 1e-9);
    assert!(pred["draw_quality"].as_f64().unwrap() > 0.0);
    assert!(pred["team_a_players"][0].get("age_group").is_some());
    assert_no_birth_data(&pred, "/api/predict");

    // Calibrated expected_score payload (both 15-pt and 21-pt)
    assert_eq!(pred["expected_score"]["has_provisional_player"], true);
    for (fmt_key, target_pts) in [("pt15", 15u64), ("pt21", 21u64)] {
        let proj = &pred["expected_score"][fmt_key];
        assert_eq!(proj["target_points"].as_u64().unwrap(), target_pts);
        let a20 = proj["set_probs"]["a_2_0"].as_f64().unwrap();
        let a21 = proj["set_probs"]["a_2_1"].as_f64().unwrap();
        let b21 = proj["set_probs"]["b_2_1"].as_f64().unwrap();
        let b20 = proj["set_probs"]["b_2_0"].as_f64().unwrap();
        assert!((a20 + a21 - p_a).abs() < 1e-9);
        assert!((b21 + b20 - p_b).abs() < 1e-9);
        let p25 = proj["loser_pts_p25"].as_f64().unwrap();
        let exp = proj["expected_loser_pts"].as_f64().unwrap();
        let p75 = proj["loser_pts_p75"].as_f64().unwrap();
        let l_max = (target_pts - 2) as f64;
        assert!(p25 >= 0.0 && p25 <= exp && exp <= p75 && p75 <= l_max);
        assert!(proj["sample_size"].as_u64().unwrap() > 1000);
    }
}

#[tokio::test]
async fn history_order_matches_replay_round_order_even_when_later_round_has_lower_match_id() {
    let cfg = OpenSkillConfig::default();
    let players = vec![
        Player {
            player_id: 1,
            usab_id: Some("100".into()),
            club_player_key: None,
            international_key: None,
            name: "Player One".into(),
            gender: Some("F".into()),
            clubs: vec![],
            states: vec![],
            est_birth_year: Some(2016),
            country: Some("USA".into()),
            is_international: false,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        },
        Player {
            player_id: 2,
            usab_id: Some("200".into()),
            club_player_key: None,
            international_key: None,
            name: "Player Two".into(),
            gender: Some("F".into()),
            clubs: vec![],
            states: vec![],
            est_birth_year: Some(2016),
            country: Some("USA".into()),
            is_international: false,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        },
    ];

    let d = NaiveDate::from_ymd_opt(2025, 3, 22).unwrap();
    // Consolation round (round_order 150) has LOWER match_id (10) than Main Draw Round of 16 (round_order 50, match_id 20)
    let matches = vec![
        MatchRecord {
            match_id: 10,
            source: MatchSource::Usab,
            match_fingerprint: "cons".into(),
            external_key: None,
            tournament_id: Some(1),
            club_event: None,
            played_date: d,
            discipline: Discipline::Singles,
            category: Some("GS".into()),
            age_group: Some("U11".into()),
            round_name: Some("Consolation round of 16".into()),
            round_order: 150,
            team_a_p1: 1,
            team_a_p2: None,
            team_b_p1: 2,
            team_b_p2: None,
            winner_side: WinnerSide::B,
            raw_score: Some("21-9".into()),
            status: MatchStatus::Completed,
            duration_minutes: None,
            updated_at: Utc::now(),
        },
        MatchRecord {
            match_id: 20,
            source: MatchSource::Usab,
            match_fingerprint: "main".into(),
            external_key: None,
            tournament_id: Some(1),
            club_event: None,
            played_date: d,
            discipline: Discipline::Singles,
            category: Some("GS".into()),
            age_group: Some("U11".into()),
            round_name: Some("Round of 16".into()),
            round_order: 50,
            team_a_p1: 1,
            team_a_p2: None,
            team_b_p1: 2,
            team_b_p2: None,
            winner_side: WinnerSide::B,
            raw_score: Some("21-9, 21-13".into()),
            status: MatchStatus::Completed,
            duration_minutes: None,
            updated_at: Utc::now(),
        },
    ];

    let replay = replay_all(&players, &matches, &[], &cfg);
    let cache = RankingsCache::from_snapshot(
        DatabaseSnapshot {
            players,
            tournaments: vec![],
            matches,
            overrides: vec![],
            ratings: replay.ratings,
            history: replay.history,
            sync_state: SyncState::default(),
        },
        cfg,
    );
    let state = AppState::new(Arc::new(cache), "0.1.0".into(), "test".into());
    let app = build_router(state, Path::new("./nonexistent-dist"));
    let (st, detail) = get_json(&app, "/api/players/1").await;
    assert_eq!(st, StatusCode::OK);

    // Chart history (oldest-first): Round of 16 (match_id 20) MUST come before Consolation (match_id 10)
    let hist = detail["history"]["usab_singles"].as_array().unwrap();
    assert_eq!(hist[0]["match_id"], 20);
    assert_eq!(hist[1]["match_id"], 10);
    assert!(
        hist[0]["ordinal_after"].as_f64().unwrap() > hist[1]["ordinal_after"].as_f64().unwrap()
    );

    // Match history table (newest-first): exact reverse of chart history
    let mlist = detail["matches"].as_array().unwrap();
    assert_eq!(mlist[0]["match_id"], 10);
    assert_eq!(mlist[1]["match_id"], 20);
}

#[tokio::test]
async fn predict_returns_h2h_common_opponents_stakes_and_history() {
    let cfg = OpenSkillConfig::default();
    let mk_player = |id: i64, usab: &str, name: &str| Player {
        player_id: id,
        usab_id: Some(usab.into()),
        club_player_key: None,
        international_key: None,
        name: name.into(),
        gender: Some("F".into()),
        clubs: vec!["Austin Badminton".into()],
        states: vec!["TX".into()],
        est_birth_year: Some(2015),
        country: Some("USA".into()),
        is_international: false,
        is_inactive: false,
        is_alumni: false,
        last_synced_at: None,
    };
    let players = vec![
        mk_player(1, "101", "Alice"),
        mk_player(2, "102", "Bob"),
        mk_player(3, "103", "Charlie"),
    ];
    let mk_match =
        |id: i64, day: u32, a: i64, b: i64, winner: WinnerSide, score: &str| MatchRecord {
            match_id: id,
            source: MatchSource::Usab,
            match_fingerprint: format!("fp-{id}"),
            external_key: None,
            tournament_id: None,
            club_event: Some(format!("Event {id}")),
            played_date: NaiveDate::from_ymd_opt(2026, 3, day).unwrap(),
            discipline: Discipline::Singles,
            category: Some("GS".into()),
            age_group: Some("U13".into()),
            round_name: Some("Quarter final".into()),
            round_order: 60,
            team_a_p1: a,
            team_a_p2: None,
            team_b_p1: b,
            team_b_p2: None,
            winner_side: winner,
            raw_score: Some(score.into()),
            status: MatchStatus::Completed,
            duration_minutes: None,
            updated_at: Utc::now(),
        };
    let matches = vec![
        // Direct H2H: Alice beats Bob
        mk_match(1, 1, 1, 2, WinnerSide::A, "21-15, 21-17"),
        // Common opponent Charlie: Alice beats Charlie, Bob loses to Charlie
        mk_match(2, 2, 1, 3, WinnerSide::A, "21-12, 21-14"),
        mk_match(3, 3, 2, 3, WinnerSide::B, "21-18, 21-16"),
    ];

    let replay = replay_all(&players, &matches, &[], &cfg);
    let cache = RankingsCache::from_snapshot(
        DatabaseSnapshot {
            players,
            tournaments: vec![],
            matches,
            overrides: vec![],
            ratings: replay.ratings,
            history: replay.history,
            sync_state: SyncState::default(),
        },
        cfg,
    );
    let state = AppState::new(Arc::new(cache), "0.1.0".into(), "test".into());
    let app = build_router(state, Path::new("./nonexistent-dist"));

    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/predict")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "set": "usab",
                        "discipline": "singles",
                        "team_a": [1],
                        "team_b": [2]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let pred: Value = serde_json::from_slice(&bytes).unwrap();

    // Direct H2H
    assert_eq!(pred["h2h_exact_a_wins"], 1);
    assert_eq!(pred["h2h_exact_b_wins"], 0);
    assert_eq!(pred["direct_matches"].as_array().unwrap().len(), 1);
    assert_eq!(pred["direct_matches"][0]["winner_team"], "A");

    // Common opponents: Charlie
    let common = pred["common_opponents"].as_array().unwrap();
    assert_eq!(common.len(), 1);
    assert_eq!(common[0]["opponent"]["name"], "Charlie");
    assert_eq!(common[0]["a_matches"].as_array().unwrap().len(), 1);
    assert_eq!(common[0]["a_matches"][0]["won"], true);
    assert_eq!(common[0]["b_matches"].as_array().unwrap().len(), 1);
    assert_eq!(common[0]["b_matches"][0]["won"], false);

    // Rating stakes: dominant win gives strictly more points than close win
    let a_close = pred["rating_stakes"]["team_a"][0]["close_win_delta"]
        .as_f64()
        .unwrap();
    let a_dom = pred["rating_stakes"]["team_a"][0]["dominant_win_delta"]
        .as_f64()
        .unwrap();
    assert!(a_close > 0.0);
    assert!(a_dom > a_close);

    // Dual history series populated
    assert_eq!(pred["team_a_history"].as_array().unwrap().len(), 2);
    assert_eq!(pred["team_b_history"].as_array().unwrap().len(), 2);

    // Singles calibrated expected_score coherence
    let p_a = pred["team_a_win_prob"].as_f64().unwrap();
    let sp15 = &pred["expected_score"]["pt15"]["set_probs"];
    assert!((sp15["a_2_0"].as_f64().unwrap() + sp15["a_2_1"].as_f64().unwrap() - p_a).abs() < 1e-9);
    assert_eq!(pred["expected_score"]["pt15"]["favorite_side"], "A");
}

#[tokio::test]
async fn api_error_responses_and_self_match_cache_dedup() {
    let app = build_router(sample_app_state(), Path::new("./nonexistent-dist"));

    // 1. Unknown /api/* returns JSON 404 (not SPA index.html)
    let (st, err) = get_json(&app, "/api/does-not-exist").await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert!(err["error"].as_str().unwrap().contains("not found"));

    // 2. Invalid query enum returns 400 JSON
    let (st, err) = get_json(&app, "/api/rankings?set=bogus&discipline=singles").await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(err["error"].is_string());

    // 3. Duplicate player in /api/predict returns 400 JSON
    let dup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/predict")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "set": "usab",
                        "discipline": "singles",
                        "team_a": [1],
                        "team_b": [1]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dup_resp.status(), StatusCode::BAD_REQUEST);

    // 4. RankingsCache deduplicates player_matches when a corrupt self-match references the same player twice
    let cfg = OpenSkillConfig::default();
    let players = vec![Player {
        player_id: 1,
        usab_id: Some("999".into()),
        club_player_key: None,
        international_key: None,
        name: "Solo Player".into(),
        gender: Some("F".into()),
        clubs: vec![],
        states: vec![],
        est_birth_year: Some(2015),
        country: Some("USA".into()),
        is_international: false,
        is_inactive: false,
        is_alumni: false,
        last_synced_at: None,
    }];
    let self_match = MatchRecord {
        match_id: 42,
        source: MatchSource::Usab,
        match_fingerprint: "self-fp".into(),
        external_key: None,
        tournament_id: None,
        club_event: Some("Test".into()),
        played_date: NaiveDate::from_ymd_opt(2026, 4, 1).unwrap(),
        discipline: Discipline::Singles,
        category: None,
        age_group: None,
        round_name: None,
        round_order: 0,
        team_a_p1: 1,
        team_a_p2: None,
        team_b_p1: 1,
        team_b_p2: None,
        winner_side: WinnerSide::A,
        raw_score: Some("21-10".into()),
        status: MatchStatus::Completed,
        duration_minutes: None,
        updated_at: Utc::now(),
    };
    let cache = RankingsCache::from_snapshot(
        DatabaseSnapshot {
            players,
            tournaments: vec![],
            matches: vec![self_match],
            overrides: vec![],
            ratings: vec![],
            history: vec![],
            sync_state: SyncState::default(),
        },
        cfg,
    );
    assert_eq!(cache.player_matches.get(&1).unwrap(), &vec![42]);

    // 5. Invalid query param & malformed JSON return structured JSON errors (not text/plain)
    let (st, err) = get_json(&app, "/api/rankings?page=not-a-number").await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(err["error"].is_string());

    let bad_json_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/predict")
                .header("content-type", "application/json")
                .body(Body::from("{bad json"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_json_resp.status(), StatusCode::BAD_REQUEST);
    let bad_bytes = to_bytes(bad_json_resp.into_body(), 1024 * 64)
        .await
        .unwrap();
    let bad_val: Value = serde_json::from_slice(&bad_bytes).unwrap();
    assert!(bad_val["error"].is_string());
}

#[tokio::test]
async fn spa_routes_return_200_with_security_headers_and_missing_assets_return_404() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("index.html"),
        "<!doctype html><html><body>SPA</body></html>",
    )
    .unwrap();
    std::fs::create_dir_all(tmp.path().join("assets")).unwrap();
    std::fs::write(
        tmp.path().join("assets").join("app.js"),
        "console.log('ok');",
    )
    .unwrap();

    let app = build_router(sample_app_state(), tmp.path());

    // 1. Deep-linked SPA routes must return HTTP 200 OK with security headers and no-cache
    for route in ["/", "/predict", "/about", "/players/usab/100001"] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(route).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "route {route} should be 200");
        assert_eq!(resp.headers().get("x-frame-options").unwrap(), "DENY");
        assert_eq!(
            resp.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        assert!(resp.headers().contains_key("content-security-policy"));
        assert!(resp.headers().contains_key("strict-transport-security"));
        assert_eq!(resp.headers().get("cache-control").unwrap(), "no-cache");
    }

    // 2. Valid hashed asset returns 200 OK with immutable cache header + security headers
    let asset_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset_resp.status(), StatusCode::OK);
    assert_eq!(
        asset_resp.headers().get("cache-control").unwrap(),
        "public, max-age=31536000, immutable"
    );
    assert_eq!(
        asset_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );

    // 3. Missing hashed asset returns real HTTP 404 (not index.html)
    let missing_asset = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/does-not-exist.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);

    // 4. /api/health returns Cache-Control: no-store
    let health_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    assert_eq!(
        health_resp.headers().get("cache-control").unwrap(),
        "no-store"
    );
}

#[tokio::test]
async fn cloudflare_web_analytics_injects_beacon_and_updates_csp_only_when_valid_token_set() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("index.html"),
        "<!doctype html><html><head></head><body><div id=\"app\"></div></body></html>",
    )
    .unwrap();
    std::fs::write(tmp.path().join("robots.txt"), "User-agent: *\nAllow: /\n").unwrap();
    std::fs::create_dir_all(tmp.path().join("assets")).unwrap();
    std::fs::write(tmp.path().join("assets").join("app.js"), "console.log(1);").unwrap();

    // 1. Valid token enables beacon on /, /index.html, and deep SPA routes + relaxes CSP only for Cloudflare Insights
    let token = "0123456789abcdef0123456789abcdef";
    let app = build_router_with_analytics(sample_app_state(), tmp.path(), Some(token));

    for route in ["/", "/index.html", "/predict", "/players/usab/100001"] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(route).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "route {route} should be 200");
        assert_eq!(resp.headers().get("cache-control").unwrap(), "no-cache");
        let csp = resp
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("script-src 'self' https://static.cloudflareinsights.com"));
        assert!(csp.contains("connect-src 'self' https://cloudflareinsights.com"));

        let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
        let html = String::from_utf8(body.to_vec()).unwrap();
        let expected_script = format!(
            "src=\"https://static.cloudflareinsights.com/beacon.min.js\" data-cf-beacon='{{\"token\": \"{token}\"}}'"
        );
        assert!(
            html.contains(&expected_script),
            "route {route} missing CF beacon: {html}"
        );
        assert!(
            html.find(&expected_script).unwrap() < html.rfind("</body>").unwrap(),
            "CF beacon must be injected before </body>"
        );
    }

    // Static files (robots.txt) must still serve untouched
    let robots_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/robots.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(robots_resp.status(), StatusCode::OK);
    let robots_body = to_bytes(robots_resp.into_body(), 4096).await.unwrap();
    assert_eq!(
        String::from_utf8(robots_body.to_vec()).unwrap(),
        "User-agent: *\nAllow: /\n"
    );

    // Missing hashed asset still returns 404
    let missing = app
        .oneshot(
            Request::builder()
                .uri("/assets/missing.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    // 2. Malicious / malformed token is rejected: no script injected, strict CSP retained
    let bad_app = build_router_with_analytics(
        sample_app_state(),
        tmp.path(),
        Some("abc\"'><script>alert(1)</script>"),
    );
    let bad_resp = bad_app
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::OK);
    let bad_csp = bad_resp
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(!bad_csp.contains("cloudflareinsights"));
    let bad_body = to_bytes(bad_resp.into_body(), 64 * 1024).await.unwrap();
    let bad_html = String::from_utf8(bad_body.to_vec()).unwrap();
    assert!(!bad_html.contains("cloudflareinsights"));
    assert!(!bad_html.contains("alert(1)"));
}

async fn post_predict(app: &axum::Router, body: Value) -> Value {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/predict")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn clock_at(rfc3339: &str) -> DateClock {
    let date = us_central_date(rfc3339.parse().unwrap());
    Arc::new(move || date)
}

#[tokio::test]
async fn age_groups_roll_at_us_central_midnight_while_as_of_date_stays_at_latest_match() {
    // Player 1 was born in 2016: U11 through 2026, U13 from US Central midnight on Jan 1.
    // Ratings stay at the latest rated USAB match (2026-07-23) on both sides of midnight.
    let date = "2026-07-23";
    for (instant, group) in [
        ("2027-01-01T02:00:00Z", "U11"),
        ("2027-01-01T06:00:00Z", "U13"),
    ] {
        let state = sample_app_state().with_clock(clock_at(instant));
        let app = build_router(state, Path::new("./nonexistent-dist"));

        let (_, meta) = get_json(&app, "/api/meta").await;
        assert_eq!(meta["as_of_date"], date);
        let has_u11 = meta["facets"]["age_groups"]
            .as_array()
            .unwrap()
            .contains(&json!("U11"));
        assert_eq!(has_u11, group == "U11");

        let (_, rankings) = get_json(&app, "/api/rankings?set=usab&q=jordan").await;
        assert_eq!(rankings["as_of_date"], date);
        assert_eq!(rankings["items"][0]["age_group"], group);

        let (_, detail) = get_json(&app, "/api/players/1").await;
        assert_eq!(detail["as_of_date"], date);
        assert_eq!(detail["age_group"], group);

        let pred = post_predict(
            &app,
            json!({"set": "usab", "discipline": "singles", "team_a": [1], "team_b": [3]}),
        )
        .await;
        assert_eq!(pred["as_of_date"], date);
        assert_eq!(pred["team_a_players"][0]["age_group"], group);
    }
}

/// `/api/rankings`, player detail, `/api/predict` and the filter agree on player 1's group.
#[tokio::test]
async fn unproven_u11_players_stay_u11_everywhere_until_they_age_out() {
    // Player 1 is listed as born in 2016. (tournament type, year of a U11 match, group in 2027)
    for (kind, year, group) in [
        ("OLC", 2026, "U11"),
        ("ORC", 2026, "U11"),
        ("ORC", 2025, "U13"), // must have turned 9 in 2025
    ] {
        let mut snap = sample_snapshot();
        let m = snap.matches.iter_mut().find(|m| m.match_id == 1).unwrap();
        m.age_group = Some("U11".into());
        m.played_date = ymd(year, 7, 23);
        snap.tournaments[0].tournament_type = Some(kind.into());
        let cache = Arc::new(RankingsCache::from_snapshot(
            snap,
            OpenSkillConfig::default(),
        ));

        for (today, expected) in [
            (ymd(2026, 12, 31), "U11"),
            (ymd(2027, 1, 1), group),
            (ymd(2028, 1, 1), "U13"),
        ] {
            let state = AppState::new(cache.clone(), "2.0.0".into(), "test".into())
                .with_clock(Arc::new(move || today));
            let app = build_router(state, Path::new("./nonexistent-dist"));
            let case = format!("{kind} {year} on {today}");

            let (_, detail) = get_json(&app, "/api/players/1").await;
            assert_eq!(detail["age_group"], expected, "{case}");
            let uri = format!("/api/rankings?set=usab&age_group={expected}&q=jordan");
            let (_, rankings) = get_json(&app, &uri).await;
            assert_eq!(rankings["items"][0]["age_group"], expected, "{case}");
            let pred = post_predict(
                &app,
                json!({"set": "usab", "discipline": "singles", "team_a": [1], "team_b": [3]}),
            )
            .await;
            assert_eq!(pred["team_a_players"][0]["age_group"], expected, "{case}");
            let (_, meta) = get_json(&app, "/api/meta").await;
            let groups = meta["facets"]["age_groups"].as_array().unwrap();
            assert_eq!(groups.contains(&json!("U11")), expected == "U11", "{case}");
        }
    }
}

/// Players 1 and 4 have nearly equal USAB and club singles ratings. Player 1 leads but last
/// played in January; player 4 played on `usab_latest` (USAB) and `club_latest` (club).
fn inactivity_cache(
    usab_latest: NaiveDate,
    club_latest: NaiveDate,
    today: NaiveDate,
) -> RankingsCache {
    let base = sample_app_state();
    let cache = base.cache.try_read().unwrap().clone();
    let players: Vec<Player> = [1, 4].map(|id| cache.players[&id].clone()).into();
    let cfg = OpenSkillConfig::default();
    let rating = |rating_set, player_id: i64, mu: f64, rank_overall: i32, last| PlayerRating {
        rating_set,
        discipline: Discipline::Singles,
        player_id,
        mu,
        sigma: 5.0,
        ordinal: ordinal(Rating::new(mu, 5.0), &cfg),
        matches_played: 20,
        wins: 15,
        losses: 5,
        last_match_date: Some(last),
        last_delta_ordinal: 4.0,
        is_provisional: false,
        rank_overall,
    };
    let january = ymd(2026, 1, 10);
    RankingsCache::from_snapshot_at(
        DatabaseSnapshot {
            players,
            tournaments: vec![],
            matches: vec![],
            overrides: vec![],
            ratings: vec![
                rating(RatingSet::Usab, 1, 30.0, 1, january),
                rating(RatingSet::Usab, 4, 29.5, 2, usab_latest),
                rating(RatingSet::Club, 1, 30.0, 1, january),
                rating(RatingSet::Club, 4, 29.5, 2, club_latest),
            ],
            history: vec![],
            sync_state: SyncState::default(),
        },
        cfg,
        today,
    )
}

fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[tokio::test]
async fn live_ratings_agree_across_endpoints_and_use_each_sets_latest_match() {
    // USAB play stopped 10 days after player 1's last match; club play went on until June.
    let (usab, club) = (ymd(2026, 1, 20), ymd(2026, 6, 20));
    let state = AppState::new(
        Arc::new(inactivity_cache(usab, club, ymd(2027, 1, 1))),
        "2.0.0".into(),
        "test".into(),
    );
    let app = build_router(state, Path::new("./nonexistent-dist"));

    let (_, meta) = get_json(&app, "/api/meta").await;
    assert_eq!(meta["as_of_date"], usab.to_string());
    assert_eq!(meta["club_as_of_date"], club.to_string());

    // (set, its as-of date, expected rank of player 1, whether player 1 has drifted)
    for (set, as_of, rank, drifted) in [("usab", usab, 1, false), ("club", club, 2, true)] {
        let uri = format!("/api/rankings?set={set}&discipline=singles");
        let (_, rankings) = get_json(&app, &uri).await;
        assert_eq!(rankings["as_of_date"], as_of.to_string());
        let row = &rankings["items"][rank as usize - 1];
        assert_eq!(row["player_id"], 1);
        assert_eq!(row["rank_overall"], rank);
        assert_eq!(row["mu"], 30.0);
        assert_eq!(row["ordinal"].as_f64().unwrap() < 1799.0, drifted);
        assert_eq!(row["sigma"].as_f64().unwrap() > 5.0, drifted);

        let (_, detail) = get_json(&app, "/api/players/1").await;
        assert_eq!(detail["as_of_date"], usab.to_string());
        assert_eq!(detail["club_as_of_date"], club.to_string());
        let card = &detail["ratings"][format!("{set}_singles")];
        let uri = format!("/api/players/search?q=jordan&set={set}&discipline=singles");
        let (_, search) = get_json(&app, &uri).await;
        let pred = post_predict(
            &app,
            json!({"set": set, "discipline": "singles", "team_a": [1], "team_b": [4]}),
        )
        .await;
        assert_eq!(pred["as_of_date"], as_of.to_string());
        let predicted = &pred["team_a_players"][0];
        for other in [card, &search[0], predicted] {
            assert_eq!(other["ordinal"], row["ordinal"]);
            assert_eq!(other["sigma"], row["sigma"]);
            assert_eq!(other["mu"], row["mu"]);
        }
        assert_eq!(card["rank_overall"], rank);
        assert_eq!(predicted["rank_overall"], rank);

        // Simulated stakes start from the live rating, so a win never costs points.
        let stakes = &pred["rating_stakes"]["team_a"][0];
        assert!(stakes["close_win_delta"].as_f64().unwrap() > 0.0);
    }
}

#[test]
fn ratings_do_not_drift_while_no_matches_are_played() {
    let latest = ymd(2026, 6, 20);
    let now = inactivity_cache(latest, latest, latest);
    let later = inactivity_cache(latest, latest, ymd(2028, 6, 20));
    assert_eq!(later.as_of_date(RatingSet::Usab), latest);
    for (key, r) in &now.player_ratings {
        let after = &later.player_ratings[key];
        assert_eq!(r.sigma.to_bits(), after.sigma.to_bits());
        assert_eq!(r.ordinal.to_bits(), after.ordinal.to_bits());
        assert_eq!(r.rank_overall, after.rank_overall);
    }
}

#[test]
fn as_of_date_is_capped_at_today_and_falls_back_to_today_without_ratings() {
    let today = ymd(2026, 3, 1);
    let future = inactivity_cache(ymd(2026, 12, 1), ymd(2026, 2, 1), today);
    assert_eq!(future.as_of_date(RatingSet::Usab), today);
    assert_eq!(future.as_of_date(RatingSet::Club), ymd(2026, 2, 1));

    let empty = RankingsCache::from_snapshot_at(
        DatabaseSnapshot {
            players: vec![],
            tournaments: vec![],
            matches: vec![],
            overrides: vec![],
            ratings: vec![],
            history: vec![],
            sync_state: SyncState::default(),
        },
        OpenSkillConfig::default(),
        today,
    );
    assert_eq!(empty.as_of_date(RatingSet::Usab), today);
    assert_eq!(empty.as_of_date(RatingSet::Club), today);
}

async fn get_from(app: &axum::Router, uri: &str, forwarded_for: &str) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(uri)
                .header("x-forwarded-for", forwarded_for)
                .header("origin", "https://example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn api_rate_limit_is_per_visitor_and_spares_health_checks() {
    let app = build_router_with_options(
        sample_app_state(),
        Path::new("./nonexistent-dist"),
        None,
        Some(RateLimitConfig {
            per_second: 0.001,
            burst: 3.0,
        }),
    );

    // The visitor is the proxy-appended (rightmost) address, so a forged left entry doesn't help.
    for i in 0..3 {
        let forged = format!("10.9.9.{i}, 203.0.113.5");
        let resp = get_from(&app, "/api/meta", &forged).await;
        assert_eq!(resp.status(), StatusCode::OK, "request {i}");
    }
    let resp = get_from(&app, "/api/rankings", "10.9.9.9, 203.0.113.5").await;
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(resp.headers().contains_key("retry-after"));
    assert!(resp.headers().contains_key("access-control-allow-origin"));
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("Too many requests")
    );

    // Health checks are never limited, and other visitors are unaffected.
    let resp = get_from(&app, "/api/health", "203.0.113.5").await;
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = get_from(&app, "/api/meta", "198.51.100.20").await;
    assert_eq!(resp.status(), StatusCode::OK);

    // IPv6 visitors are counted per /64, so rotating the interface bits doesn't help.
    for i in 1..=3 {
        let resp = get_from(&app, "/api/meta", &format!("2001:db8:5:6::{i}")).await;
        assert_eq!(resp.status(), StatusCode::OK, "ipv6 request {i}");
    }
    let resp = get_from(&app, "/api/meta", "2001:db8:5:6:abcd::9").await;
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    let resp = get_from(&app, "/api/meta", "2001:db8:5:7::1").await;
    assert_eq!(resp.status(), StatusCode::OK);
}
