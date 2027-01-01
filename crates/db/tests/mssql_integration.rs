use chrono::NaiveDate;
use db::{
    DbConfig, DbConn, UpsertMatchInput, UpsertUsabPlayerInput, load_all_matches, load_all_players,
    load_audit_log_count, load_snapshot, nullify_match, replace_overrides,
    replace_ratings_and_history, run_migrations, upsert_club_player, upsert_international_player,
    upsert_match, upsert_tournament, upsert_usab_player,
};
use domain::{
    ClubPlayerCsvRow, Discipline, MatchOverrideCsvRow, MatchSource, MatchStatus, OpenSkillConfig,
    OverrideAction, Tournament, WinnerSide, compute_match_fingerprint,
};
use ratings::replay_all;
use std::time::Duration;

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
    cfg.database = "badminton_openskill_test".to_string();
    cfg.wake_retry_budget = Duration::from_secs(20);
    Some(cfg)
}

async fn reset_test_db(cfg: &DbConfig) {
    let master = cfg.with_database("master");
    let mut conn = DbConn::connect(&master).await.expect("connect master");
    let sql = "IF DB_ID(N'badminton_openskill_test') IS NOT NULL BEGIN \
               ALTER DATABASE [badminton_openskill_test] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; \
               DROP DATABASE [badminton_openskill_test]; \
               END;";
    conn.exec(sql, vec![]).await.expect("drop test db");
}

