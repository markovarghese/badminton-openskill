use crate::client::{
    DbConn, col_bool, col_date, col_f64, col_i32, col_i64, col_opt_date, col_opt_datetime,
    col_opt_i32, col_opt_i64, col_opt_str, col_str, p_bool, p_i32, p_i64, p_opt_i32, p_opt_i64,
    p_opt_str, p_str, sql_nvarchar_literal,
};
use anyhow::{Context, Result, anyhow};
use chrono::NaiveDate;
use domain::{
    ClubPlayerCsvRow, Discipline, MatchOverride, MatchOverrideCsvRow, MatchRecord, MatchSource,
    MatchStatus, OverrideAction, Player, PlayerRating, RatingHistoryPoint, RatingSet, SyncState,
    Tournament, WinnerSide,
};
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::str::FromStr;

#[derive(Debug, Clone)]
pub struct UpsertUsabPlayerInput {
    pub usab_id: String,
    pub name: String,
    pub gender: Option<String>,
    pub clubs: Vec<String>,
    pub states: Vec<String>,
    pub est_birth_year: Option<i32>,
    pub is_inactive: bool,
    pub is_alumni: bool,
}

#[derive(Debug, Clone)]
pub struct UpsertMatchInput {
    pub source: MatchSource,
    pub match_fingerprint: String,
    pub external_key: Option<String>,
    pub tournament_id: Option<i64>,
    pub club_event: Option<String>,
    pub played_date: NaiveDate,
    pub discipline: Discipline,
    pub category: Option<String>,
    pub age_group: Option<String>,
    pub round_name: Option<String>,
    pub round_order: i32,
    pub team_a_p1: i64,
    pub team_a_p2: Option<i64>,
    pub team_b_p1: i64,
    pub team_b_p2: Option<i64>,
    pub winner_side: WinnerSide,
    pub raw_score: Option<String>,
    pub status: MatchStatus,
    pub duration_minutes: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct DatabaseSnapshot {
    pub players: Vec<Player>,
    pub tournaments: Vec<Tournament>,
    pub matches: Vec<MatchRecord>,
    pub overrides: Vec<MatchOverride>,
    pub ratings: Vec<PlayerRating>,
    pub history: Vec<RatingHistoryPoint>,
    pub sync_state: SyncState,
}

pub async fn load_all_players(conn: &mut DbConn) -> Result<Vec<Player>> {
    conn.query_map(
        "SELECT player_id, usab_id, club_player_key, international_key, name, gender, \
         clubs_json, states_json, est_birth_year, country, is_international, is_inactive, \
         is_alumni, CONVERT(NVARCHAR(32), last_synced_at, 126) \
         FROM dbo.players ORDER BY player_id ASC;",
        vec![],
        |r| {
            let clubs_json = col_str(r, 6)?;
            let states_json = col_str(r, 7)?;
            Ok(Player {
                player_id: col_i64(r, 0)?,
                usab_id: col_opt_str(r, 1)?,
                club_player_key: col_opt_str(r, 2)?,
                international_key: col_opt_str(r, 3)?,
                name: col_str(r, 4)?,
                gender: col_opt_str(r, 5)?,
                clubs: serde_json::from_str(&clubs_json).unwrap_or_default(),
                states: serde_json::from_str(&states_json).unwrap_or_default(),
                est_birth_year: col_opt_i32(r, 8)?,
                country: col_opt_str(r, 9)?,
                is_international: col_bool(r, 10)?,
                is_inactive: col_bool(r, 11)?,
                is_alumni: col_bool(r, 12)?,
                last_synced_at: col_opt_datetime(r, 13)?,
            })
        },
    )
    .await
}

pub async fn upsert_usab_player(conn: &mut DbConn, input: &UpsertUsabPlayerInput) -> Result<i64> {
    let clubs_json = serde_json::to_string(&input.clubs)?;
    let states_json = serde_json::to_string(&input.states)?;

    let existing = conn
        .query(
            "SELECT player_id, clubs_json, states_json FROM dbo.players WHERE usab_id = @usab_id;",
            vec![p_str("@usab_id", &input.usab_id)],
        )
        .await?;

    if let Some(row) = existing.first() {
        let player_id = col_i64(row, 0)?;
        let old_clubs: Vec<String> = serde_json::from_str(&col_str(row, 1)?).unwrap_or_default();
        let old_states: Vec<String> = serde_json::from_str(&col_str(row, 2)?).unwrap_or_default();
        let merged_clubs = merge_string_lists(&old_clubs, &input.clubs);
        let merged_states = merge_string_lists(&old_states, &input.states);

        conn.exec(
            "UPDATE dbo.players SET \
             name = @name, \
             gender = COALESCE(@gender, gender), \
             clubs_json = @clubs_json, \
             states_json = @states_json, \
             est_birth_year = COALESCE(@est_birth_year, est_birth_year), \
             country = COALESCE(country, N'USA'), \
             is_inactive = @is_inactive, \
             is_alumni = @is_alumni, \
             last_synced_at = SYSUTCDATETIME() \
             WHERE player_id = @player_id;",
            vec![
                p_str("@name", &input.name),
                p_opt_str("@gender", input.gender.as_deref()),
                p_str("@clubs_json", serde_json::to_string(&merged_clubs)?),
                p_str("@states_json", serde_json::to_string(&merged_states)?),
                p_opt_i32("@est_birth_year", input.est_birth_year),
                p_bool("@is_inactive", input.is_inactive),
                p_bool("@is_alumni", input.is_alumni),
                p_i64("@player_id", player_id),
            ],
        )
        .await?;
        Ok(player_id)
    } else {
        let rows = conn
            .query(
                "INSERT INTO dbo.players \
                 (usab_id, name, gender, clubs_json, states_json, est_birth_year, country, \
                  is_international, is_inactive, is_alumni, last_synced_at) \
                 OUTPUT INSERTED.player_id \
                 VALUES (@usab_id, @name, @gender, @clubs_json, @states_json, @est_birth_year, \
                         N'USA', 0, @is_inactive, @is_alumni, SYSUTCDATETIME());",
                vec![
                    p_str("@usab_id", &input.usab_id),
                    p_str("@name", &input.name),
                    p_opt_str("@gender", input.gender.as_deref()),
                    p_str("@clubs_json", clubs_json),
                    p_str("@states_json", states_json),
                    p_opt_i32("@est_birth_year", input.est_birth_year),
                    p_bool("@is_inactive", input.is_inactive),
                    p_bool("@is_alumni", input.is_alumni),
                ],
            )
            .await?;
        col_i64(&rows[0], 0)
    }
}

/// Ensure a stub USAB player exists when referenced by an opponent/partner ID or club CSV
/// before their full profile has been synced.
pub async fn ensure_usab_player_stub(
    conn: &mut DbConn,
    usab_id: &str,
    fallback_name: &str,
) -> Result<i64> {
    let existing = conn
        .query(
            "SELECT player_id FROM dbo.players WHERE usab_id = @usab_id;",
            vec![p_str("@usab_id", usab_id)],
        )
        .await?;
    if let Some(row) = existing.first() {
        return col_i64(row, 0);
    }

    let clean_name = if fallback_name.trim().is_empty() {
        format!("USAB #{usab_id}")
    } else {
        domain::strip_seeding_suffix(fallback_name)
    };

    let rows = conn
        .query(
            "INSERT INTO dbo.players (usab_id, name, country, is_international) \
             OUTPUT INSERTED.player_id \
             VALUES (@usab_id, @name, N'USA', 0);",
            vec![p_str("@usab_id", usab_id), p_str("@name", clean_name)],
        )
        .await?;
    col_i64(&rows[0], 0)
}

/// Ensure a non-USAB international opponent (e.g. PanAm) exists, keyed deterministically by
/// `(normalized_name, country)`. Gender is set separately by [`refresh_international_genders`].
pub async fn ensure_international_player(
    conn: &mut DbConn,
    raw_name: &str,
    country: &str,
) -> Result<i64> {
    let clean_name = domain::strip_seeding_suffix(raw_name);
    let iso_country = country.trim().to_ascii_uppercase();
    let intl_key = domain::make_international_key(&clean_name, &iso_country);

    let existing = conn
        .query(
            "SELECT player_id FROM dbo.players WHERE international_key = @intl_key;",
            vec![p_str("@intl_key", &intl_key)],
        )
        .await?;
    if let Some(row) = existing.first() {
        return col_i64(row, 0);
    }

    let rows = conn
        .query(
            "INSERT INTO dbo.players \
             (international_key, name, country, is_international) \
             OUTPUT INSERTED.player_id \
             VALUES (@intl_key, @name, @country, 1);",
            vec![
                p_str("@intl_key", intl_key),
                p_str("@name", clean_name),
                p_str("@country", iso_country),
            ],
        )
        .await?;
    col_i64(&rows[0], 0)
}

/// Set every international player's gender from the events of all their stored matches, and
/// return how many players changed.
///
/// `16feathers.org` has no profile (so no gender) for these players, but boys'/men's and
/// girls'/women's events imply one. Counting stored matches, rather than using the first event
/// seen during a sync, gives the same answer in any load order. Most matches wins; a tie, or only
/// mixed doubles, leaves the gender blank. Nullified matches don't count.
pub async fn refresh_international_genders(conn: &mut DbConn) -> Result<usize> {
    let changed = conn
        .query(
            "UPDATE p SET gender = d.gender \
             OUTPUT INSERTED.player_id \
             FROM dbo.players p \
             LEFT JOIN ( \
                 SELECT s.player_id, \
                        SUM(CASE WHEN m.category IN (N'BS', N'BD', N'MS', N'MD') THEN 1 ELSE 0 END) AS male, \
                        SUM(CASE WHEN m.category IN (N'GS', N'GD', N'WS', N'WD') THEN 1 ELSE 0 END) AS female \
                 FROM dbo.matches m \
                 CROSS APPLY (VALUES (m.team_a_p1), (m.team_a_p2), (m.team_b_p1), (m.team_b_p2)) s (player_id) \
                 WHERE m.source = N'usab' AND m.status <> N'nullified' \
                 GROUP BY s.player_id \
             ) v ON v.player_id = p.player_id \
             CROSS APPLY (VALUES ( \
                 CASE WHEN v.male > v.female THEN N'M' WHEN v.female > v.male THEN N'F' END \
             )) d (gender) \
             WHERE p.is_international = 1 AND ISNULL(p.gender, N'') <> ISNULL(d.gender, N'');",
            vec![],
        )
        .await?;
    Ok(changed.len())
}

/// Upsert a player from `data/club_players.csv`, automatically linking and merging
/// an existing club-only record into an existing USAB record if `usab_id` is added later.
pub async fn upsert_club_player(conn: &mut DbConn, row: &ClubPlayerCsvRow) -> Result<i64> {
    let by_club = conn
        .query(
            "SELECT player_id, usab_id, clubs_json, states_json \
             FROM dbo.players WHERE club_player_key = @key;",
            vec![p_str("@key", &row.club_player_key)],
        )
        .await?;

    let by_usab = if let Some(ref uid) = row.usab_id {
        conn.query(
            "SELECT player_id, club_player_key, clubs_json, states_json \
             FROM dbo.players WHERE usab_id = @usab_id;",
            vec![p_str("@usab_id", uid)],
        )
        .await?
    } else {
        Vec::new()
    };

    let club_list: Vec<String> = row.club.iter().cloned().collect();
    let state_list: Vec<String> = row.state.iter().cloned().collect();

    match (by_club.first(), by_usab.first()) {
        // Case 1: Both a club-only player and a USAB player exist as separate rows -> MERGE into USAB row!
        (Some(club_r), Some(usab_r)) => {
            let club_pid = col_i64(club_r, 0)?;
            let club_existing_usab = col_opt_str(club_r, 1)?;
            let usab_pid = col_i64(usab_r, 0)?;
            let usab_existing_club = col_opt_str(usab_r, 1)?;
            if club_pid != usab_pid {
                if let Some(ref prev_uid) = club_existing_usab {
                    return Err(anyhow!(
                        "club_player_key '{}' is already linked to usab_id '{}'; refusing to merge two distinct USAB players into '{:?}'",
                        row.club_player_key,
                        prev_uid,
                        row.usab_id
                    ));
                }
                if let Some(ref prev_ckey) = usab_existing_club
                    && prev_ckey != &row.club_player_key
                {
                    return Err(anyhow!(
                        "usab_id '{:?}' is already linked to club_player_key '{}'; cannot also link '{}'",
                        row.usab_id,
                        prev_ckey,
                        row.club_player_key
                    ));
                }
                let c_clubs: Vec<String> =
                    serde_json::from_str(&col_str(club_r, 2)?).unwrap_or_default();
                let u_clubs: Vec<String> =
                    serde_json::from_str(&col_str(usab_r, 2)?).unwrap_or_default();
                let c_states: Vec<String> =
                    serde_json::from_str(&col_str(club_r, 3)?).unwrap_or_default();
                let u_states: Vec<String> =
                    serde_json::from_str(&col_str(usab_r, 3)?).unwrap_or_default();

                let merged_clubs =
                    merge_string_lists(&merge_string_lists(&u_clubs, &c_clubs), &club_list);
                let merged_states =
                    merge_string_lists(&merge_string_lists(&u_states, &c_states), &state_list);

                conn.begin_tx().await?;
                let res: Result<()> = async {
                    // Re-point match FKs from club_pid -> usab_pid
                    for col in ["team_a_p1", "team_a_p2", "team_b_p1", "team_b_p2"] {
                        let sql = format!(
                            "UPDATE dbo.matches SET {col} = @usab_pid WHERE {col} = @club_pid;"
                        );
                        conn.exec(
                            sql,
                            vec![p_i64("@usab_pid", usab_pid), p_i64("@club_pid", club_pid)],
                        )
                        .await?;
                    }
                    // Remove old derived rows & duplicate player row
                    conn.exec(
                        "DELETE FROM dbo.rating_history WHERE player_id = @club_pid; \
                         DELETE FROM dbo.player_ratings WHERE player_id = @club_pid; \
                         DELETE FROM dbo.players WHERE player_id = @club_pid;",
                        vec![p_i64("@club_pid", club_pid)],
                    )
                    .await?;
                    // Attach club_player_key & merged metadata to usab_pid
                    conn.exec(
                        "UPDATE dbo.players SET \
                         club_player_key = @key, \
                         clubs_json = @clubs, \
                         states_json = @states, \
                         gender = COALESCE(gender, @gender), \
                         est_birth_year = COALESCE(est_birth_year, @birth_year) \
                         WHERE player_id = @usab_pid;",
                        vec![
                            p_str("@key", &row.club_player_key),
                            p_str("@clubs", serde_json::to_string(&merged_clubs)?),
                            p_str("@states", serde_json::to_string(&merged_states)?),
                            p_opt_str("@gender", row.gender.as_deref()),
                            p_opt_i32("@birth_year", row.est_birth_year),
                            p_i64("@usab_pid", usab_pid),
                        ],
                    )
                    .await?;
                    Ok(())
                }
                .await;

                match res {
                    Ok(()) => conn.commit_tx().await?,
                    Err(e) => {
                        let _ = conn.rollback_tx().await;
                        return Err(e);
                    }
                }
                return Ok(usab_pid);
            }

            // Already the same unified row: update metadata
            let u_clubs: Vec<String> =
                serde_json::from_str(&col_str(usab_r, 2)?).unwrap_or_default();
            let u_states: Vec<String> =
                serde_json::from_str(&col_str(usab_r, 3)?).unwrap_or_default();
            conn.exec(
                "UPDATE dbo.players SET \
                 clubs_json = @clubs, states_json = @states, \
                 gender = COALESCE(gender, @gender), \
                 est_birth_year = COALESCE(est_birth_year, @birth_year) \
                 WHERE player_id = @pid;",
                vec![
                    p_str(
                        "@clubs",
                        serde_json::to_string(&merge_string_lists(&u_clubs, &club_list))?,
                    ),
                    p_str(
                        "@states",
                        serde_json::to_string(&merge_string_lists(&u_states, &state_list))?,
                    ),
                    p_opt_str("@gender", row.gender.as_deref()),
                    p_opt_i32("@birth_year", row.est_birth_year),
                    p_i64("@pid", usab_pid),
                ],
            )
            .await?;
            Ok(usab_pid)
        }
        // Case 2: USAB row exists, club_player_key not yet attached -> attach club_player_key
        (None, Some(usab_r)) => {
            let usab_pid = col_i64(usab_r, 0)?;
            if let Some(prev_ckey) = col_opt_str(usab_r, 1)?
                && prev_ckey != row.club_player_key
            {
                return Err(anyhow!(
                    "usab_id '{:?}' is already linked to club_player_key '{}'; cannot overwrite with '{}'",
                    row.usab_id,
                    prev_ckey,
                    row.club_player_key
                ));
            }
            let u_clubs: Vec<String> =
                serde_json::from_str(&col_str(usab_r, 2)?).unwrap_or_default();
            let u_states: Vec<String> =
                serde_json::from_str(&col_str(usab_r, 3)?).unwrap_or_default();
            conn.exec(
                "UPDATE dbo.players SET \
                 club_player_key = @key, \
                 clubs_json = @clubs, states_json = @states, \
                 gender = COALESCE(gender, @gender), \
                 est_birth_year = COALESCE(est_birth_year, @birth_year) \
                 WHERE player_id = @pid;",
                vec![
                    p_str("@key", &row.club_player_key),
                    p_str(
                        "@clubs",
                        serde_json::to_string(&merge_string_lists(&u_clubs, &club_list))?,
                    ),
                    p_str(
                        "@states",
                        serde_json::to_string(&merge_string_lists(&u_states, &state_list))?,
                    ),
                    p_opt_str("@gender", row.gender.as_deref()),
                    p_opt_i32("@birth_year", row.est_birth_year),
                    p_i64("@pid", usab_pid),
                ],
            )
            .await?;
            Ok(usab_pid)
        }
        // Case 3: Club row exists, no separate USAB row -> update (and attach usab_id if newly provided)
        (Some(club_r), None) => {
            let club_pid = col_i64(club_r, 0)?;
            let existing_usab_id = col_opt_str(club_r, 1)?;
            if let Some(ref prev_uid) = existing_usab_id
                && row.usab_id.as_deref() != Some(prev_uid.as_str())
            {
                return Err(anyhow!(
                    "club_player_key '{}' is already linked to usab_id '{}'; refusing to reassign or unlink to '{:?}' automatically",
                    row.club_player_key,
                    prev_uid,
                    row.usab_id
                ));
            }
            let c_clubs: Vec<String> =
                serde_json::from_str(&col_str(club_r, 2)?).unwrap_or_default();
            let c_states: Vec<String> =
                serde_json::from_str(&col_str(club_r, 3)?).unwrap_or_default();
            let update_sql = if existing_usab_id.is_some() {
                // Preserve synced USAB player's official name when already linked
                "UPDATE dbo.players SET \
                 gender = COALESCE(gender, @gender), \
                 clubs_json = @clubs, \
                 states_json = @states, \
                 est_birth_year = COALESCE(est_birth_year, @birth_year) \
                 WHERE player_id = @pid;"
            } else {
                "UPDATE dbo.players SET \
                 name = @name, \
                 usab_id = COALESCE(@usab_id, usab_id), \
                 gender = COALESCE(@gender, gender), \
                 clubs_json = @clubs, \
                 states_json = @states, \
                 est_birth_year = COALESCE(@birth_year, est_birth_year) \
                 WHERE player_id = @pid;"
            };
            let params = if existing_usab_id.is_some() {
                vec![
                    p_opt_str("@gender", row.gender.as_deref()),
                    p_str(
                        "@clubs",
                        serde_json::to_string(&merge_string_lists(&c_clubs, &club_list))?,
                    ),
                    p_str(
                        "@states",
                        serde_json::to_string(&merge_string_lists(&c_states, &state_list))?,
                    ),
                    p_opt_i32("@birth_year", row.est_birth_year),
                    p_i64("@pid", club_pid),
                ]
            } else {
                vec![
                    p_str("@name", &row.name),
                    p_opt_str("@usab_id", row.usab_id.as_deref()),
                    p_opt_str("@gender", row.gender.as_deref()),
                    p_str(
                        "@clubs",
                        serde_json::to_string(&merge_string_lists(&c_clubs, &club_list))?,
                    ),
                    p_str(
                        "@states",
                        serde_json::to_string(&merge_string_lists(&c_states, &state_list))?,
                    ),
                    p_opt_i32("@birth_year", row.est_birth_year),
                    p_i64("@pid", club_pid),
                ]
            };
            conn.exec(update_sql, params).await?;
            Ok(club_pid)
        }
        // Case 4: Brand new club player
        (None, None) => {
            let rows = conn
                .query(
                    "INSERT INTO dbo.players \
                     (usab_id, club_player_key, name, gender, clubs_json, states_json, \
                      est_birth_year, country, is_international) \
                     OUTPUT INSERTED.player_id \
                     VALUES (@usab_id, @key, @name, @gender, @clubs, @states, @birth_year, N'USA', 0);",
                    vec![
                        p_opt_str("@usab_id", row.usab_id.as_deref()),
                        p_str("@key", &row.club_player_key),
                        p_str("@name", &row.name),
                        p_opt_str("@gender", row.gender.as_deref()),
                        p_str("@clubs", serde_json::to_string(&club_list)?),
                        p_str("@states", serde_json::to_string(&state_list)?),
                        p_opt_i32("@birth_year", row.est_birth_year),
                    ],
                )
                .await?;
            col_i64(&rows[0], 0)
        }
    }
}

pub async fn load_all_tournaments(conn: &mut DbConn) -> Result<Vec<Tournament>> {
    conn.query_map(
        "SELECT tournament_id, source, name, tournament_type, start_date, end_date, \
         region, city, state, wl_checksum_sha256, CONVERT(NVARCHAR(32), last_synced_at, 126) \
         FROM dbo.tournaments ORDER BY tournament_id ASC;",
        vec![],
        |r| {
            Ok(Tournament {
                tournament_id: col_i64(r, 0)?,
                source: MatchSource::from_str(&col_str(r, 1)?).map_err(|e| anyhow!(e))?,
                name: col_str(r, 2)?,
                tournament_type: col_opt_str(r, 3)?,
                start_date: col_opt_date(r, 4)?,
                end_date: col_opt_date(r, 5)?,
                region: col_opt_str(r, 6)?,
                city: col_opt_str(r, 7)?,
                state: col_opt_str(r, 8)?,
                wl_checksum_sha256: col_opt_str(r, 9)?,
                last_synced_at: col_opt_datetime(r, 10)?,
            })
        },
    )
    .await
}

pub async fn upsert_tournament(conn: &mut DbConn, t: &Tournament) -> Result<()> {
    let start_str = t.start_date.map(|d| d.format("%Y-%m-%d").to_string());
    let end_str = t.end_date.map(|d| d.format("%Y-%m-%d").to_string());

    conn.exec(
        "IF EXISTS (SELECT 1 FROM dbo.tournaments WHERE tournament_id = @tid) \
         UPDATE dbo.tournaments SET \
             source = @source, name = @name, tournament_type = @ttype, \
             start_date = TRY_CAST(@start_date AS DATE), \
             end_date = TRY_CAST(@end_date AS DATE), \
             region = @region, city = @city, state = @state, \
             wl_checksum_sha256 = COALESCE(@checksum, wl_checksum_sha256), \
             last_synced_at = SYSUTCDATETIME() \
         WHERE tournament_id = @tid; \
         ELSE \
         INSERT INTO dbo.tournaments \
             (tournament_id, source, name, tournament_type, start_date, end_date, \
              region, city, state, wl_checksum_sha256, last_synced_at) \
         VALUES (@tid, @source, @name, @ttype, TRY_CAST(@start_date AS DATE), \
                 TRY_CAST(@end_date AS DATE), @region, @city, @state, @checksum, SYSUTCDATETIME());",
        vec![
            p_i64("@tid", t.tournament_id),
            p_str("@source", t.source.as_str()),
            p_str("@name", &t.name),
            p_opt_str("@ttype", t.tournament_type.as_deref()),
            p_opt_str("@start_date", start_str.as_deref()),
            p_opt_str("@end_date", end_str.as_deref()),
            p_opt_str("@region", t.region.as_deref()),
            p_opt_str("@city", t.city.as_deref()),
            p_opt_str("@state", t.state.as_deref()),
            p_opt_str("@checksum", t.wl_checksum_sha256.as_deref()),
        ],
    )
    .await
}

pub async fn load_all_matches(conn: &mut DbConn) -> Result<Vec<MatchRecord>> {
    // Stream directly into `MatchRecord` without SQL `ORDER BY` (both `replay` and `RankingsCache`
    // sort deterministically in Rust, avoiding Azure SQL tempdb sort pressure and raw row buffering).
    conn.query_map(
        "SELECT match_id, source, match_fingerprint, external_key, tournament_id, club_event, \
         played_date, discipline, category, age_group, round_name, round_order, \
         team_a_p1, team_a_p2, team_b_p1, team_b_p2, winner_side, raw_score, status, \
         duration_minutes, CONVERT(NVARCHAR(32), updated_at, 126) \
         FROM dbo.matches;",
        vec![],
        |r| {
            Ok(MatchRecord {
                match_id: col_i64(r, 0)?,
                source: MatchSource::from_str(&col_str(r, 1)?).map_err(|e| anyhow!(e))?,
                match_fingerprint: col_str(r, 2)?,
                external_key: col_opt_str(r, 3)?,
                tournament_id: col_opt_i64(r, 4)?,
                club_event: col_opt_str(r, 5)?,
                played_date: col_date(r, 6)?,
                discipline: Discipline::from_str(&col_str(r, 7)?).map_err(|e| anyhow!(e))?,
                category: col_opt_str(r, 8)?,
                age_group: col_opt_str(r, 9)?,
                round_name: col_opt_str(r, 10)?,
                round_order: col_i32(r, 11)?,
                team_a_p1: col_i64(r, 12)?,
                team_a_p2: col_opt_i64(r, 13)?,
                team_b_p1: col_i64(r, 14)?,
                team_b_p2: col_opt_i64(r, 15)?,
                winner_side: WinnerSide::from_str(&col_str(r, 16)?).map_err(|e| anyhow!(e))?,
                raw_score: col_opt_str(r, 17)?,
                status: MatchStatus::from_str(&col_str(r, 18)?).map_err(|e| anyhow!(e))?,
                duration_minutes: col_opt_i32(r, 19)?,
                updated_at: col_opt_datetime(r, 20)?.unwrap_or_else(chrono::Utc::now),
            })
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct ActiveUsabMatchRef {
    pub match_id: i64,
    pub tournament_id: i64,
    pub match_fingerprint: String,
    pub team_a_p1: i64,
    pub team_a_p2: Option<i64>,
    pub team_b_p1: i64,
    pub team_b_p2: Option<i64>,
}

impl ActiveUsabMatchRef {
    pub fn all_player_ids(&self) -> Vec<i64> {
        let mut ids = vec![self.team_a_p1];
        if let Some(a2) = self.team_a_p2 {
            ids.push(a2);
        }
        ids.push(self.team_b_p1);
        if let Some(b2) = self.team_b_p2 {
            ids.push(b2);
        }
        ids
    }
}

/// Narrow projection of active USAB matches for Step 5 nullification detection (avoids loading
/// full `MatchRecord` rows into RAM during daily sync).
pub async fn load_active_usab_matches_for_nullification(
    conn: &mut DbConn,
) -> Result<Vec<ActiveUsabMatchRef>> {
    conn.query_map(
        "SELECT match_id, tournament_id, match_fingerprint, team_a_p1, team_a_p2, team_b_p1, team_b_p2 \
         FROM dbo.matches \
         WHERE source = N'usab' AND status <> N'nullified' AND tournament_id IS NOT NULL;",
        vec![],
        |r| {
            Ok(ActiveUsabMatchRef {
                match_id: col_i64(r, 0)?,
                tournament_id: col_i64(r, 1)?,
                match_fingerprint: col_str(r, 2)?,
                team_a_p1: col_i64(r, 3)?,
                team_a_p2: col_opt_i64(r, 4)?,
                team_b_p1: col_i64(r, 5)?,
                team_b_p2: col_opt_i64(r, 6)?,
            })
        },
    )
    .await
}

/// The `(tournament_id, name, country)` of every international player with a known country in an
/// active USAB match.
pub async fn load_tournament_international_countries(
    conn: &mut DbConn,
) -> Result<Vec<(i64, String, String)>> {
    conn.query_map(
        "SELECT DISTINCT m.tournament_id, p.name, p.country \
         FROM dbo.matches m \
         CROSS APPLY (VALUES (m.team_a_p1), (m.team_a_p2), (m.team_b_p1), (m.team_b_p2)) s (player_id) \
         JOIN dbo.players p ON p.player_id = s.player_id \
         WHERE m.source = N'usab' AND m.status <> N'nullified' AND m.tournament_id IS NOT NULL \
           AND p.is_international = 1 AND p.country <> N'INTL' \
         ORDER BY m.tournament_id, p.name, p.country;",
        vec![],
        |r| Ok((col_i64(r, 0)?, col_str(r, 1)?, col_str(r, 2)?)),
    )
    .await
}

/// A USAB match and an active one that look like the same match: same tournament, event, round,
/// date, score and player names, but not the same player records.
#[derive(Debug, Clone)]
pub struct SameMatchPair {
    pub match_id: i64,
    pub match_fingerprint: String,
    pub is_nullified: bool,
    /// Players in this match but not in the other one.
    pub own_players: Vec<i64>,
    pub other_fingerprint: String,
    /// Players in the other match but not in this one.
    pub other_players: Vec<i64>,
}

/// Find every [`SameMatchPair`]. Two active matches are returned as two pairs, one each way round.
pub async fn load_same_match_pairs(conn: &mut DbConn) -> Result<Vec<SameMatchPair>> {
    let pairs = conn
        .query_map(
            "WITH named AS ( \
                 SELECT m.match_id, m.match_fingerprint, m.status, m.tournament_id, m.played_date, \
                        ISNULL(m.category, N'') AS category, ISNULL(m.age_group, N'') AS age_group, \
                        ISNULL(m.round_name, N'') AS round_name, ISNULL(m.raw_score, N'') AS score, \
                        m.team_a_p1, m.team_a_p2, m.team_b_p1, m.team_b_p2, m.winner_side, \
                        CASE WHEN a2.name < a1.name THEN CONCAT(a2.name, N'|', a1.name) \
                             ELSE CONCAT(a1.name, N'|', a2.name) END AS team_a, \
                        CASE WHEN b2.name < b1.name THEN CONCAT(b2.name, N'|', b1.name) \
                             ELSE CONCAT(b1.name, N'|', b2.name) END AS team_b \
                 FROM dbo.matches m \
                 JOIN dbo.players a1 ON a1.player_id = m.team_a_p1 \
                 LEFT JOIN dbo.players a2 ON a2.player_id = m.team_a_p2 \
                 JOIN dbo.players b1 ON b1.player_id = m.team_b_p1 \
                 LEFT JOIN dbo.players b2 ON b2.player_id = m.team_b_p2 \
                 WHERE m.source = N'usab' AND m.tournament_id IS NOT NULL \
             ), sided AS ( \
                 SELECT *, CASE WHEN winner_side = N'A' THEN team_a ELSE team_b END AS winners, \
                           CASE WHEN winner_side = N'A' THEN team_b ELSE team_a END AS losers \
                 FROM named \
             ) \
             SELECT d.match_id, d.match_fingerprint, \
                    CAST(CASE WHEN d.status = N'nullified' THEN 1 ELSE 0 END AS BIT), \
                    d.team_a_p1, d.team_a_p2, d.team_b_p1, d.team_b_p2, \
                    o.match_fingerprint, o.team_a_p1, o.team_a_p2, o.team_b_p1, o.team_b_p2 \
             FROM sided d \
             JOIN sided o ON o.tournament_id = d.tournament_id AND o.played_date = d.played_date \
                 AND o.category = d.category AND o.age_group = d.age_group \
                 AND o.round_name = d.round_name AND o.score = d.score \
                 AND o.winners = d.winners AND o.losers = d.losers \
             WHERE o.match_id <> d.match_id AND o.status <> N'nullified' \
             ORDER BY d.match_id, o.match_id;",
            vec![],
            |r| {
                let players = |first: usize| -> Result<Vec<i64>> {
                    let all = [
                        Some(col_i64(r, first)?),
                        col_opt_i64(r, first + 1)?,
                        Some(col_i64(r, first + 2)?),
                        col_opt_i64(r, first + 3)?,
                    ];
                    Ok(all.into_iter().flatten().collect())
                };
                let (own, other) = (players(3)?, players(8)?);
                Ok(SameMatchPair {
                    match_id: col_i64(r, 0)?,
                    match_fingerprint: col_str(r, 1)?,
                    is_nullified: col_bool(r, 2)?,
                    own_players: own.iter().copied().filter(|p| !other.contains(p)).collect(),
                    other_fingerprint: col_str(r, 7)?,
                    other_players: other.iter().copied().filter(|p| !own.contains(p)).collect(),
                })
            },
        )
        .await?;
    Ok(pairs
        .into_iter()
        .filter(|p| !p.own_players.is_empty())
        .collect())
}

/// Compact map of existing USAB matches `(match_fingerprint -> (winner_side, raw_score, status))`
/// so sync Step 4 can skip redundant `SELECT` round-trips for unchanged historical matches.
pub async fn load_existing_usab_match_states(
    conn: &mut DbConn,
) -> Result<HashMap<String, (WinnerSide, Option<String>, MatchStatus)>> {
    let rows = conn
        .query_map(
            "SELECT match_fingerprint, winner_side, raw_score, status \
             FROM dbo.matches WHERE source = N'usab';",
            vec![],
            |r| {
                Ok((
                    col_str(r, 0)?,
                    (
                        WinnerSide::from_str(&col_str(r, 1)?).map_err(|e| anyhow!(e))?,
                        col_opt_str(r, 2)?,
                        MatchStatus::from_str(&col_str(r, 3)?).map_err(|e| anyhow!(e))?,
                    ),
                ))
            },
        )
        .await?;
    Ok(rows.into_iter().collect())
}

/// Acquire a session-scoped SQL Server application lock (`sp_getapplock`) to prevent concurrent
/// startup recompute and daily sync jobs from colliding across overlapping container revisions.
pub async fn try_acquire_app_lock(
    conn: &mut DbConn,
    resource: &str,
    timeout_ms: i32,
) -> Result<bool> {
    let rows = conn
        .query(
            "DECLARE @rc INT; \
             EXEC @rc = sp_getapplock \
                 @Resource = @res, \
                 @LockMode = N'Exclusive', \
                 @LockOwner = N'Session', \
                 @LockTimeout = @timeout_ms; \
             SELECT @rc;",
            vec![p_str("@res", resource), p_i32("@timeout_ms", timeout_ms)],
        )
        .await?;
    let rc = rows
        .first()
        .map(|r| col_i32(r, 0))
        .transpose()?
        .unwrap_or(-999);
    // >= 0 means lock granted (0 = immediate, 1 = granted after wait)
    Ok(rc >= 0)
}

/// Release a previously acquired session-scoped SQL Server application lock.
pub async fn release_app_lock(conn: &mut DbConn, resource: &str) -> Result<()> {
    conn.exec(
        "EXEC sp_releaseapplock @Resource = @res, @LockOwner = N'Session';",
        vec![p_str("@res", resource)],
    )
    .await
}

/// Upsert a match by `(source, match_fingerprint)`.
/// If an existing match's `winner_side`, `raw_score`, or `status` changed, updates it
/// and appends an audit entry to `dbo.match_audit_log`.
pub async fn upsert_match(conn: &mut DbConn, input: &UpsertMatchInput) -> Result<(i64, bool)> {
    let date_str = input.played_date.format("%Y-%m-%d").to_string();

    let existing = conn
        .query(
            "SELECT match_id, club_event, played_date, discipline, round_name, \
             team_a_p1, team_a_p2, team_b_p1, team_b_p2, winner_side, raw_score, status \
             FROM dbo.matches \
             WHERE source = @source AND match_fingerprint = @fp;",
            vec![
                p_str("@source", input.source.as_str()),
                p_str("@fp", &input.match_fingerprint),
            ],
        )
        .await?;

    if let Some(row) = existing.first() {
        let match_id = col_i64(row, 0)?;
        let old_club_event = col_opt_str(row, 1)?;
        let old_date = col_date(row, 2)?;
        let old_disc = col_str(row, 3)?;
        let old_round = col_opt_str(row, 4)?;
        let old_a1 = col_i64(row, 5)?;
        let old_a2 = col_opt_i64(row, 6)?;
        let old_b1 = col_i64(row, 7)?;
        let old_b2 = col_opt_i64(row, 8)?;
        let old_winner = col_str(row, 9)?;
        let old_score = col_opt_str(row, 10)?;
        let old_status = col_str(row, 11)?;

        let changed = old_winner != input.winner_side.as_str()
            || old_score != input.raw_score
            || old_status != input.status.as_str()
            || (input.source == MatchSource::Club
                && (old_club_event != input.club_event
                    || old_date != input.played_date
                    || old_disc != input.discipline.as_str()
                    || old_round != input.round_name
                    || old_a1 != input.team_a_p1
                    || old_a2 != input.team_a_p2
                    || old_b1 != input.team_b_p1
                    || old_b2 != input.team_b_p2));

        if changed {
            let old_payload = json!({
                "club_event": old_club_event,
                "played_date": old_date.to_string(),
                "discipline": old_disc,
                "round_name": old_round,
                "team_a": [old_a1, old_a2],
                "team_b": [old_b1, old_b2],
                "winner_side": old_winner,
                "raw_score": old_score,
                "status": old_status,
            })
            .to_string();
            let new_payload = json!({
                "club_event": input.club_event,
                "played_date": date_str,
                "discipline": input.discipline.as_str(),
                "round_name": input.round_name,
                "team_a": [input.team_a_p1, input.team_a_p2],
                "team_b": [input.team_b_p1, input.team_b_p2],
                "winner_side": input.winner_side.as_str(),
                "raw_score": input.raw_score,
                "status": input.status.as_str(),
            })
            .to_string();

            let update_sql = if input.source == MatchSource::Club {
                "UPDATE dbo.matches SET \
                 club_event = @club_ev, \
                 played_date = CAST(@pdate AS DATE), \
                 discipline = @disc, \
                 round_name = @rname, \
                 team_a_p1 = @a1, team_a_p2 = @a2, team_b_p1 = @b1, team_b_p2 = @b2, \
                 winner_side = @winner, raw_score = @score, status = @status, \
                 duration_minutes = COALESCE(@dur, duration_minutes), \
                 updated_at = SYSUTCDATETIME() \
                 WHERE match_id = @mid; \
                 INSERT INTO dbo.match_audit_log (match_id, change_type, old_payload_json, new_payload_json) \
                 VALUES (@mid, N'score_or_status_changed', @old_json, @new_json);"
            } else {
                "UPDATE dbo.matches SET \
                 club_event = COALESCE(@club_ev, club_event), \
                 played_date = CAST(@pdate AS DATE), \
                 discipline = @disc, \
                 round_name = COALESCE(@rname, round_name), \
                 team_a_p1 = @a1, team_a_p2 = @a2, team_b_p1 = @b1, team_b_p2 = @b2, \
                 winner_side = @winner, raw_score = @score, status = @status, \
                 duration_minutes = COALESCE(@dur, duration_minutes), \
                 updated_at = SYSUTCDATETIME() \
                 WHERE match_id = @mid; \
                 INSERT INTO dbo.match_audit_log (match_id, change_type, old_payload_json, new_payload_json) \
                 VALUES (@mid, N'score_or_status_changed', @old_json, @new_json);"
            };

            conn.exec(
                update_sql,
                vec![
                    p_opt_str("@club_ev", input.club_event.as_deref()),
                    p_str("@pdate", &date_str),
                    p_str("@disc", input.discipline.as_str()),
                    p_opt_str("@rname", input.round_name.as_deref()),
                    p_i64("@a1", input.team_a_p1),
                    p_opt_i64("@a2", input.team_a_p2),
                    p_i64("@b1", input.team_b_p1),
                    p_opt_i64("@b2", input.team_b_p2),
                    p_str("@winner", input.winner_side.as_str()),
                    p_opt_str("@score", input.raw_score.as_deref()),
                    p_str("@status", input.status.as_str()),
                    p_opt_i32("@dur", input.duration_minutes),
                    p_i64("@mid", match_id),
                    p_str("@old_json", old_payload),
                    p_str("@new_json", new_payload),
                ],
            )
            .await?;
        }
        Ok((match_id, changed))
    } else {
        let rows = conn
            .query(
                "INSERT INTO dbo.matches \
                 (source, match_fingerprint, external_key, tournament_id, club_event, played_date, \
                  discipline, category, age_group, round_name, round_order, \
                  team_a_p1, team_a_p2, team_b_p1, team_b_p2, winner_side, raw_score, status, duration_minutes) \
                 OUTPUT INSERTED.match_id \
                 VALUES (@source, @fp, @ext, @tid, @club_ev, CAST(@pdate AS DATE), \
                         @disc, @cat, @age, @rname, @rord, \
                         @a1, @a2, @b1, @b2, @winner, @score, @status, @dur);",
                vec![
                    p_str("@source", input.source.as_str()),
                    p_str("@fp", &input.match_fingerprint),
                    p_opt_str("@ext", input.external_key.as_deref()),
                    p_opt_i64("@tid", input.tournament_id),
                    p_opt_str("@club_ev", input.club_event.as_deref()),
                    p_str("@pdate", date_str),
                    p_str("@disc", input.discipline.as_str()),
                    p_opt_str("@cat", input.category.as_deref()),
                    p_opt_str("@age", input.age_group.as_deref()),
                    p_opt_str("@rname", input.round_name.as_deref()),
                    p_i32("@rord", input.round_order),
                    p_i64("@a1", input.team_a_p1),
                    p_opt_i64("@a2", input.team_a_p2),
                    p_i64("@b1", input.team_b_p1),
                    p_opt_i64("@b2", input.team_b_p2),
                    p_str("@winner", input.winner_side.as_str()),
                    p_opt_str("@score", input.raw_score.as_deref()),
                    p_str("@status", input.status.as_str()),
                    p_opt_i32("@dur", input.duration_minutes),
                ],
            )
            .await?;
        Ok((col_i64(&rows[0], 0)?, true))
    }
}

/// Soft-nullify a match (never hard delete) and log to `dbo.match_audit_log`.
pub async fn nullify_match(conn: &mut DbConn, match_id: i64, reason: &str) -> Result<()> {
    let payload = json!({ "status": "nullified", "reason": reason }).to_string();
    conn.exec(
        "UPDATE dbo.matches SET status = N'nullified', updated_at = SYSUTCDATETIME() \
         WHERE match_id = @mid AND status <> N'nullified'; \
         IF @@ROWCOUNT > 0 \
         INSERT INTO dbo.match_audit_log (match_id, change_type, old_payload_json, new_payload_json) \
         VALUES (@mid, N'nullified_upstream', NULL, @new_json);",
        vec![p_i64("@mid", match_id), p_str("@new_json", payload)],
    )
    .await
}

/// Make a soft-nullified match count again and log to `dbo.match_audit_log`.
pub async fn restore_match(
    conn: &mut DbConn,
    match_id: i64,
    status: MatchStatus,
    reason: &str,
) -> Result<()> {
    let payload = json!({ "status": status.as_str(), "reason": reason }).to_string();
    conn.exec(
        "UPDATE dbo.matches SET status = @status, updated_at = SYSUTCDATETIME() \
         WHERE match_id = @mid AND status = N'nullified'; \
         IF @@ROWCOUNT > 0 \
         INSERT INTO dbo.match_audit_log (match_id, change_type, old_payload_json, new_payload_json) \
         VALUES (@mid, N'restored_upstream', NULL, @new_json);",
        vec![
            p_i64("@mid", match_id),
            p_str("@status", status.as_str()),
            p_str("@new_json", payload),
        ],
    )
    .await
}

/// Soft-nullify `source = 'club'` matches whose `external_key` is no longer present in `data/club_matches.csv`.
pub async fn nullify_removed_club_matches(
    conn: &mut DbConn,
    active_keys: &std::collections::HashSet<String>,
) -> Result<usize> {
    let rows = conn
        .query(
            "SELECT match_id, external_key FROM dbo.matches \
             WHERE source = N'club' AND status <> N'nullified';",
            vec![],
        )
        .await?;

    let mut nullified = 0usize;
    for r in rows {
        let mid = col_i64(&r, 0)?;
        let ext = col_opt_str(&r, 1)?;
        let still_present = ext.as_deref().is_some_and(|k| active_keys.contains(k));
        if !still_present {
            nullify_match(conn, mid, "removed from data/club_matches.csv").await?;
            nullified += 1;
        }
    }
    Ok(nullified)
}

pub async fn load_audit_log_count(conn: &mut DbConn) -> Result<i64> {
    let rows = conn
        .query("SELECT COUNT_BIG(*) FROM dbo.match_audit_log;", vec![])
        .await?;
    col_i64(&rows[0], 0)
}

pub async fn load_all_overrides(conn: &mut DbConn) -> Result<Vec<MatchOverride>> {
    let rows = conn
        .query(
            "SELECT override_id, target_source, target_key, action, new_winner, new_scores, reason \
             FROM dbo.match_overrides ORDER BY override_id ASC;",
            vec![],
        )
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let nw = col_opt_str(&r, 4)?
            .map(|s| WinnerSide::from_str(&s))
            .transpose()
            .map_err(|e| anyhow!(e))?;
        out.push(MatchOverride {
            override_id: col_i64(&r, 0)?,
            target_source: MatchSource::from_str(&col_str(&r, 1)?).map_err(|e| anyhow!(e))?,
            target_key: col_str(&r, 2)?,
            action: OverrideAction::from_str(&col_str(&r, 3)?).map_err(|e| anyhow!(e))?,
            new_winner: nw,
            new_scores: col_opt_str(&r, 5)?,
            reason: col_opt_str(&r, 6)?,
        });
    }
    Ok(out)
}

pub async fn replace_overrides(conn: &mut DbConn, rows: &[MatchOverrideCsvRow]) -> Result<()> {
    conn.begin_tx().await?;
    let res: Result<()> = async {
        conn.exec("DELETE FROM dbo.match_overrides;", vec![])
            .await?;
        for ov in rows {
            conn.exec(
                "INSERT INTO dbo.match_overrides \
                 (target_source, target_key, action, new_winner, new_scores, reason) \
                 VALUES (@src, @key, @act, @nw, @ns, @reason);",
                vec![
                    p_str("@src", ov.target_source.as_str()),
                    p_str("@key", &ov.target_key),
                    p_str("@act", ov.action.as_str()),
                    p_opt_str("@nw", ov.new_winner.map(|w| w.as_str())),
                    p_opt_str("@ns", ov.new_scores.as_deref()),
                    p_opt_str("@reason", ov.reason.as_deref()),
                ],
            )
            .await?;
        }
        Ok(())
    }
    .await;

    match res {
        Ok(()) => conn.commit_tx().await,
        Err(e) => {
            let _ = conn.rollback_tx().await;
            Err(e)
        }
    }
}

/// Atomically replace `dbo.player_ratings` and `dbo.rating_history` using batched multi-row
/// T-SQL `INSERT` statements (fast even for ~500k history rows).
pub async fn replace_ratings_and_history(
    conn: &mut DbConn,
    ratings: &[PlayerRating],
    history: &[RatingHistoryPoint],
) -> Result<()> {
    conn.begin_tx().await?;
    let res: Result<()> = async {
        conn.exec(
            "TRUNCATE TABLE dbo.rating_history; TRUNCATE TABLE dbo.player_ratings;",
            vec![],
        )
        .await?;

        // Pack up to 1,000 rows per T-SQL VALUES clause and up to 5 INSERT statements (5,000 rows)
        // per network round-trip to keep Azure SQL Serverless recompute persistence fast.
        const VALUES_LIMIT: usize = 1000;
        const RATING_EXEC_BATCH: usize = 3000;
        for exec_chunk in ratings.chunks(RATING_EXEC_BATCH) {
            let mut sql = String::with_capacity(exec_chunk.len() * 140);
            for chunk in exec_chunk.chunks(VALUES_LIMIT) {
                sql.push_str(
                    "INSERT INTO dbo.player_ratings \
                     (rating_set, discipline, player_id, mu, sigma, ordinal, matches_played, wins, \
                      losses, last_match_date, last_delta_ordinal, is_provisional, rank_overall) VALUES ",
                );
                for (idx, r) in chunk.iter().enumerate() {
                    if !r.mu.is_finite()
                        || !r.sigma.is_finite()
                        || !r.ordinal.is_finite()
                        || !r.last_delta_ordinal.is_finite()
                    {
                        return Err(anyhow!(
                            "non-finite rating float for player_id={}",
                            r.player_id
                        ));
                    }
                    if idx > 0 {
                        sql.push(',');
                    }
                    let date_sql = match r.last_match_date {
                        Some(d) => format!("'{}'", d.format("%Y-%m-%d")),
                        None => "NULL".to_string(),
                    };
                    sql.push_str(&format!(
                        "({},{},{},{:.12},{:.12},{:.12},{},{},{},{},{:.12},{},{})",
                        sql_nvarchar_literal(r.rating_set.as_str()),
                        sql_nvarchar_literal(r.discipline.as_str()),
                        r.player_id,
                        r.mu,
                        r.sigma,
                        r.ordinal,
                        r.matches_played,
                        r.wins,
                        r.losses,
                        date_sql,
                        r.last_delta_ordinal,
                        if r.is_provisional { 1 } else { 0 },
                        r.rank_overall,
                    ));
                }
                sql.push(';');
            }
            conn.exec(sql, vec![])
                .await
                .context("failed inserting player_ratings batch")?;
        }

        const HISTORY_EXEC_BATCH: usize = 5000;
        for exec_chunk in history.chunks(HISTORY_EXEC_BATCH) {
            let mut sql = String::with_capacity(exec_chunk.len() * 120);
            for chunk in exec_chunk.chunks(VALUES_LIMIT) {
                sql.push_str(
                    "INSERT INTO dbo.rating_history \
                     (rating_set, discipline, player_id, match_id, played_date, \
                      mu_after, sigma_after, ordinal_after, delta_ordinal) VALUES ",
                );
                for (idx, h) in chunk.iter().enumerate() {
                    if !h.mu_after.is_finite()
                        || !h.sigma_after.is_finite()
                        || !h.ordinal_after.is_finite()
                        || !h.delta_ordinal.is_finite()
                    {
                        return Err(anyhow!(
                            "non-finite history float for player_id={} match_id={}",
                            h.player_id,
                            h.match_id
                        ));
                    }
                    if idx > 0 {
                        sql.push(',');
                    }
                    sql.push_str(&format!(
                        "({},{},{},{},'{}',{:.12},{:.12},{:.12},{:.12})",
                        sql_nvarchar_literal(h.rating_set.as_str()),
                        sql_nvarchar_literal(h.discipline.as_str()),
                        h.player_id,
                        h.match_id,
                        h.played_date.format("%Y-%m-%d"),
                        h.mu_after,
                        h.sigma_after,
                        h.ordinal_after,
                        h.delta_ordinal,
                    ));
                }
                sql.push(';');
            }
            conn.exec(sql, vec![])
                .await
                .context("failed inserting rating_history batch")?;
        }

        Ok(())
    }
    .await;

    match res {
        Ok(()) => conn.commit_tx().await,
        Err(e) => {
            let _ = conn.rollback_tx().await;
            Err(e)
        }
    }
}

pub async fn load_all_ratings(conn: &mut DbConn) -> Result<Vec<PlayerRating>> {
    conn.query_map(
        "SELECT rating_set, discipline, player_id, mu, sigma, ordinal, matches_played, \
         wins, losses, last_match_date, last_delta_ordinal, is_provisional, rank_overall \
         FROM dbo.player_ratings;",
        vec![],
        |r| {
            Ok(PlayerRating {
                rating_set: RatingSet::from_str(&col_str(r, 0)?).map_err(|e| anyhow!(e))?,
                discipline: Discipline::from_str(&col_str(r, 1)?).map_err(|e| anyhow!(e))?,
                player_id: col_i64(r, 2)?,
                mu: col_f64(r, 3)?,
                sigma: col_f64(r, 4)?,
                ordinal: col_f64(r, 5)?,
                matches_played: col_i32(r, 6)?,
                wins: col_i32(r, 7)?,
                losses: col_i32(r, 8)?,
                last_match_date: col_opt_date(r, 9)?,
                last_delta_ordinal: col_f64(r, 10)?,
                is_provisional: col_bool(r, 11)?,
                rank_overall: col_i32(r, 12)?,
            })
        },
    )
    .await
}

pub async fn load_all_rating_history(conn: &mut DbConn) -> Result<Vec<RatingHistoryPoint>> {
    // Stream without SQL `ORDER BY` (avoids sorting ~427k+ rows in Azure SQL tempdb;
    // `RankingsCache::from_snapshot` sorts each player's history in exact deterministic replay order).
    conn.query_map(
        "SELECT rating_set, discipline, player_id, match_id, played_date, \
         mu_after, sigma_after, ordinal_after, delta_ordinal \
         FROM dbo.rating_history;",
        vec![],
        |r| {
            Ok(RatingHistoryPoint {
                rating_set: RatingSet::from_str(&col_str(r, 0)?).map_err(|e| anyhow!(e))?,
                discipline: Discipline::from_str(&col_str(r, 1)?).map_err(|e| anyhow!(e))?,
                player_id: col_i64(r, 2)?,
                match_id: col_i64(r, 3)?,
                played_date: col_date(r, 4)?,
                mu_after: col_f64(r, 5)?,
                sigma_after: col_f64(r, 6)?,
                ordinal_after: col_f64(r, 7)?,
                delta_ordinal: col_f64(r, 8)?,
            })
        },
    )
    .await
}

pub async fn load_sync_state(conn: &mut DbConn) -> Result<SyncState> {
    let rows = conn
        .query(
            "SELECT feathers_db_mtime, csv_bundle_hash, openskill_config_hash, \
             CONVERT(NVARCHAR(32), last_sync_started_at, 126), \
             CONVERT(NVARCHAR(32), last_sync_completed_at, 126), \
             last_recompute_duration_ms, rolling_cursor_player_id \
             FROM dbo.sync_state WHERE id = 1;",
            vec![],
        )
        .await?;

    let Some(r) = rows.first() else {
        return Ok(SyncState::default());
    };

    Ok(SyncState {
        feathers_db_mtime: col_opt_str(r, 0)?,
        csv_bundle_hash: col_opt_str(r, 1)?,
        openskill_config_hash: col_opt_str(r, 2)?,
        last_sync_started_at: col_opt_datetime(r, 3)?,
        last_sync_completed_at: col_opt_datetime(r, 4)?,
        last_recompute_duration_ms: col_opt_i64(r, 5)?,
        rolling_cursor_player_id: col_opt_i64(r, 6)?,
    })
}

pub async fn update_sync_state(conn: &mut DbConn, state: &SyncState) -> Result<()> {
    let started = state
        .last_sync_started_at
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%S%.3f").to_string());
    let completed = state
        .last_sync_completed_at
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%S%.3f").to_string());

    conn.exec(
        "UPDATE dbo.sync_state SET \
         feathers_db_mtime = @mtime, \
         csv_bundle_hash = @csv_hash, \
         openskill_config_hash = @cfg_hash, \
         last_sync_started_at = TRY_CAST(@started AS DATETIME2(3)), \
         last_sync_completed_at = TRY_CAST(@completed AS DATETIME2(3)), \
         last_recompute_duration_ms = @dur_ms, \
         rolling_cursor_player_id = @cursor \
         WHERE id = 1;",
        vec![
            p_opt_str("@mtime", state.feathers_db_mtime.as_deref()),
            p_opt_str("@csv_hash", state.csv_bundle_hash.as_deref()),
            p_opt_str("@cfg_hash", state.openskill_config_hash.as_deref()),
            p_opt_str("@started", started.as_deref()),
            p_opt_str("@completed", completed.as_deref()),
            p_opt_i64("@dur_ms", state.last_recompute_duration_ms),
            p_opt_i64("@cursor", state.rolling_cursor_player_id),
        ],
    )
    .await
}

/// Minimal DB inputs required for deterministic OpenSkill replay & walk-forward evaluation,
/// avoiding downloading hundreds of thousands of `rating_history` rows just to discard them.
#[derive(Debug, Clone)]
pub struct ReplayInputs {
    pub players: Vec<Player>,
    pub matches: Vec<MatchRecord>,
    pub overrides: Vec<MatchOverride>,
}

pub async fn load_replay_inputs(conn: &mut DbConn) -> Result<ReplayInputs> {
    let players = load_all_players(conn).await?;
    let matches = load_all_matches(conn).await?;
    let overrides = load_all_overrides(conn).await?;
    Ok(ReplayInputs {
        players,
        matches,
        overrides,
    })
}

/// Load a complete database snapshot for hydrating the in-memory `RankingsCache`
/// using a single short-lived connection.
pub async fn load_snapshot(conn: &mut DbConn) -> Result<DatabaseSnapshot> {
    let players = load_all_players(conn).await?;
    let tournaments = load_all_tournaments(conn).await?;
    let matches = load_all_matches(conn).await?;
    let overrides = load_all_overrides(conn).await?;
    let ratings = load_all_ratings(conn).await?;
    let history = load_all_rating_history(conn).await?;
    let sync_state = load_sync_state(conn).await?;

    Ok(DatabaseSnapshot {
        players,
        tournaments,
        matches,
        overrides,
        ratings,
        history,
        sync_state,
    })
}

fn merge_string_lists(existing: &[String], incoming: &[String]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for s in existing.iter().chain(incoming.iter()) {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            set.insert(trimmed.to_string());
        }
    }
    set.into_iter().collect()
}
