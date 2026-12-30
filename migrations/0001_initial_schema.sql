-- Milestone 1 Initial Schema for badminton-openskill
-- Target: Azure SQL Database (Serverless) & SQL Server 2022

CREATE TABLE dbo.players (
    player_id          BIGINT IDENTITY(1,1) NOT NULL CONSTRAINT PK_players PRIMARY KEY,
    usab_id            NVARCHAR(32)         NULL,
    club_player_key    NVARCHAR(64)         NULL,
    international_key  NVARCHAR(256)        NULL,
    name               NVARCHAR(200)        NOT NULL,
    gender             NVARCHAR(8)          NULL,
    clubs_json         NVARCHAR(MAX)        NOT NULL CONSTRAINT DF_players_clubs_json DEFAULT N'[]',
    states_json        NVARCHAR(MAX)        NOT NULL CONSTRAINT DF_players_states_json DEFAULT N'[]',
    est_birth_year     INT                  NULL,
    country            NVARCHAR(16)         NULL,
    is_international   BIT                  NOT NULL CONSTRAINT DF_players_is_international DEFAULT 0,
    is_inactive        BIT                  NOT NULL CONSTRAINT DF_players_is_inactive DEFAULT 0,
    is_alumni          BIT                  NOT NULL CONSTRAINT DF_players_is_alumni DEFAULT 0,
    last_synced_at     DATETIME2(3)         NULL
);

CREATE UNIQUE INDEX UX_players_usab_id
    ON dbo.players (usab_id)
    WHERE usab_id IS NOT NULL;

CREATE UNIQUE INDEX UX_players_club_player_key
    ON dbo.players (club_player_key)
    WHERE club_player_key IS NOT NULL;

CREATE UNIQUE INDEX UX_players_international_key
    ON dbo.players (international_key)
    WHERE international_key IS NOT NULL;

CREATE TABLE dbo.tournaments (
    tournament_id      BIGINT               NOT NULL CONSTRAINT PK_tournaments PRIMARY KEY,
    source             NVARCHAR(16)         NOT NULL CONSTRAINT DF_tournaments_source DEFAULT N'usab',
    name               NVARCHAR(300)        NOT NULL,
    tournament_type    NVARCHAR(64)         NULL,
    start_date         DATE                 NULL,
    end_date           DATE                 NULL,
    region             NVARCHAR(64)         NULL,
    city               NVARCHAR(128)        NULL,
    state              NVARCHAR(64)         NULL,
    wl_checksum_sha256 NVARCHAR(64)         NULL,
    last_synced_at     DATETIME2(3)         NULL
);

CREATE TABLE dbo.matches (
    match_id           BIGINT IDENTITY(1,1) NOT NULL CONSTRAINT PK_matches PRIMARY KEY,
    source             NVARCHAR(16)         NOT NULL,
    match_fingerprint  NVARCHAR(64)         NOT NULL,
    external_key       NVARCHAR(128)        NULL,
    tournament_id      BIGINT               NULL,
    club_event         NVARCHAR(200)        NULL,
    played_date        DATE                 NOT NULL,
    discipline         NVARCHAR(16)         NOT NULL,
    category           NVARCHAR(16)         NULL,
    age_group          NVARCHAR(16)         NULL,
    round_name         NVARCHAR(128)        NULL,
    round_order        INT                  NOT NULL CONSTRAINT DF_matches_round_order DEFAULT 0,
    team_a_p1          BIGINT               NOT NULL,
    team_a_p2          BIGINT               NULL,
    team_b_p1          BIGINT               NOT NULL,
    team_b_p2          BIGINT               NULL,
    winner_side        NVARCHAR(4)          NOT NULL,
    raw_score          NVARCHAR(128)        NULL,
    status             NVARCHAR(16)         NOT NULL CONSTRAINT DF_matches_status DEFAULT N'completed',
    duration_minutes   INT                  NULL,
    updated_at         DATETIME2(3)         NOT NULL CONSTRAINT DF_matches_updated_at DEFAULT SYSUTCDATETIME(),
    CONSTRAINT FK_matches_tournament FOREIGN KEY (tournament_id) REFERENCES dbo.tournaments (tournament_id),
    CONSTRAINT FK_matches_team_a_p1  FOREIGN KEY (team_a_p1)     REFERENCES dbo.players (player_id),
    CONSTRAINT FK_matches_team_a_p2  FOREIGN KEY (team_a_p2)     REFERENCES dbo.players (player_id),
    CONSTRAINT FK_matches_team_b_p1  FOREIGN KEY (team_b_p1)     REFERENCES dbo.players (player_id),
    CONSTRAINT FK_matches_team_b_p2  FOREIGN KEY (team_b_p2)     REFERENCES dbo.players (player_id)
);