#[tokio::test]
async fn mssql_end_to_end_migrations_dedup_merge_and_hydration() {
    let Some(cfg) = test_db_config() else {
        eprintln!(
            "Skipping MSSQL integration test (MSSQL_TEST_CONNECTION_STRING / MSSQL_CONNECTION_STRING not set)"
        );
        return;
    };

    reset_test_db(&cfg).await;

    // 1. Apply migrations cleanly and verify idempotency on re-run
    let first = run_migrations(&cfg).await.expect("first migration");
    assert_eq!(first, 2);
    let second = run_migrations(&cfg)
        .await
        .expect("second migration idempotent");
    assert_eq!(second, 0);

    let mut conn = DbConn::connect(&cfg).await.expect("connect test db");

    // 2. Upsert USAB, international, and club players
    let usab_p1 = upsert_usab_player(
        &mut conn,
        &UpsertUsabPlayerInput {
            usab_id: "100001".into(),
            name: "Jordan Lee".into(),
            gender: Some("M".into()),
            clubs: vec!["Northside".into()],
            states: vec!["GA".into()],
            est_birth_year: Some(2016),
            is_inactive: false,
            is_alumni: false,
        },
    )
    .await
    .unwrap();

    let intl_p = upsert_international_player(&mut conn, "Sam Rivera [5/8]", "CAN", Some("M"))
        .await
        .unwrap();

    // Club-only player initially without USAB ID
    let club_p_before_merge = upsert_club_player(
        &mut conn,
        &ClubPlayerCsvRow {
            club_player_key: "jordan_club".into(),
            name: "Jordan Lee".into(),
            gender: Some("M".into()),
            club: Some("Metro Badminton".into()),
            state: Some("GA".into()),
            est_birth_year: Some(2016),
            usab_id: None,
        },
    )
    .await
    .unwrap();
    assert_ne!(club_p_before_merge, usab_p1);

    let club_p2 = upsert_club_player(
        &mut conn,
        &ClubPlayerCsvRow {
            club_player_key: "alex_chen".into(),
            name: "Alex Chen".into(),
            gender: Some("M".into()),
            club: Some("Metro".into()),
            state: Some("TX".into()),
            est_birth_year: Some(1994),
            usab_id: None,
        },
    )
    .await
    .unwrap();

    // 3. Upsert tournament & matches (testing canonical dedup + score change audit log)
    let date = NaiveDate::from_ymd_opt(2026, 7, 23).unwrap();
    upsert_tournament(
        &mut conn,
        &Tournament {
            tournament_id: 26028,
            source: MatchSource::Usab,
            name: "2026 Pan Am Junior".into(),
            tournament_type: Some("PANAM".into()),
            start_date: Some(date),
            end_date: Some(date),
            region: None,
            city: Some("Joao Pessoa".into()),
            state: Some("Brazil".into()),
            wl_checksum_sha256: Some("abc123".into()),
            last_synced_at: None,
        },
    )
    .await
    .unwrap();

    let fp_usab = compute_match_fingerprint(
        Some(26028),
        "BS",
        "U13",
        "Round of 16",
        &["usab:100001".into()],
        &["intl:CAN:sam rivera".into()],
        date,
    );

    let (m1_id, changed1) = upsert_match(
        &mut conn,
        &UpsertMatchInput {
            source: MatchSource::Usab,
            match_fingerprint: fp_usab.clone(),
            external_key: None,
            tournament_id: Some(26028),
            club_event: None,
            played_date: date,
            discipline: Discipline::Singles,
            category: Some("BS".into()),
            age_group: Some("U13".into()),
            round_name: Some("Round of 16".into()),
            round_order: 50,
            team_a_p1: usab_p1,
            team_a_p2: None,
            team_b_p1: intl_p,
            team_b_p2: None,
            winner_side: WinnerSide::A,
            raw_score: Some("21-10, 21-17".into()),
            status: MatchStatus::Completed,
            duration_minutes: Some(23),
        },
    )
    .await
    .unwrap();
    assert!(changed1);

    // Re-upserting identical match must deduplicate with changed=false
    let (m1_dup_id, changed_dup) = upsert_match(
        &mut conn,
        &UpsertMatchInput {
            source: MatchSource::Usab,
            match_fingerprint: fp_usab.clone(),
            external_key: None,
            tournament_id: Some(26028),
            club_event: None,
            played_date: date,
            discipline: Discipline::Singles,
            category: Some("BS".into()),
            age_group: Some("U13".into()),
            round_name: Some("Round of 16".into()),
            round_order: 50,
            team_a_p1: usab_p1,
            team_a_p2: None,
            team_b_p1: intl_p,
            team_b_p2: None,
            winner_side: WinnerSide::A,
            raw_score: Some("21-10, 21-17".into()),
            status: MatchStatus::Completed,
            duration_minutes: Some(23),
        },
    )
    .await
    .unwrap();
    assert_eq!(m1_id, m1_dup_id);
    assert!(!changed_dup);

    // Score correction updates row and records audit log
    let (_, changed_edit) = upsert_match(
        &mut conn,
        &UpsertMatchInput {
            source: MatchSource::Usab,
            match_fingerprint: fp_usab.clone(),
            external_key: None,
            tournament_id: Some(26028),
            club_event: None,
            played_date: date,
            discipline: Discipline::Singles,
            category: Some("BS".into()),
            age_group: Some("U13".into()),
            round_name: Some("Round of 16".into()),
            round_order: 50,
            team_a_p1: usab_p1,
            team_a_p2: None,
            team_b_p1: intl_p,
            team_b_p2: None,
            winner_side: WinnerSide::A,
            raw_score: Some("21-10, 21-16".into()),
            status: MatchStatus::Completed,
            duration_minutes: Some(23),
        },
    )
    .await
    .unwrap();
    assert!(changed_edit);
    assert_eq!(load_audit_log_count(&mut conn).await.unwrap(), 1);

    // Insert a club match referencing club_p_before_merge
    let (m2_id, _) = upsert_match(
        &mut conn,
        &UpsertMatchInput {
            source: MatchSource::Club,
            match_fingerprint: domain::compute_club_match_fingerprint("club_m1"),
            external_key: Some("club_m1".into()),
            tournament_id: None,
            club_event: Some("Friday Ladder".into()),
            played_date: NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
            discipline: Discipline::Singles,
            category: None,
            age_group: None,
            round_name: None,
            round_order: 0,
            team_a_p1: club_p_before_merge,
            team_a_p2: None,
            team_b_p1: club_p2,
            team_b_p2: None,
            winner_side: WinnerSide::A,
            raw_score: Some("21-15, 21-18".into()),
            status: MatchStatus::Completed,
            duration_minutes: None,
        },
    )
    .await
    .unwrap();

    // 4. Now link jordan_club -> usab_id 100001 -> must MERGE into usab_p1 and re-point m2_id!
    let merged_pid = upsert_club_player(
        &mut conn,
        &ClubPlayerCsvRow {
            club_player_key: "jordan_club".into(),
            name: "Jordan Lee".into(),
            gender: Some("M".into()),
            club: Some("Metro Badminton".into()),
            state: Some("GA".into()),
            est_birth_year: Some(2016),
            usab_id: Some("100001".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(merged_pid, usab_p1);

    let all_players = load_all_players(&mut conn).await.unwrap();
    assert_eq!(all_players.len(), 3); // usab_p1 (merged), intl_p, club_p2
    let all_matches = load_all_matches(&mut conn).await.unwrap();
    let club_m = all_matches.iter().find(|m| m.match_id == m2_id).unwrap();
    assert_eq!(club_m.team_a_p1, usab_p1);

    // 5. Override & nullification + full replay + snapshot persistence & hydration
    replace_overrides(
        &mut conn,
        &[MatchOverrideCsvRow {
            target_source: MatchSource::Club,
            target_key: "club_m1".into(),
            action: OverrideAction::OverrideScore,
            new_winner: Some(WinnerSide::A),
            new_scores: Some("21-12, 21-14".into()),
            reason: Some("Score fix".into()),
        }],
    )
    .await
    .unwrap();

    let snap_pre = load_snapshot(&mut conn).await.unwrap();
    let replay = replay_all(
        &snap_pre.players,
        &snap_pre.matches,
        &snap_pre.overrides,
        &OpenSkillConfig::default(),
    );
    replace_ratings_and_history(&mut conn, &replay.ratings, &replay.history)
        .await
        .unwrap();

    let snap_post = load_snapshot(&mut conn).await.unwrap();
    assert_eq!(snap_post.players.len(), 3);
    assert_eq!(snap_post.matches.len(), 2);
    assert_eq!(snap_post.overrides.len(), 1);
    assert!(!snap_post.ratings.is_empty());
    assert!(!snap_post.history.is_empty());

    // Nullify match 1 and confirm soft-delete + audit log increment
    nullify_match(&mut conn, m1_id, "removed upstream")
        .await
        .unwrap();
    assert_eq!(load_audit_log_count(&mut conn).await.unwrap(), 2);
    let m_after = load_all_matches(&mut conn).await.unwrap();
    assert_eq!(
        m_after.iter().find(|m| m.match_id == m1_id).unwrap().status,
        MatchStatus::Nullified
    );
}