CREATE UNIQUE INDEX UX_matches_source_fingerprint
    ON dbo.matches (source, match_fingerprint);

CREATE INDEX IX_matches_replay_order
    ON dbo.matches (played_date, source, tournament_id, round_order, match_id);

CREATE INDEX IX_matches_tournament_id
    ON dbo.matches (tournament_id)
    WHERE tournament_id IS NOT NULL;

CREATE TABLE dbo.match_overrides (
    override_id        BIGINT IDENTITY(1,1) NOT NULL CONSTRAINT PK_match_overrides PRIMARY KEY,
    target_source      NVARCHAR(16)         NOT NULL,
    target_key         NVARCHAR(128)        NOT NULL,
    action             NVARCHAR(32)         NOT NULL,
    new_winner         NVARCHAR(4)          NULL,
    new_scores         NVARCHAR(128)        NULL,
    reason             NVARCHAR(500)        NULL
);

CREATE UNIQUE INDEX UX_match_overrides_target
    ON dbo.match_overrides (target_source, target_key);

CREATE TABLE dbo.match_audit_log (
    audit_id           BIGINT IDENTITY(1,1) NOT NULL CONSTRAINT PK_match_audit_log PRIMARY KEY,
    match_id           BIGINT               NOT NULL,
    changed_at         DATETIME2(3)         NOT NULL CONSTRAINT DF_match_audit_log_changed_at DEFAULT SYSUTCDATETIME(),
    change_type        NVARCHAR(32)         NOT NULL,
    old_payload_json   NVARCHAR(MAX)        NULL,
    new_payload_json   NVARCHAR(MAX)        NULL,
    CONSTRAINT FK_match_audit_log_match FOREIGN KEY (match_id) REFERENCES dbo.matches (match_id)
);

CREATE TABLE dbo.player_ratings (
    rating_set         NVARCHAR(16)         NOT NULL,
    discipline         NVARCHAR(16)         NOT NULL,
    player_id          BIGINT               NOT NULL,
    mu                 FLOAT                NOT NULL,
    sigma              FLOAT                NOT NULL,
    ordinal            FLOAT                NOT NULL,
    matches_played     INT                  NOT NULL,
    wins               INT                  NOT NULL,
    losses             INT                  NOT NULL,
    last_match_date    DATE                 NULL,
    last_delta_ordinal FLOAT                NOT NULL CONSTRAINT DF_player_ratings_last_delta DEFAULT 0.0,
    is_provisional     BIT                  NOT NULL,
    rank_overall       INT                  NOT NULL,
    CONSTRAINT PK_player_ratings PRIMARY KEY (rating_set, discipline, player_id),
    CONSTRAINT FK_player_ratings_player FOREIGN KEY (player_id) REFERENCES dbo.players (player_id)
);

CREATE INDEX IX_player_ratings_leaderboard
    ON dbo.player_ratings (rating_set, discipline, rank_overall);

CREATE TABLE dbo.rating_history (
    rating_set         NVARCHAR(16)         NOT NULL,
    discipline         NVARCHAR(16)         NOT NULL,
    player_id          BIGINT               NOT NULL,
    match_id           BIGINT               NOT NULL,
    played_date        DATE                 NOT NULL,
    mu_after           FLOAT                NOT NULL,
    sigma_after        FLOAT                NOT NULL,
    ordinal_after      FLOAT                NOT NULL,
    delta_ordinal      FLOAT                NOT NULL,
    CONSTRAINT PK_rating_history PRIMARY KEY (rating_set, discipline, player_id, match_id),
    CONSTRAINT FK_rating_history_player FOREIGN KEY (player_id) REFERENCES dbo.players (player_id),
    CONSTRAINT FK_rating_history_match  FOREIGN KEY (match_id)  REFERENCES dbo.matches (match_id)
);

CREATE INDEX IX_rating_history_player
    ON dbo.rating_history (player_id, rating_set, discipline, played_date, match_id);

CREATE TABLE dbo.sync_state (
    id                          INT          NOT NULL CONSTRAINT PK_sync_state PRIMARY KEY,
    feathers_db_mtime           NVARCHAR(64) NULL,
    csv_bundle_hash             NVARCHAR(64) NULL,
    last_sync_started_at        DATETIME2(3) NULL,
    last_sync_completed_at      DATETIME2(3) NULL,
    last_recompute_duration_ms  BIGINT       NULL,
    rolling_cursor_player_id    BIGINT       NULL
);

INSERT INTO dbo.sync_state (id) VALUES (1);
