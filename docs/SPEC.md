# `badminton-openskill` — Technical Specification & Milestone 1 (`v0.1.0`) Plan

> [!NOTE]
> This specification was finalized through a structured design interview and live inspection of `https://www.16feathers.org` and `https://openskill.philihp.com` (v5.2.0). It is ready to hand directly to `/goal` for Milestone 1 (`v0.1.0`) implementation.

---

## 1. Goals & Architectural Overview

Build a Rust web application (`https://github.com/markovarghese/badminton-openskill`) that computes and displays **OpenSkill** ratings for badminton players, complementing **`16feathers.org`** (linking back to `https://www.16feathers.org/#player/<usab_id>` for USAB player profiles instead of duplicating bios/medals).

### System Architecture

```mermaid
flowchart LR
    F16["16feathers.org JSON API"] -->|"Daily polite sync (2-3 req/s)"| Sync["crates/sync"]
    CSV["Repo CSVs (data/*.csv)"] -->|"SHA-256 hash check & validation"| Sync
    Sync -->|"Upsert & canonical dedup"| DB["crates/db (mssql-tds)"]
    DB <-->|"On-demand conn + wake retry"| SQL[("Azure SQL Serverless / Local Docker MSSQL")]
    DB -->|"Load matches"| Engine["crates/ratings (OpenSkill v5.2.0)"]
    Engine -->|"<1s full replay + atomic swap"| Cache["In-Memory Arc<RankingsCache> (<80 MB)"]
    Cache -->|"Zero-DB reads"| API["crates/server (Axum JSON API + Svelte SPA)"]
    User["Browser"] <-->|"HTTPS"| API
```

### Key Architectural Invariants
- **Zero DB reads on web traffic**: All web requests (leaderboards, player rating history, matchup predictor, metadata) read exclusively from an in-memory `Arc<RankingsCache>` (~50–80 MB RAM for ~4.5k players, ~77k matches, ~500k history points).
- **Azure SQL stays paused**: The server opens short-lived, on-demand `mssql-tds` connections only on startup (to load the cache + check repo CSV hash) and during sync/recompute when `/api/db-mtime` or `data/*.csv` actually changed, then closes connections immediately so Azure SQL Free Serverless auto-pauses.
- **100% read-only web server in v1**: No admin UI or auth surface in v1; all non-`16feathers.org` data (club players, club matches, USAB/club score overrides & nullifications) lives in version-controlled `data/*.csv` files validated in CI.
- **Single container deployment**: Multi-stage Node (Svelte build) + Rust (release binary) Docker image deployed to **Azure Container Apps** (Consumption, `minReplicas = 1`, `0.25 vCPU / 0.5 GiB`) from **GHCR** via **GitHub Actions OIDC** and **`release-please`** SemVer releases.

---

## 2. Repository & Cargo Workspace Layout

```text
badminton-openskill/
├── Cargo.toml                  # Cargo workspace ([workspace.package].version = "0.1.0")
├── Cargo.lock
├── Dockerfile                  # Multi-stage: Node (Svelte build) + Rust (release) -> minimal runtime
├── docker-compose.yml          # Local MSSQL 2025 Developer container + optional app service
├── .env.example                # Local env template (MSSQL_CONNECTION_STRING, etc.)
├── crates/
│   ├── domain/                 # Canonical types, score parser, match fingerprinting, CSV schemas & validator
│   ├── ratings/                # Pure-Rust, zero-IO OpenSkill v5.2.0 engine, deterministic replay, tuning & calibration
│   ├── db/                     # mssql-tds client, Azure SQL wake-up retry, embedded T-SQL migrations, repos
│   ├── sync/                   # 16feathers.org polite HTTP client, W/L diff sync, rolling sweep, CSV reconciler
│   ├── server/                 # Axum router, in-memory RankingsCache, JSON API, SPA static serving, daily sync task
│   └── cli/                    # Unified binary entrypoint: serve | migrate | validate-csv | import-csv | sync | recompute | evaluate | tune | calibrate
├── frontend/                   # Svelte 5 + Vite + TypeScript SPA
├── data/                       # Repo-managed CSVs (checked by CI; see docs/CLUB_DATA.md)
│   ├── club_players.csv
│   ├── club_matches.csv
│   └── match_overrides.csv
├── migrations/                 # Versioned T-SQL scripts embedded via include_str!
│   ├── 0001_initial_schema.sql
│   └── 0002_openskill_config_hash.sql
├── infra/
│   ├── main.bicep              # Azure SQL Free Serverless + Container Apps Env + Container App
│   └── AZURE_SETUP.md          # OIDC federated credential, subscription & secret setup guide
└── .github/
    └── workflows/
        ├── ci.yml              # Rust test/clippy/fmt, CSV validation, Svelte check/build, Docker build
        ├── release-please.yml  # Conventional Commits -> SemVer PR -> calls deploy.yml on release
        └── deploy.yml          # Reusable workflow_call + workflow_dispatch -> GHCR push + Azure OIDC deploy
```

---

## 3. OpenSkill v5.2.0 & Rating-Set Specification

Reference specification: **`https://openskill.philihp.com`** (`openskill.js` v5.2.0).

### 3.1 Rating Sets & Ladders
Two rating sets, each with two discipline ladders (**4 ladders total**):

| Rating Set | Matches Included | Disciplines |
|---|---|---|
| **`usab`** | `16feathers.org` USAB tournament matches (with `match_overrides.csv` applied) | `singles` (`BS`, `GS`), `doubles` (`BD`, `GD`, `XD`) |
| **`club`** (Combined) | All `usab` matches **+** all `data/club_matches.csv` matches (with overrides applied) | `singles` (all singles), `doubles` (all doubles) |

- **Age & Gender Pooling**: All age groups (`U11`–`U19`, `Open`/adult) and genders are pooled within each ladder so cross-age play-ups, `XD`, and mixed club matches naturally calibrate the graph. Users filter the UI by **Gender**, **Age Group**, **Club**, **State**, **Provisional**, and **International**.
- **Provisional Status**: Players with `< 5` rated matches in a `(rating_set, discipline)` are marked `provisional = true` (shown with a badge; filterable on/off on leaderboards).

### 3.2 Player Identity, Linking & International Players
- Every player has a unified internal `player_id` (`BIGINT IDENTITY`).
- Optional unique `usab_id` (`NVARCHAR(32)`, nullable) links directly to `https://www.16feathers.org/#player/<usab_id>`.
- Optional unique `club_player_key` (`NVARCHAR(64)`, nullable) identifies players in `data/club_players.csv`.
  - If a club-only player later receives a USAB ID, adding `usab_id` to their row in `data/club_players.csv` links/merges their identity to the USAB player record so all club + USAB history stays unified.
- **International / PanAm Opponents** (non-USAB players from `16feathers.org` PanAm events with `opponent_countries` non-empty):
  - Stored with `usab_id = NULL`, `country = <ISO3>`, `is_international = 1`, deterministically keyed by `international_key` (`<country>:<normalized_name>`) (treated as non-USAB/club-style players with no `16feathers.org` USAB profile link).
  - Initialized with the standard newcomer prior (`mu = 25.0, sigma = 8.333`, configurable; updated in `v1.0.0` from the earlier `(32.0, 6.0)` prior after Milestone 2 validation in [`docs/TUNING_REPORT_v1.0.0.md`](TUNING_REPORT_v1.0.0.md) showed the elevated prior overrated international rosters).

### 3.3 Exact OpenSkill v5.2.0 Parameters & Score Margin Formula
- **Model**: **Plackett-Luce** (`openskill.js` v5.2.0 default).
- **Hyperparameters** *(`OpenSkillConfig::production_v2_0_0()`, from the Milestone 3 study in [`docs/TUNING_REPORT.md`](TUNING_REPORT.md); `stock_v5_2_0()` and `production_v1_0_0()` are preserved for reference)*:
  - `mu = 25.0`, `sigma = 25.0 / 3.0` (`8.333333333333334`) for all newcomers (including PanAm international opponents, where empirical validation showed the elevated `(32.0, 6.0)` prior overrated international rosters)
  - `beta = 8.0` (stock `25.0 / 6.0`, `v1.0.0` `9.0`) — matches empirical match variance and the margin-amplified $\mu$ spread
  - `tau = 0.0` (stock `25.0 / 300.0`, `v1.0.0` `0.50`) — replaced by calendar-time growth
  - `sigma_decay_annual_tau = 6.0`, `sigma_decay_grace_days = 30` — before each match, and when serving live ratings, $\sigma' = \min(\sigma_0, \sqrt{\sigma^2 + 6.0^2 / 365.25 \cdot \max(0, \text{days since last match} - 30)})$, where $\sigma_0$ is the player's starting prior. $\mu$ never changes from inactivity. Stored ratings and history are as of each match; `delta_ordinal` is measured from the grown pre-match rating.
  - `kappa = 0.0001` — per-match `sigma` shrink floor
  - `limit_sigma = true` — clamps `sigma_final = min(sigma_old, sigma_new)` so winning a match never lowers a player's `ordinal` on leaderboards
  - `pairwise_margin = false` — uses `openskill.js` v5.2.0 default margin amplification (`margin = 3.5`; stock and `v1.0.0` use `2.5`)
- **Match Status & Score-Margin Handling**:
  - **Walkover** (`score == "Walkover"` or `status = 'walkover'`): Persisted and shown in match history with a `Walkover` badge; **skipped** during OpenSkill rating updates.
  - **Nullified** (`status = 'nullified'` via `16feathers.org` removal or `match_overrides.csv`): Persisted for auditability with a `Nullified` badge; **skipped** during rating updates.
  - **Duplicate-Participant Upstream Anomalies**: Malformed upstream records where the same `player_id` appears more than once in a match (on both sides or twice on the same team) are **skipped** during OpenSkill rating updates and walk-forward evaluation.
  - **Retirement** (`status = 'retired'`, e.g., `"21-15, 5-2 Ret."`): **Rated as pure Win/Loss** (`rank = [1, 2]`, no margin amplification).
  - **Completed Match Without Scores**: **Rated as pure Win/Loss** (`rank = [1, 2]`).
  - **Completed Match With Parsed Game Scores** (handles 15-point, 21-point, and deuce games):
    1. For each game $i$ with winner points $w_i$ and loser points $l_i$ (from the match winner's perspective):
       $$g_i = \frac{w_i - l_i}{\max(w_i, l_i)} \in [-1, 1]$$
    2. Compute clamped average margin:
       $$\bar{g} = \operatorname{clamp}\!\left(\frac{1}{n}\sum_{i=1}^{n} g_i,\; 0.0,\; 1.0\right)$$
       *(Clamping at $\ge 0$ guarantees the match winner is never inverted in best-of-3 matches where the winner scored fewer total points, e.g. 21–19, 8–21, 21–19 $\rightarrow \bar{g} = 0.0$, falling back to pure W/L.)*
    3. Pass OpenSkill `score = [10.0, 10.0 - 10.0 * avg_margin]` with configurable `margin = 3.5` (so `diff = 10.0 * avg_margin`):
       - Wins up to ~35% point margin (e.g., `21–14`) have `diff <= 3.5` $\rightarrow$ standard `1.0x` update.
       - Dominant wins (`diff > 3.5`, e.g., `21–10` or `21–5`) amplify $\mu$ deltas by OpenSkill's `1 + ln(1 + diff - margin)` while keeping $\sigma$ unaffected.
- **Display Ordinal**:
  $$\text{ordinal} = \text{target} + \alpha \times (\mu - z \times \sigma) = 1500.0 + 20.0 \times (\mu - 3.0 \times \sigma)$$
  - Newcomer starts at `1500.0`; across USAB juniors under the `v2.0.0` parameters, typical ratings span `~800–3200`. Raw `mu` and `sigma` are displayed in player detail views and API responses.
- **Predictions**: Implement OpenSkill v5.2.0 `predict_win(teams)` (normalized win probabilities) and `predict_draw(teams)` (match competitiveness/quality score) for 1v1 and 2v2 matchups.
- **Deterministic Replay Ordering**: Full chronological recomputation across all active matches sorted by `(played_date ASC, source_rank ASC, tournament_id ASC, round_order ASC, category ASC, age_group ASC, match_fingerprint ASC)` — 100% independent of SQL `IDENTITY` IDs so ratings are bit-for-bit identical across DB wipes, rebuilds, or incremental sync histories. Expected runtime: **< 1 second** in Rust for ~77k matches across both rating sets, recording current ratings + per-match rating history snapshots `(mu_after, sigma_after, ordinal_after, delta_ordinal)`.
- **Walk-Forward Accuracy Evaluator (`crates/ratings` + `cli evaluate`)**: Prequential (zero-leakage) chronological evaluator that calls `predict_win` *before* `rate` on every rated match after a configurable warm-up window (default: both sides have `>= 5` prior rated matches, plus optional `--eval-from` / `--eval-to` chronological split dates to prevent overfitting). Computes **Log-Loss**, **Brier Score**, **Pick Accuracy**, and **Calibration / ECE** across probability decile buckets (`50–60%`, ..., `90–100%`), broken down by overall, `singles` vs. `doubles`, and `international` (PanAm) matches. Supports CLI flags to compare parameter variants (pure W/L vs. `margin` values, `tau`, `beta`, `limit_sigma`, and international prior `mu`/`sigma`).

---

## 4. Data Ingestion & Reconciliation

### 4.1 `16feathers.org` Observed API & Polite Sync Strategy
Live inspection of `https://www.16feathers.org` confirmed a JSON-backed SPA (~122 tournaments since Jun 2021, ~4,554 players / ~2,029 active, ~76,693 matches; `robots.txt` allows `/` for standard user agents):
- `GET /api/db-mtime` — DB modification timestamp.
- `GET /api/tournaments` — All tournaments by year (`id`, `name`, `type`, `start_date`, `end_date`, `region`, `city`, `state`).
- `GET /api/tournament/<id>` — Participating `events[].players[]` with `player_id` (USAB ID), `name`, `wins`, `losses` (no individual matches here).
- `GET /api/player/<usab_id>` — Full player metadata (`name`, `gender`, `clubs`, `states`, `est_birth_year`, `inactive`, `alumni`, `panam_years`) and nested `tournaments[].events[].matches[]` (`date`, `event_type`, `round`, `result`, `score`, `duration_minutes`, `partner`, `partner_id`, `opponent_ids`, `opponent_names`, `opponent_countries`).

**Sync Protocol (`crates/sync`)**:
1. **Politeness**: Honest `User-Agent: badminton-openskill/<semver> (+https://github.com/markovarghese/badminton-openskill)`, token-bucket rate limiter at **2–3 req/sec** with jitter, exponential backoff on HTTP 429/5xx, resumable checkpointing for initial backfill.
2. **Daily Automated Sync** (plus `cli sync` manual trigger):
   - Step 1: Poll `GET /api/db-mtime`. If unchanged since last recorded `db_mtime` in memory, **skip immediately without waking Azure SQL**.
   - Step 2: Fetch `GET /api/tournaments` + `GET /api/tournament/<id>` for all tournaments (~122 requests, ~40s). Compute per-tournament `(event, player_id, wins, losses)` checksums and diff against stored snapshots to identify **all new or retroactively changed players** (even months later).
   - Step 3: Fetch `GET /api/player/<usab_id>` for all affected players **plus** a rolling sweep of ~150 oldest-refreshed active players/day (to catch score-only edits where W/L totals did not change).
   - Step 4: **Canonical Match Deduplication**: Because each domestic match appears on 2 (singles) or 4 (doubles) player profiles, canonicalize every match with a deterministic SHA-256 `match_fingerprint` derived from `(tournament_id, category, age_group, round, canonical_sorted_team_a, canonical_sorted_team_b, played_date)`.
   - Step 5: **Change & Nullification Detection**: If a synced match's score/winner changes, update it and record a row in `match_audit_log`. If a previously synced match disappears from *all* participating refreshed players' profiles for that tournament, mark `status = 'nullified'` (soft delete, never hard delete).
   - Step 6: Run `< 1s` deterministic full recompute, persist updated ratings & history snapshots, update `sync_state`, and atomically swap `Arc<RankingsCache>`.

### 4.2 Repo-Managed CSVs (`data/*.csv`)
All non-`16feathers.org` data lives in `data/` in Git (see **[docs/CLUB_DATA.md](CLUB_DATA.md)** for complete schemas, linking rules, and examples):
1. **`data/club_players.csv`**:
   - Columns: `club_player_key,name,gender,club,state,est_birth_year,usab_id`
   - Links club-only players to a `usab_id` when known (or later when added).
2. **`data/club_matches.csv`**:
   - Columns: `match_key,played_date,club_event,discipline,team_a_p1,team_a_p2,team_b_p1,team_b_p2,winner,scores,status,notes`
   - Player references use `usab:<id>` or `club:<club_player_key>`. `discipline` is `singles` or `doubles`; `winner` is `A` or `B`; `status` is `completed` | `retired` | `walkover`.
3. **`data/match_overrides.csv`**:
   - Columns: `target_source,target_key,action,new_winner,new_scores,reason`
   - `target_source`: `usab` (keyed by `match_fingerprint`) or `club` (keyed by `match_key`).
   - `action`: `override_score` | `nullify` | `restore`.
   - Always applied as an overlay after `16feathers.org` ingestion so upstream syncs never overwrite manual fixes.

**Validation & Auto-Reconciliation**:
- `cli validate-csv` runs in **GitHub Actions CI** on every PR/push and fails on unknown player keys, malformed dates/scores, duplicate keys, or invalid discipline/team arity.
- On server startup (and `cli import-csv`), a SHA-256 hash of `data/*.csv` is compared against `sync_state.csv_bundle_hash`; if changed, CSVs are reconciled idempotently and ratings recomputed.

---

## 5. Database (`mssql-tds`) & T-SQL Migrations

- **Driver**: Microsoft's official **`mssql-tds`** crate (`crates/db`).
- **Connection Lifecycle**: Short-lived, on-demand connections (no persistent idle pool keeping Azure SQL awake). Built-in exponential retry/backoff for Azure SQL serverless cold-resume errors (e.g., error `40613`, transient login timeout up to ~90s).
- **Migrations**: Embedded T-SQL scripts (`migrations/0001_initial_schema.sql`, ...) applied transactionally by a lightweight runner tracked in `dbo._schema_migrations (version, name, checksum_sha256, applied_at)`.

### Core Tables (`0001_initial_schema.sql`, `0002_openskill_config_hash.sql`)
- `players` (`player_id`, `usab_id`, `club_player_key`, `international_key`, `name`, `gender`, `clubs_json`, `states_json`, `est_birth_year`, `country`, `is_international`, `is_inactive`, `is_alumni`, `last_synced_at`)
- `tournaments` (`tournament_id`, `source`, `name`, `tournament_type`, `start_date`, `end_date`, `region`, `city`, `state`, `wl_checksum_sha256`, `last_synced_at`)
- `matches` (`match_id`, `source` [`usab`|`club`], `match_fingerprint`, `external_key`, `tournament_id`, `club_event`, `played_date`, `discipline` [`singles`|`doubles`], `category`, `age_group`, `round_name`, `round_order`, `team_a_p1`, `team_a_p2`, `team_b_p1`, `team_b_p2`, `winner_side` [`A`|`B`], `raw_score`, `status` [`completed`|`retired`|`walkover`|`nullified`], `duration_minutes`, `updated_at`)
- `match_overrides` (`override_id`, `target_source`, `target_key`, `action`, `new_winner`, `new_scores`, `reason`)
- `match_audit_log` (`audit_id`, `match_id`, `changed_at`, `change_type`, `old_payload_json`, `new_payload_json`)
- `player_ratings` (`rating_set` [`usab`|`club`], `discipline` [`singles`|`doubles`], `player_id`, `mu`, `sigma`, `ordinal`, `matches_played`, `wins`, `losses`, `last_match_date`, `last_delta_ordinal`, `is_provisional`, `rank_overall`)
- `rating_history` (`rating_set`, `discipline`, `player_id`, `match_id`, `played_date`, `mu_after`, `sigma_after`, `ordinal_after`, `delta_ordinal`)
- `sync_state` (`id`, `feathers_db_mtime`, `csv_bundle_hash`, `openskill_config_hash`, `last_sync_started_at`, `last_sync_completed_at`, `last_recompute_duration_ms`, `rolling_cursor_player_id`)

---

## 6. Web Server (`Axum`) & Frontend (`Svelte / TypeScript`)

### 6.1 Read-Only JSON API (Served 100% From `Arc<RankingsCache>`)
Ratings, `σ` and ranks in every response are **live**: stored ratings projected to the latest rated match date in the rating set, capped at the current US Central date (which is also the fallback when a set has no ratings). They are computed once when the cache loads, so nobody drifts while no matches are played. `/api/rankings` and `/api/predict` return the requested set's date as `as_of_date`; `/api/meta` and `/api/players/...` return `as_of_date` (USAB) and `club_as_of_date`. Age groups use the current US Central date. Birth years from `16feathers.org` are the earliest that fit the age groups entered, so a player who would turn 11 this year stays in U11 unless they played an ORC or Junior Nationals (minimum age 9) too early to be a year younger, or have entered only older age groups this year (`may_still_be_u11`). Audit timestamps stay in UTC.

Responses expose only the derived `age_group`, never `est_birth_year`, a birth date or an exact age; `crates/server/tests/api_tests.rs` checks every public endpoint for this.

Every `/api/*` route except `/api/health` is rate limited per visitor with a token bucket (`crates/server/src/rate_limit.rs`): bursts of 60 requests, then 5 per second (`RATE_LIMIT_PER_SECOND`, `RATE_LIMIT_BURST`; `RATE_LIMIT_PER_SECOND=0` disables it). The sustained rate is sized to the heaviest call, a full player page (up to ~0.5 MB of JSON) on 0.25 vCPU; the burst covers one person opening a shared doubles matchup (~10 calls). Over-limit requests get `429 Too Many Requests` with `Retry-After` and a JSON `error`, which every SPA page shows, including the predictor's search box, shared-link loading and rating updates. The visitor's address is the rightmost `X-Forwarded-For` entry, which Azure Container Apps ingress appends, falling back to the TCP peer; IPv4 addresses count individually and IPv6 addresses by `/64` block. Counts are kept in memory, which works because `maxReplicas = 1`.

- `GET /api/health` — `{ status, app_version, git_sha, cache_loaded, players_count, matches_count, last_sync_at }` (`Cache-Control: no-store`)
- `GET /api/meta` — OpenSkill parameters, `model_validation` summary metrics, available filter facets (clubs, states, age groups), `16feathers.org` `db_mtime`, CSV hash, SemVer version.
- `GET /api/rankings` — Query params: `set` (`usab`|`club`), `discipline` (`singles`|`doubles`), `gender` (`all`|`M`|`F`), `age_group` (`all`|`U11`..`U19`|`open`), `club`, `state`, `include_provisional` (`bool`), `include_international` (`bool`), `q` (name or USAB ID search), `page`, `page_size`.
- `GET /api/players/usab/:usab_id`, `GET /api/players/club/:club_key`, `GET /api/players/intl/:country/:slug` (plus backward-compatible `GET /api/players/:id`) — Player summary, stable `player_key`/`player_url`, `16feathers_url` (when `usab_id` present), USAB & Club Singles/Doubles ratings (`ordinal`, `mu`, `sigma`, `rank_overall`, `ladder_total`, `wins`, `losses`, `provisional`), full rating history series, and match history with per-match `delta_ordinal` and status badges.
- `GET /api/players/search?q=...&set=...&discipline=...` — Fast typeahead search for the Matchup Predictor.
- `POST /api/predict` — Body: `{ set, discipline, team_a: [player_id, ...], team_b: [player_id, ...] }` $\rightarrow$ returns `{ team_a_win_prob, team_b_win_prob, draw_quality, expected_score, team_a_players, team_b_players, rating_stakes, h2h_exact_a_wins, h2h_exact_b_wins, direct_matches, common_opponents, team_a_history, team_b_history }`.

### 6.2 Svelte 5 + TypeScript SPA (4 Pages)
1. **Leaderboard (`/`)**: Plain-English scale cue (**higher is stronger**, starts at 1500, typical range ~800–3200) with collapsible **"How to read these ratings"** guide, `USAB` vs `Club (Combined)` and `Singles` vs `Doubles` toggles, full filter bar (gender, age group, club, state, provisional, international), live search, paginated table showing Rank, Player (internal link carrying the active `?ladder=` param + external `16feathers.org ↗` icon when `usab_id` exists), `Rating ↑`, `Skill (μ ± σ)`, `W–L`, and `Last Δ` (with accessible `?` tooltips on rating headers and `Prov` badges). All non-default filters/toggles/search/page sync to URL query parameters via `history.replaceState` for shareable links without polluting browser Back history.
2. **Player Rating Detail (`/players/usab/:usab_id`, `/players/club/:club_key`, `/players/intl/:country/:slug`)**: Permanent, wipe-proof natural-key URLs (with automatic canonicalization from legacy numeric `/players/:id`), side-by-side clickable USAB & Club Singles/Doubles cards showing Rating (`Higher ↑` cue), `Skill μ ± σ` with `?` tooltip, and `Rank #X / Total` (plus `Top X%` when in the top half), **"Compare Head-to-Head →"** button (pre-filling `/predict`) and prominent **"View full USAB profile on 16feathers.org ↗"** link (no duplicated USAB bio/medals), interactive **Rating History Chart** (SVG timeline with `Higher = stronger ↑` cue, plus a dashed segment to a hollow "As of <date>" marker when inactivity has changed the rating), and **Match History & Rating Delta Table** (`USAB Δ` / `Club Δ` with `?` tooltips, scores, partner/opponents with one-click `H2H` links, `Walkover`/`Nullified`/`Retired` badges) scoped by default to the currently selected ladder (calling out total vs. rated counts when unrated `Walkover`/`Nullified` matches are present), with an **All Matches** toggle to view all disciplines and sources together. Active `?ladder=` and `?matches=all` selections sync to URL query parameters via `history.replaceState`.
3. **Head-to-Head & Matchup Predictor (`/predict`)**: Interactive 1v1 (Singles) and 2v2 (Doubles) builder with typeahead player selection and side-swap, displaying live win probability bar, calibrated **Expected Match Projection** (`15-pt` default / `21-pt` toggle synced to `?format=21`, 4-bar set breakdown locked to headline win %, and IQR typical game score band), Match Competitiveness indicator (with `?` tooltip), **Projected Rating Stakes** (close vs. dominant win/loss ranges), WTN-inspired **Mirrored Stat Comparison** (rating, confidence derived from `σ`, ladder rank, overall record, direct H2H tally, common-opponents record), **Dual-Line Rating History Comparison** (1v1 shared calendar-date SVG chart with timeframe filter, vertical `H2H` meeting markers, and a dashed segment to the as-of date for each inactive player), **Direct Head-to-Head Match History** (exact pair-vs-pair + any-partner toggle in Doubles), and **Competitors in Common** (grouped W–L / Win % table with `All time / Past year / Past 6 mos` filter, `TOTAL` summary row, and expandable rows showing exact side-by-side match scores, dates, and rating deltas). Active `?set=`, `?discipline=`, `?format=`, `?a=`, and `?b=` stable natural player keys (e.g. `usab:100001`) sync to URL query parameters via `history.replaceState` and hydrate directly on shared link load.
4. **Methodology & Status (`/about`)**: Opens with a jargon-free **"Quick Guide for Players & Parents"** (higher is stronger vs. USTA WTN, 1500 baseline & ~800–3200 range, `μ ± σ` & `Prov`, cross-age & margin rules), followed by **Model Validation & Accuracy** (held-out `2025–2026` Log-Loss, Pick Accuracy, ECE, `v1.0.0` and Elo comparison, and Best-of-3 score calibration summary), OpenSkill v5.2.0 Plackett-Luce math, uncertainty growth during inactivity, US Central age-group rollover, normalized score-margin weighting, `limitSigma`, international prior, full **OpenSkill** attribution (`openskill.philihp.com`, `philihp/openskill.js`, Weng & Lin JMLR 2011) and `16feathers.org` attribution, sync freshness, and app SemVer + commit SHA.

---

## 7. Hosting, CI/CD & SemVer Release Workflow

- **Azure Subscription**: Configured via GitHub repository variable `AZURE_SUBSCRIPTION_ID`.
- **Hosting**: **Azure Container Apps** (Consumption plan, `minReplicas = 1`, `maxReplicas = 1`, `0.25 vCPU / 0.5 GiB`, HTTPS ingress on port `8080`, health probe `/api/health`) — live at `https://shuttleskill.org`.
- **DNS**: Cloudflare DNS only (grey cloud, no proxy) so Azure's managed certificate can renew. If the Cloudflare proxy is ever turned on, the API rate limit must read the visitor from `CF-Connecting-IP` instead of `X-Forwarded-For`, or every visitor would share Cloudflare's address.
- **Database**: **Azure SQL Database** (Free Serverless tier, GP_S_Gen5, auto-pause enabled).
- **Container Registry**: **GHCR** (`ghcr.io/markovarghese/badminton-openskill`).
- **SemVer & `release-please`**:
  - Root `Cargo.toml` defines `[workspace.package].version = "0.1.0"`, inherited by all workspace crates (`version.workspace = true`).
  - `release-please.yml` tracks Conventional Commits on `main` and maintains a Release PR updating root `Cargo.toml`, `frontend/package.json`, and `CHANGELOG.md`.
  - Merging the Release PR tags `vX.Y.Z` and creates a GitHub Release, then `release-please.yml` invokes `deploy.yml` via `workflow_call` (manual redeploys/rollbacks also supported via `workflow_dispatch`):
    1. Builds multi-stage Docker image passing `--build-arg APP_VERSION=X.Y.Z --build-arg GIT_SHA=<sha>`.
    2. Pushes `:X.Y.Z`, `:X.Y`, `:latest`, and `:sha-<short>` to GHCR.
    3. Authenticates to Azure via **OIDC** (`azure/login@v2`, zero long-lived secrets) and updates the Azure Container App revision.
- **Infrastructure as Code**: `infra/main.bicep` + `infra/AZURE_SETUP.md` documenting one-time resource provisioning, OIDC federated credential setup, and Azure SQL firewall/connection string secret configuration.

---

## 8. Milestone 1 (`v0.1.0`) Verifiable Acceptance Criteria

Milestone 1 delivers the **complete, locally verified `v0.1.0` codebase ready to deploy** (user triggers live Azure provisioning & initial ~25-minute full `16feathers.org` backfill after review). Every criterion below must be verified before Milestone 1 is marked complete:

1. **Workspace & Code Quality**:
   - `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` all pass with zero warnings/errors.
   - `frontend`: `npm ci && npm run check && npm run build` passes cleanly.
2. **OpenSkill v5.2.0 Mathematical Fidelity (`crates/ratings`)**:
   - Golden unit tests verify `plackett_luce` (`rate` with `rank`, `score`+`margin`, `tau`, `limit_sigma = true`), `ordinal(z=3, alpha=20, target=1500)`, `predict_win`, and `predict_draw` against reference outputs from `openskill.js` v5.2.0 (tolerance `< 1e-6`).
   - Unit tests cover: 15-pt & 21-pt & deuce score parsing, best-of-3 loser-more-points clamping (`avg_margin >= 0`), walkover exclusion, retirement pure-W/L fallback, nullified match exclusion, international experienced prior, club-to-USAB player linking, and full replay determinism (including retroactive score edit + nullification changing downstream ratings cleanly).
   - Benchmark/test confirms full replay of synthetic 80,000-match dataset completes in `< 2s` in release mode.
   - Unit & CLI integration tests verify `cli evaluate` computes exact Log-Loss, Brier Score, Pick Accuracy, and Calibration/ECE buckets on deterministic synthetic matches (confirming zero future leakage and clean parameter comparison output).
3. **Database & T-SQL Migrations (`crates/db`)**:
   - `docker compose up -d mssql` boots local SQL Server 2022; `cli migrate` applies `migrations/0001_initial_schema.sql` cleanly and is idempotent on re-run.
   - Integration tests against local Docker MSSQL verify player/tournament/match upserts, canonical deduplication, CSV import & club-to-USAB merge, override/nullification overlay, rating & history snapshot persistence, and `RankingsCache` hydration.
4. **`16feathers.org` Sync & Repo CSV Validation (`crates/sync`, `crates/cli`)**:
   - Mocked HTTP integration tests verify `/api/db-mtime` no-op skip, tournament W/L checksum diff detection, player match canonical deduplication (2-way singles & 4-way doubles), retroactive score edit logging, nullification when a match vanishes from all players, and international PanAm opponent parsing.
   - Live polite smoke test (`cli sync --limit-players 10` against `https://www.16feathers.org`) succeeds cleanly into local Docker MSSQL, triggers recompute, and populates real USAB data.
   - `cli validate-csv` passes on valid sample `data/*.csv` fixtures and fails with clear line-level errors on malformed test CSVs.
5. **Web Server, In-Memory Cache & Svelte SPA (`crates/server`, `frontend/`)**:
   - Server boots against local Docker MSSQL, hydrates `Arc<RankingsCache>`, and serves `/api/health`, `/api/meta`, `/api/rankings`, `/api/players/:id`, and `POST /api/predict` **even after stopping the local MSSQL container** (proving 100% zero-DB web reads!).
   - Headless browser verification confirms all 4 Svelte pages (`/`, `/players/:id`, `/predict`, `/about`) render with real synced + sample club data, zero console/runtime errors, working filters/search, interactive rating history chart, working 1v1/2v2 predictor, `16feathers.org/#player/<usab_id>` link-back, and displayed SemVer version (`0.1.0`).
6. **Container, CI/CD & Azure Infra**:
   - `docker build` succeeds cleanly for the multi-stage Node + Rust image, and the resulting container starts and passes `/api/health` against local Docker MSSQL.
   - `.github/workflows/ci.yml`, `release-please.yml`, `deploy.yml`, `infra/main.bicep`, and `infra/AZURE_SETUP.md` are complete, lint-clean (valid YAML/Bicep), and parameterized for Azure OIDC deployment and GHCR `ghcr.io/markovarghese/badminton-openskill`.

---

## 9. Milestone 2 (`v1.0.0`) Specification & Verifiable Acceptance Criteria

> [!NOTE]
> Finalized through a structured design interview and data inspection of the full local SQL Server 2025 `16feathers.org` dataset (~4,829 players, ~77,134 matches; ~55k 21-pt Best-of-3 matches in 2021–2025 and ~5.7k 15-pt + ~9.8k 21-pt Best-of-3 matches in 2026). Ready to hand directly to `/goal` for Milestone 2 (`v1.0.0`) implementation.

Milestone 2 hardens the statistical model and adds calibrated match-outcome projections before cutting **`v1.0.0`**, while preserving all core architectural invariants: **100% zero-DB web reads**, **in-process daily sync (`maxReplicas = 1`)**, and the **`0.25 vCPU / 0.5 GiB`** Azure Container App memory budget.

### 9.1 Workstream A — Parameter Tuning Evaluation & Production Decision Policy

1. **Evaluation Harness & Baselines (`crates/ratings`, `crates/cli`)**:
   - Extend `crates/ratings` + `cli evaluate` with a structured sweep mode (e.g., `cli evaluate --sweep` or `cli tune`) that runs prequential (strict zero-leakage) walk-forward evaluation across:
     - **Score Margin (`margin`)**: `None` (pure W/L), `1.5`, `2.5` (current default), `3.5`, `5.0`.
     - **Dynamics (`tau`)**: e.g. `0.0`, `25/600` (`0.0417`), `25/300` (`0.0833`, default), `0.15`, `0.25`.
     - **Skill Spread (`beta`)**: e.g. `2.5`, `3.333`, `25/6` (`4.167`, default), `5.5`, `7.0`.
     - **Sigma Clamping (`limit_sigma`)**: `true` vs. `false` (measured diagnostically to quantify the exact accuracy vs. ordinal-monotonicity trade-off).
     - **International PanAm Prior (`international_mu`, `international_sigma`)**: e.g. `(25.0, 8.333)` (no prior), `(30.0, 6.0)`, `(32.0, 6.0)` (default), `(35.0, 5.0)`.
   - Implement a **standard Elo baseline** (initial rating `1500`, team-average rating for doubles, swept over standard $K$-factors e.g. `K = 24, 32`) alongside **Pure W/L OpenSkill** (replacing the originally sketched USAB ranking points baseline, as historical point-in-time USAB points are not stored in the database).
   - **Chronological Splits & Slices**:
     - **Validation set**: `2021-01-01` through `2024-12-31` (`warmup = 5` prior rated matches per participant).
     - **Held-out test set**: `2025-01-01` through latest `2026` data (`warmup = 5`).
     - Report **Log-Loss**, **Brier Score**, **Pick Accuracy**, and **ECE** (with calibration buckets) across `Overall`, `Singles`, `Doubles`, `International`, AND a dedicated **`2026 15-pt` vs. `2026 21-pt`** slice breakdown to confirm generalization across the 2026–2027 15-point scoring transition.
2. **Production Hyperparameter Decision Rule**:
   - Use a **single global `OpenSkillConfig`** across all 4 ladders (`usab`/`club` × `singles`/`doubles`).
   - **Keep stock OpenSkill v5.2.0 defaults unless** a candidate configuration improves Log-Loss by **$\ge 0.002$** over defaults on **BOTH** the `2021–2024` validation set **AND** the `2025–2026` held-out test set, **without** degrading overall ECE or violating leaderboard ordinal monotonicity (`limit_sigma = true`).
3. **Tuning Report & `/about` Methodology Surface**:
   - Commit **`docs/TUNING_REPORT.md`** documenting the dataset snapshot, exact split counts, full sweep results, Elo vs. Pure W/L vs. Tuned OpenSkill comparisons, 2026 15-pt vs. 21-pt slice analysis, final `v1.0.0` parameter decision, and Section 9.2 calibration validation metrics.
   - Surface a concise **"Model Validation & Accuracy"** summary section on `/about` (`frontend/src/pages/AboutPage.svelte`), populated from structured summary fields in `GET /api/meta` (held-out `2025–2026` Log-Loss, Pick Accuracy, ECE, match count, and Elo comparison).
4. **Automatic Recompute on Config Change (`migrations/0002_openskill_config_hash.sql`)**:
   - Add an idempotent T-SQL migration `migrations/0002_openskill_config_hash.sql` adding `openskill_config_hash NVARCHAR(64) NULL` to `dbo.sync_state`.
   - Compute a deterministic SHA-256 fingerprint of the active `OpenSkillConfig`. On server startup (within the existing short-lived startup DB connection, right after CSV reconciliation) and on `cli recompute` / `cli sync`, if `sync_state.openskill_config_hash` differs from the active config hash (or is `NULL`), automatically run `recompute_ratings_in_db` and persist the new hash before hydrating `RankingsCache`. Subsequent restarts with an unchanged config remain zero-recompute no-ops.

### 9.2 Workstream B — Calibrated Expected Set Breakdown & Score Band on `/predict`

1. **Offline Fitting & Static Storage (`crates/ratings/src/calibration.rs`, `cli calibrate`)**:
   - Add a `cli calibrate` command that runs a strict prequential walk-forward pass on the local SQL Server dataset using the finalized `v1.0.0` `OpenSkillConfig`, fits compact calibration parameters, evaluates them on chronological held-out test splits, and prints ready-to-commit Rust constants + JSON summary.
   - Commit the compact fitted parameters directly in `crates/ratings/src/calibration.rs` (zero startup CPU overhead, zero temporary RAM spike on `0.5 GiB`, auditable held-out accuracy, works on empty/small dev DBs).
2. **Format Classification & Chronological Splits**:
   - Classify completed Best-of-3 matches (2 or 3 parsed games where the winner won 2 games; strictly excluding walkovers, retirements, single-game consolation matches such as `1×21` or `1×31`, and malformed scores) into:
     - **`21-pt` Best-of-3**: games played to 21 (max game score `21..=30`, excluding 15-pt matches). Train on `2021–2024`, validate held-out on `2025–2026`.
     - **`15-pt` Best-of-3**: games played to 15 (winning game scores `15..=21` without non-deuce 21-pt games, reflecting the 2026–2027 USAB/BWF 3×15 rollout). Because ~100% of 15-pt Best-of-3 matches (~5,700) occur in `2026`, train on the **earliest 70%** chronologically and validate held-out on the **latest 30%**.
   - Fit **4 separate low-parameter curves**: `{Singles, Doubles} × {15-pt, 21-pt}`.
3. **Statistical Models & Coherence Guarantees**:
   - **Expected Best-of-3 Set Breakdown (`2–0`, `2–1`, `1–2`, `0–2`)**:
     - Fit a **signed-logit straight-set logistic model** per `(discipline, format)`:
       $$P(\text{straight sets} \mid \text{winner has pre-match prob } p_w) = \sigma\!\left(a + b \cdot \operatorname{logit}(\operatorname{clamp}(p_w, \epsilon, 1 - \epsilon))\right)$$
     - At prediction time, given OpenSkill `predict_win` probabilities $p_A$ and $p_B = 1 - p_A$:
       - $P(\text{A } 2\text{–}0) = p_A \cdot P(\text{straight} \mid p_A)$
       - $P(\text{A } 2\text{–}1) = p_A \cdot (1 - P(\text{straight} \mid p_A))$
       - $P(\text{B } 2\text{–}1) = p_B \cdot (1 - P(\text{straight} \mid p_B))$
       - $P(\text{B } 2\text{–}0) = p_B \cdot P(\text{straight} \mid p_B)$
     - Guarantees exact mathematical coherence ($P(2\text{–}0) + P(2\text{–}1) \equiv p_A$, $P(1\text{–}2) + P(0\text{–}2) \equiv p_B$, sum $\equiv 1.0$) and captures the higher 3-game frequency of underdog upsets ($p_w < 0.5$).
     - Report held-out 4-class Log-Loss, 4-class Brier Score, and straight-set calibration error in `docs/TUNING_REPORT.md`.
   - **Expected Per-Game Score Band (`15-pt` and `21-pt`)**:
     - Fit smooth monotonic curves per `(discipline, format)` mapping favorite win probability $p_{\text{fav}} = \max(p_A, p_B) \in [0.5, 1.0]$ (via $\operatorname{logit}(p_{\text{fav}}) \ge 0$) to the **expected typical game loser points** (median/mean) and the **25th–75th percentile (IQR) loser-point range**, clamped cleanly to `[0, target_points - 2]`, representing a typical game score for the predicted favorite (or typical game margin in a 50/50 toss-up).
     - Report held-out point MAE and empirical IQR coverage (~50% target) in `docs/TUNING_REPORT.md`.
4. **API Contract (`POST /api/predict` & `GET /api/meta`)**:
   - Extend `PredictResponse` with an `expected_score` payload returning **both `pt15` and `pt21`** projections in a single response (enabling instant client-side format switching with zero extra HTTP requests):
     - Each format (`pt15`, `pt21`) includes `{ target_points, set_probs: { a_2_0, a_2_1, b_2_1, b_2_0 }, favorite_side, expected_loser_pts, loser_pts_p25, loser_pts_p75, sample_size }`.
     - Include `has_provisional_player: bool` so the UI can surface a clear uncertainty caveat.
   - Extend `GET /api/meta` with `model_validation` summary metrics for `/about`.
5. **Frontend UX (`frontend/src/pages/PredictPage.svelte` & `AboutPage.svelte`)**:
   - Add a compact **Expected Match Projection** card directly below the Win Probability Bar and above Projected Rating Stakes:
     - Segmented **`15-pt` / `21-pt`** format toggle **defaulting to `15-pt`** (aligned with 2027+ USAB/BWF scoring), synced to `?format=21` in the URL via `history.replaceState` only when non-default.
     - **4-bar Expected Set Breakdown** (`2–0`, `2–1`, `1–2`, `0–2`) color-coded to Team A vs. Team B, summing cleanly to `100%` and aligning with the headline win probability.
     - **Typical Game Score & Range** (e.g. `~15–10` with `Typical range: 15–8 to 15–12`, and accessible `?` tooltip explaining the IQR band and favorite/toss-up interpretation).
     - Subtle **Provisional / Wider Uncertainty** badge whenever any selected player is provisional (`< 5` rated matches) or unrated.
   - Update `AboutPage.svelte` (`/about`) to document the `v1.0.0` validation study metrics, Elo comparison, and calibrated set/score projection methodology.

### 9.3 Milestone 2 (`v1.0.0`) Verifiable Acceptance Criteria

`/goal` must complete and verify all criteria below locally, stopping with clean commits on `main` ready for user review of `docs/TUNING_REPORT.md` before pushing and cutting `v1.0.0` (`Release-As: 1.0.0`):

1. **Parameter Tuning Study & Production Config**:
   - Full sweep executed on the real local SQL Server 2025 dataset (~77k matches) across `2021–2024` validation and `2025–2026` held-out test, including Elo baseline and `2026 15-pt` vs. `2026 21-pt` slices.
   - `docs/TUNING_REPORT.md` checked in with reproducible CLI commands, full metric tables, and explicit justification applying the Section 9.1.2 decision rule.
   - If the decision rule triggers a hyperparameter change, `OpenSkillConfig::default()` is updated accordingly (and golden tests updated/separated clearly between stock v5.2.0 math tests and production config tests).
2. **Migration & Auto-Recompute**:
   - `migrations/0002_openskill_config_hash.sql` applies cleanly and idempotently on local SQL Server 2025.
   - Unit and MSSQL integration tests verify that changing `OpenSkillConfig` triggers automatic recomputation and updates `sync_state.openskill_config_hash`, while an unchanged config skips recomputation.
3. **Calibrated Set Breakdown & Score Band**:
   - `cli calibrate` fits all 4 curves (`{Singles, Doubles} × {15-pt, 21-pt}`) on the real local dataset and logs chronological held-out metrics (4-class Log-Loss, Brier, straight-set calibration, point MAE, IQR coverage) recorded in `docs/TUNING_REPORT.md`.
   - Unit tests in `crates/ratings` verify mathematical invariants across all probabilities $p_A \in (0, 1)$: exact coherence ($P(2\text{–}0) + P(2\text{–}1) = p_A$, $P(1\text{–}2) + P(0\text{–}2) = 1 - p_A$), symmetry under team swap, monotonicity of straight-set probability and expected loser points, and valid score bounds `[0, target_points - 2]`.
4. **API, Frontend & Documentation**:
   - `POST /api/predict` returns coherent `expected_score.{pt15, pt21}` for both 1v1 and 2v2 matchups; `GET /api/meta` exposes `model_validation` metrics.
   - `PredictPage.svelte` renders the Expected Match Projection card (defaulting to `15-pt`, instant `15-pt`/`21-pt` toggle, `?format=21` URL sync, provisional caveat badge); `AboutPage.svelte` surfaces the validation summary.
   - `README.md` and `docs/SPEC.md` updated cleanly for `v1.0.0`.
5. **Quality Gate, Memory Budget & End-to-End Verification**:
   - `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (including `mssql_integration` against SQL Server 2025), and `cli validate-csv --data-dir ./data` all pass with zero warnings/errors.
   - `frontend`: `npm run check && npm run build` passes with zero errors/warnings.
   - Rebuilt local Docker image boots cleanly, passes `/api/health`, `/api/meta`, and `POST /api/predict` **even after stopping `mssql`** (zero-DB reads verified), and stays comfortably below the `0.5 GiB` container memory budget (RSS verified via `docker stats`).
   - Headless browser verification confirms `/predict` (Singles + Doubles, `15-pt` default + `21-pt` toggle + URL sync + provisional badge) and `/about` (Model Validation card) render with zero console/runtime errors.
   - All changes cleanly committed on `main` (not yet pushed), ready for user review before cutting `v1.0.0`.

---

## 10. Milestone 3 (`v2.0.0`) Specification & Verifiable Acceptance Criteria

> [!NOTE]
> Finalized after an empirical walk-forward experiment on the live local SQL Server 2025 `16feathers.org` dataset (`4,829` players, `74,061` rated USAB matches) showed that replacing per-match `tau` with calendar-time `σ` growth during inactivity improves held-out `2025–2026` Log-Loss by `~0.0050–0.0056` (`2.5×–2.8×` the `0.002` adoption bar) while simultaneously improving ECE, Brier Score, Pick Accuracy, Singles, Doubles, and long-layoff (`≥180d` / `≥365d`) slices. Ready to hand directly to `/goal` for Milestone 3 (`v2.0.0` major release) implementation.

Milestone 3 upgrades the statistical rating engine to **`v2.0.0`** ("Replay + live everywhere" calendar-time uncertainty growth), aligns junior age-group boundaries to **US Central Time (`America/Chicago`)**, and recalibrates all Best-of-3 score curves and UI confidence thresholds — while preserving all core architectural invariants (**100% zero-DB web reads**, **deterministic replay**, **in-process daily sync with `maxReplicas = 1`**, and the **`0.25 vCPU / 0.5 GiB`** Azure Container App memory budget).

### 10.1 Workstream A — US Central Time Clock (`America/Chicago`)

1. **Canonical US Central Date Helper (`crates/domain`)**:
   - Add `chrono-tz` and expose canonical helpers (`us_central_today() -> NaiveDate`, `us_central_date(dt: DateTime<Utc>) -> NaiveDate`) backed by `chrono_tz::America::Chicago` (automatically handling CST `UTC-6` and CDT `UTC-5` transitions).
2. **Where US Central Time Applies**:
   - **Junior Age Groups & Facets**: Replace `Utc::now().year()` with `us_central_today().year()` across `/api/meta`, `/api/rankings`, `/api/players/...`, and `/api/predict` (`crates/server/src/api.rs`) so Jan 1 USAB age-group rollovers align with US midnight rather than `00:00 UTC`.
   - **CSV Birth Year Validation**: Use `us_central_today().year()` as the upper bound for `est_birth_year` in `crates/domain/src/csv_data.rs`.
3. **Where It Does Not Apply: Live Ratings**:
   - Live `σ` / `ordinal` / `rank_overall` are projected to `as_of_date = min(latest_rated_match_date, us_central_today())` for each rating set (`usab`: latest rated USAB match; `club`: latest rated USAB or club match; `us_central_today()` if the set has no ratings). Nobody drifts during an off-season or when `16feathers.org` stops updating, while players who sit out more than 30 days relative to recent tournaments still do.
4. **Where UTC Remains Unchanged**:
   - Keep all system/audit timestamps (`last_synced_at`, `last_sync_started_at`, `last_sync_completed_at`, `updated_at`, `cache_loaded_at`) in UTC ISO-8601.
5. **API `as_of_date` Exposure**:
   - Include the rating set's `as_of_date: NaiveDate` (`YYYY-MM-DD`) in `GET /api/meta`, `GET /api/rankings`, `GET /api/players/...`, and `POST /api/predict` responses so the frontend draws drift endpoints at the exact server date. `/api/meta` and `/api/players/...` cover both sets, so they also return `club_as_of_date`.

### 10.2 Workstream B — Calendar-Time `σ` Growth & Joint Tuning Re-Sweep

1. **Model Formulation (`crates/domain`, `crates/ratings`)**:
   - Extend `OpenSkillConfig` with calendar-time inactivity `σ` growth parameters:
     - `sigma_decay_annual_tau: f64` (annual variance-growth parameter; `0.0` disables calendar decay, preserved as `0.0` in `stock_v5_2_0()` and `production_v1_0_0()`).
     - `sigma_decay_grace_days: u32` (elapsed-day grace period before `σ` starts growing; `0` means continuous from day 1).
   - Include both fields in `OpenSkillConfig::config_hash_sha256()` so existing production deployments automatically detect the `v1.0.0` → `v2.0.0` config change on startup and run `recompute_ratings_in_db` via the existing `0002_openskill_config_hash.sql` mechanism (no new DB migration required).
   - Implement a single pure helper `apply_inactivity_sigma_growth(rating: Rating, prior_sigma: f64, last_match_date: Option<NaiveDate>, target_date: NaiveDate, config: &OpenSkillConfig) -> Rating`:
     $$\text{eff\_days} = \max\!\left(0,\; (\text{target\_date} - \text{last\_match\_date}) - \text{grace\_days}\right)$$
     $$\sigma' = \min\!\left(\sigma_0,\; \sqrt{\sigma^2 + \frac{\tau_{\text{annual}}^2}{365.25} \cdot \text{eff\_days}}\right)$$
     where $\sigma_0$ is the player's starting prior `sigma` (`config.sigma` for domestic players, `config.international_sigma` for international players). Mean skill $\mu$ is never decayed directly — only uncertainty $\sigma$ grows during inactivity, naturally lowering conservative `ordinal = 1500 + 20 × (μ − 3σ)` and speeding re-calibration upon return.
   - Apply `apply_inactivity_sigma_growth` right before each match in deterministic replay (`crates/ratings/src/replay.rs`), walk-forward evaluation/tuning (`evaluate.rs`), and calibration (`calibration.rs`). Keep `limit_sigma = true` inside `rate_plackett_luce` relative to the pre-match decayed `σ` so playing and winning a match still never lowers a player's ordinal.
2. **Joint Hyperparameter Tuning Re-Sweep (`crates/ratings/src/evaluate.rs`, `cli tune`)**:
   - Extend `run_tuning_sweep` (`cli tune` / `cli evaluate --sweep`) to benchmark `v1.0.0` (`production_v1_0_0()`) alongside stock OpenSkill v5.2.0 and Elo baselines against a joint grid over `(margin, beta, tau, sigma_decay_annual_tau, sigma_decay_grace_days, intl_prior)` (plus a linear daily-delta diagnostic) on:
     - **Validation split**: `2021-01-01` – `2024-12-31` (`warmup = 5`)
     - **Held-out test split**: `2025-01-01` – latest `2026` data (`warmup = 5`)
   - Report **Log-Loss**, **Brier Score**, **Pick Accuracy**, and **ECE** across `Overall`, `Singles`, `Doubles`, `International`, `2026 15-pt` vs. `2026 21-pt`, and comeback-gap slices (`<90d`, `≥90d`, `≥180d`, `≥365d`).
3. **Production `v2.0.0` Adoption Rule**:
   - Adopt `OpenSkillConfig::production_v2_0_0()` (and set `OpenSkillConfig::default()` to it) **only if** the single top validation candidate improves Log-Loss by **$\ge 0.002$** over **`v1.0.0`** on **BOTH** `2021–2024` validation **AND** `2025–2026` held-out test, does **not** degrade overall ECE on either split, and preserves `limit_sigma = true` during matches.
   - Preserve `OpenSkillConfig::stock_v5_2_0()` and `OpenSkillConfig::production_v1_0_0()` as named constructors for reference/regression tests.

### 10.3 Workstream C — Best-of-3 Score Re-Calibration (`cli calibrate`) & Reporting

1. **Refit Static Calibration Curves (`crates/ratings/src/calibration.rs`)**:
   - Ensure `fit_calibration_curves` applies `apply_inactivity_sigma_growth` identically to replay/evaluation during its prequential walk-forward pass.
   - Run `cli calibrate` with the finalized `v2.0.0` config to refit all 4 static curves (`{Singles, Doubles} × {15-pt, 21-pt}`) and verify held-out 4-class Log-Loss, straight-set ECE, and continuous IQR coverage (~50% target).
2. **Update Validation Metadata & Docs**:
   - Update `PRODUCTION_MODEL_VALIDATION` in `crates/ratings/src/calibration.rs` (surfaced via `GET /api/meta` and `/about`).
   - Update `docs/TUNING_REPORT.md` with the full `v2.0.0` tuning sweep, `v1.0.0` vs. `v2.0.0` slice comparisons (including comeback gaps and `2026 15-pt` / `21-pt`), updated `σ` / `ordinal` percentiles, and refreshed Best-of-3 calibration tables.
   - Update `docs/SPEC.md` (Sections 3 & 6) and `README.md` to reflect `v2.0.0`.

### 10.4 Workstream D — "Replay + Live Everywhere" Cache & Frontend UX

1. **Live Projection at Cache Hydration in `RankingsCache` (`crates/server/src/cache.rs`, `api.rs`)**:
   - Database tables (`player_ratings`, `rating_history`) continue storing exact deterministic post-last-match snapshots (`mu`, `sigma`, `ordinal`, `last_match_date`).
   - `RankingsCache` computes live ratings once per hydration (startup or sync/recompute), using each rating set's `as_of_date` from Section 10.1. There is no daily recomputation or internal lock:
     - Applies `apply_inactivity_sigma_growth(stored_rating, last_match_date, as_of_date, config)` to every rated player on each `(rating_set, discipline)` ladder.
     - Computes live `sigma`, live `ordinal`, and re-sorted live `rank_overall` (breaking ties identically to `replay.rs`: `ordinal DESC, mu DESC, stable_key ASC`).
   - All read endpoints (`/api/rankings`, `/api/players/...`, `/api/players/search`, `/api/predict`) read from these same live ratings so displayed rating, `σ`, and `rank_overall` are 100% consistent across the entire site and match the exact prequential prediction model.
   - `POST /api/predict` uses live decayed ratings for both win probability / expected score projection and simulated rating stakes (where pre-match `σ` reflects inactivity up to `as_of_date`).
2. **Dashed Inactivity Drift Segment on Rating History Charts (`RatingChart.svelte`, `DualRatingChart.svelte`)**:
   - When a player has rating history points, `as_of_date > last_match_date`, and live `ordinal` differs from the final match's `ordinal_after` by `> 0.05` (inactivity uncertainty drift):
     - Render a **dashed line segment** from the last match point `(last_match_date, last_ordinal_after)` to a distinct muted/hollow marker labeled `"As of <as_of_date>"` at `(as_of_date, live_ordinal)` on `RatingChart.svelte` (and per player on `DualRatingChart.svelte`).
     - Include a clear hover tooltip on that marker showing the live rating, inactivity drift since `last_match_date`, and `as_of_date` so the top Rating Card and the chart endpoint always reconcile visually.
     - Ensure timeframe filters (`6M`, `1Y`, `2Y`, `All`) and X-axis domain calculations include `as_of_date` cleanly when the drift tail is shown, without counting the drift point as a played match.
3. **Recalibrated `/predict` Confidence Thresholds (`frontend/src/pages/PredictPage.svelte`)**:
   - Update the `High / Medium / Low` `σ` confidence cutoffs and `?` tooltip explanations in `PredictPage.svelte` to match the new `v2.0.0` empirical non-provisional singles `σ` quartiles reported in `docs/TUNING_REPORT.md` (replacing the `v1.0.0` `σ ≤ 6.3` / `σ ≤ 7.4` cutoffs).
4. **Methodology Page (`/about`)**:
   - Update `frontend/src/pages/AboutPage.svelte` to explain calendar-time uncertainty growth during inactivity (why `σ` rises while `μ` stays fixed), why it is measured to the latest match, the US Central Time age-group rollover, and the `v2.0.0` held-out validation metrics vs. `v1.0.0` and Elo.

### 10.5 Milestone 3 (`v2.0.0`) Verifiable Acceptance Criteria

`/goal` must complete and verify all criteria below locally, stopping with clean commits on a feature branch (`main` requires a pull request) ready for user review before pushing and cutting **`v2.0.0`** (`Release-As: 2.0.0`):

1. **US Central Time & Rollover Correctness**:
   - Unit tests verify `us_central_date` across UTC midnight boundaries in both CST (`UTC-6`, e.g., `2027-01-01T02:00Z` → `2026-12-31`, keeping 2016-born players in `U11` until US Central midnight) and CDT (`UTC-5`, summer DST).
   - Server API tests verify `/api/meta`, `/api/rankings`, `/api/players/...`, and `/api/predict` return the latest rated match date as `as_of_date`, and compute age groups using US Central Time.
2. **Calendar-Time `σ` Growth & Joint Tuning Study**:
   - Full joint sweep executed on the real local SQL Server 2025 dataset across `2021–2024` validation and `2025–2026` held-out test (including `2026 15-pt` vs. `2026 21-pt` and comeback-gap slices).
   - `OpenSkillConfig::production_v2_0_0()` satisfies the Section 10.2.3 adoption rule (`≥ 0.002` Log-Loss improvement over `v1.0.0` on both validation and test, non-degraded ECE, `limit_sigma = true` during matches).
   - Unit tests verify `apply_inactivity_sigma_growth` (grace period, cap at prior `σ`, zero-day no-op, monotonicity), replay determinism, `config_hash_sha256` change detection, and automatic startup recompute on SQL Server 2025 without manual intervention.
3. **Best-of-3 Re-Calibration**:
   - `cli calibrate` refits all 4 curves (`{Singles, Doubles} × {15-pt, 21-pt}`) under `production_v2_0_0()`, all mathematical invariant tests pass, and `docs/TUNING_REPORT.md` records the full `v2.0.0` tuning and calibration metrics.
4. **"Replay + Live Everywhere" Consistency & UI**:
   - Server tests verify that for an inactive player, live `ordinal`, live `σ`, and re-sorted `rank_overall` are identical across `/api/rankings`, `/api/players/...`, `/api/players/search`, and `/api/predict`, that `usab` and `club` each use their own `as_of_date`, that nothing drifts when time passes without new matches, and that `as_of_date` is capped at, and falls back to, `us_central_today()`.
   - Headless browser verification confirms:
     - Inactive player profiles render the **dashed drift segment** to `as_of_date` on `RatingChart.svelte` matching the top rating card's live ordinal, with working hover tooltips and timeframe filters.
     - Active players with zero drift render cleanly without a redundant drift tail.
     - `/predict` renders updated confidence tiers, dual-line chart drift tails, and recalibrated `15-pt` / `21-pt` score projections with zero console/runtime errors.
     - `/about` displays updated `v2.0.0` methodology and validation metrics.
5. **Quality Gate, Memory Budget & Zero-DB Verification**:
   - `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (including `mssql_integration` against local SQL Server 2025), and `cli validate-csv --data-dir ./data` all pass with zero warnings/errors.
   - `frontend`: `npm run check && npm run build` passes cleanly.
   - Rebuilt local Docker image boots cleanly, auto-recomputes via `openskill_config_hash`, serves `/api/health`, `/api/meta`, `/api/rankings`, `/api/players/...`, and `POST /api/predict` **even after stopping `mssql`** (zero-DB reads verified), and stays comfortably below the `0.5 GiB` container memory budget (`docker stats`).
   - All changes cleanly committed on a feature branch (not yet pushed), ready for user review before cutting **`v2.0.0`** (`Release-As: 2.0.0`).

---

## 11. Milestone 4 (Draft): Margin-Based Rating Rules for Repeat Opponents

> [!IMPORTANT]
> **Draft under evaluation. Nothing in this section is adopted.** Production stays on `OpenSkillConfig::production_v2_0_0()`. This draft was committed before any result was computed. Results go in [`docs/MILESTONE_4_EXPERIMENT.md`](MILESTONE_4_EXPERIMENT.md).

### 11.1 Problem

Two players who meet almost daily on the Club ladder, such as a parent and child, can distort ratings:

- **One always wins:** each further loss lowers the loser's rating, although a result everyone expected says little new about either player.
- **They split games evenly:** every match shrinks both players' `σ`. The shown rating is `1500 + 20 × (μ − 3σ)`, so both rise well above equally strong players who play less.

The proposal is to predict the margin before each match and move `μ` only by how far the actual margin differs from it. The question for this milestone is whether such a rule also predicts real matches better.

### 11.2 Shared Definitions

All rules start from `production_v2_0_0()`, work per ladder and discipline like `replay_ladder`, and apply `apply_inactivity_sigma_growth` before every match.

- $M_T = \sum \mu$ and $S_T = \sum \sigma^2$ per team; $c = \sqrt{2\beta^2 + S_A + S_B}$; $z = (M_A - M_B) / c$.
- **Signed margin**, from side A: each completed game gives $g_j = (\text{pts}_A - \text{pts}_B) / \max(\text{pts}_A, \text{pts}_B)$, and $m = \operatorname{mean}(g_j)$, without clamping.
- **No usable score** (retired or scoreless): every rule uses rule A for that match, so all rules see the same matches.
- **Pair key:** singles `{a, b}`; doubles `{sorted team A, sorted team B}`, regardless of side. $k$ is 1 plus the number of earlier rated matches with that key on the ladder, either over all time or over the trailing 365 days.
- **Expected margin curve:** $E(z) = a \tanh(bz)$ and $V(z) = v_0 + v_1 z^2$, the variance of $m$ around $E$. Fitted by least squares per discipline and 15/21-point format on scored validation matches, then frozen for test. Floors: $V \ge 0.005$ and $E'(z) \ge 10^{-4}$. Matches with mixed targets count as 21-point. A format with fewer than 500 validation matches uses that discipline's 21-point curve.
- **Margin update**, given an expected margin $d$: with $s = E'(z)/c$, $D = s^2 (S_A + S_B) + V(z)$ and $e = m - d$, each team A player gets $\mu_i \mathrel{+}= \lambda\, \sigma_i^2\, (s/D)\, e$ and each team B player the same, subtracted. `σ` comes from `rate_plackett_luce` on the same match. A variant uses $\sigma_i^2 \mathrel{\times}= \max(\kappa,\, 1 - \sigma_i^2 s^2 / D)$ instead. There is no margin multiplier, and the win or loss itself does not enter.

### 11.3 Rules

| Rule | Update |
|---|---|
| **A**, today | `rate_plackett_luce` with `match_openskill_scores` |
| **B**, pair history | Rule A at $k = 1$. After that, the margin update with $d$ = mean of the pair's earlier margins |
| **C**, from ratings | The margin update with $d = E(z)$ at every match |
| **D**, mix | The margin update with $d = h \cdot \text{history} + (1 - h) E(z)$, where $h = n / (n + 10)$ and $n = k - 1$ |
| **E**, repeat weighting | Rule A, then only a share $w = 5 / (k + 4)$ of its change to `μ` and `σ²` is applied. **E′** weights only `μ` |

**Display-only limit on the uncertainty bonus** (can be added to any rule): keep a second value $\sigma_d$ per player with $\sigma_d^2 \leftarrow \max(\sigma_{new}^2,\; \sigma_d^2 + w(\sigma_{new}^2 - \sigma_{old}^2))$ after each match, plus the same inactivity growth, capped at the prior. The shown rating uses $\sigma_d$ and predictions use $\sigma$, so Log-Loss cannot judge this part.

> [!NOTE]
> **Dropped after round 1.** In the club simulation this limit made every rule worse, so round 2 does not use it.

### 11.4 Evaluation Plan

1. **Harness:** the Milestone 3 walk-forward evaluator on the USAB ladder with `warmup = 5`, predicting strictly before each update. Validation is `2021–2024`, test is `2025` onward.
2. **Tuning on validation only:** `beta` (5 to 12), `λ` (0.5 to 1.5), the constants 5, 4 and 10, the pair-history window, the `σ` variant, and whether the curves are refitted once from the rule's own ratings. Rules B, C and D change the scale of `μ`, so their win probability is $\Phi(\gamma z)$ with $\gamma$ also fitted on validation.
3. **Selection:** per rule, the config with the lowest validation Log-Loss among those whose validation ECE is no worse than production's, or the lowest Log-Loss if none qualifies. Only that one config is scored on test, once.
4. **Control:** rule A with the same freedom to retune `beta`, `margin` and $\gamma$. It shows how much of any gain comes from retuning and not from the new rule. It is not a candidate.
5. **Reported on both splits:** Log-Loss, Brier, pick accuracy and ECE overall and on the Section 10.2.2 slices; the margin error $|m - E(z)|$; a paired bootstrap interval for the Log-Loss difference from A, resampled by match and by match day; the share of matches with $k > 1$ and the metrics on them; and the share of wins after which the winner's shown rating fell.

> [!WARNING]
> The `2025–2026` test set already influenced the settings of v2.0.0 ([`TUNING_REPORT.md`](TUNING_REPORT.md), Section 2). Test results are therefore slightly optimistic for the baseline, which makes it a little harder for a new rule to pass.

### 11.5 Pass Marks

1. Log-Loss at least **0.002** better than production v2.0.0 on **both** validation and test.
2. Overall ECE no worse than production v2.0.0 on **either** split, as in Section 10.2.3.
3. In the year-long club simulation, run with the chosen settings, the always-losing daughter and both players of an even split stay within **50 points** of their true level. This simulation was already seen while the rules were being designed, so it is a requirement and not an independent test.

### 11.6 Decision: A Win May Lower a Rating

The policy so far was that winning a match never lowers a player's shown rating (`limit_sigma`, and the ordinal monotonicity in Section 3.3). Rules B, C and D break this by design: a favorite who wins by less than expected loses rating.

**Decided by the maintainer on 2027-01-01: a win may lower a rating.** This removes the objection to these rules. It does not adopt one, and Section 3.3 still describes production until a rule is released.

### 11.7 Release Plan

| Outcome | Release |
|---|---|
| A rule passes and is adopted for all ladders | `3.0.0` |
| A rule passes and is adopted for the Club ladder only | Minor release |
| No rule passes | No rating change; the results stay in the docs |

### 11.8 Round 2 Plan: Rule C With Slower `σ` Shrinkage

Committed before any round 2 result was computed.

**Why a second round.** Round 1's rule C passed the real-match marks ([`MILESTONE_4_EXPERIMENT.md`](MILESTONE_4_EXPERIMENT.md)) but not the club simulation. The always-losing daughter was shown 32 points too low with daily games, 77 with weekly and 135 with monthly games, against a limit of 50. Two newcomers who first played only each other stayed about 110 points below their true level after 20 games against others. The suspected cause is that `σ` shrinks too fast. That is a hypothesis, not a finding.

> [!WARNING]
> **Neither check is independent any more.** Round 1 already scored rule C on the test split, and the simulation results above shaped this round. Only matches played after this study can give a clean check.

**What is tuned**, on validation only, for rule C with the margin `σ` variant:

1. **Per-match `tau`:** before each match, after the inactivity growth, $\sigma_i^2 \leftarrow \min(\sigma_0^2,\; \sigma_i^2 + \tau^2)$. The cap at the starting `σ` matches the inactivity rule. Grid: 0, 0.1, 0.2, 0.3, 0.5, 0.8, extended or refined if the best value is at the edge or in between. With `tau = 0` and round 1's settings, the result must equal round 1's exactly.
2. **Curve slope `b` and step `λ`**, separately for singles and doubles, widened until the best value is inside the range. `beta` stays at 5.
3. **Inactivity growth:** the yearly rate and the grace period, shared by both disciplines.
4. **`γ`**, fitted separately for singles and doubles.
5. **`V`**, refitted from each candidate's own ratings until it stops changing. `a` stays at round 1's fitted values.

**What is fixed, and why.** `beta`, the starting `σ`, `a` and `b` all set the same thing: how large a gap in `μ` is compared with the starting uncertainty. Multiplying the starting `σ`, `beta`, `tau`, the yearly growth and every distance from the starting `μ` by the same factor leaves every prediction unchanged (a unit test confirms this). So only `b` is tuned. A larger `b` has the same effect as a larger starting `σ`.

> [!NOTE]
> **Changed during the validation sweeps, before any round 2 test scoring.** The first plan tuned `beta` and refitted `a` and `b` from each candidate's own ratings three times. That does not work. The refits had not settled after three, and when they ran on, the scale of `μ` kept shrinking, with `γ` at its limit or `a` above 1, which no real margin can reach. Tuning `b` directly gives a smooth Log-Loss with a best value inside the range. `E` is now `a·tanh(b·z)` and `V` a constant `v0`, the best and simplest of the six shapes tried.

**Points.** A larger `b` gives smaller `μ` gaps, so 20 points per `μ` no longer means what it does today. Each config therefore comes with its own points per `μ`, for singles and doubles, chosen so that a gap in points means the same win probability as under `production_v2_0_0()` at the median uncertainty of validation matches. Simulation errors must be converted with it before they are compared with the 50-point mark.

**Extra variant: repeat-weighted `σ`.** Matches between the same two players show the difference between them, not how either compares with everyone else. A model that treats players as independent still shrinks both `σ` after each one. This variant applies only the share $w = 1/k$ of the `σ²` reduction at the pair's $k$-th match in 365 days: $\sigma'^2 = \sigma^2 + w(\sigma_{new}^2 - \sigma^2)$. `μ` updates are unchanged. Few pairs repeat in the USAB data, so validation can show whether it does harm but hardly whether it helps.

**Selection.** For each `tau`, the config with the lowest validation Log-Loss among those with validation ECE no worse than production's. The pick is the `tau` with the lowest validation Log-Loss. The repeat-weighted variant is run for `tau = 0` and for the pick, with all other settings unchanged and only the curves and `γ` refitted.

**Use of test.** The list of selected configs, with all constants, is committed first. Each is then scored on test once. All are reported, and none of the test results is used to choose.

**Pass marks** are those of Section 11.5, unchanged.

### 11.9 Round 3 Plan: The Blend, and Three Locked Versions

Committed before any round 3 result was computed.

**Why a third round.** Round 2's best configs on validation failed on test, because wrong ratings could not recover. In the club simulation the best version was round 1's rule C plus a per-match `tau` of about 1.0. That has never been run on real matches.

> [!IMPORTANT]
> **The 2025–2026 split is retired.** It will not be used again to choose or judge a rule, and the blend is not scored on it. Only matches played after the lock date can judge the three versions (below).

**The blend** is round 1's rule C with:

- `beta = 5`, `E(z) = a (2Φ(bz) − 1)`, `V(z) = v0 + v1 z²`, the margin `σ` variant, and the inactivity settings of v2.0.0.
- Round 1's `a` and `b` for singles and doubles **held fixed**, so the rating scale cannot run away as in round 2.
- $\sigma_i^2 \leftarrow \min(\sigma_0^2,\; \sigma_i^2 + \tau^2)$ before each match.

**Tuned on validation (2021–2024) only:**

- `tau`: 0, 0.3, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0.
- `λ`: 0.5 to 2.5 in steps of 0.1, extended if the best value is at the edge. One value for both disciplines, or one each if that improves validation Log-Loss by at least 0.0005.
- `γ`, separately for singles and doubles.
- `v0` and `v1`, refitted from the blend's own ratings until they stop changing.

Round 1's own config, run through the same code with `tau = 0`, must give round 1's result.

**Choice rule.** For each `tau`, take the `λ` with the best validation Log-Loss. Then:

1. **Marks:** keep configs at least 0.002 better than v2.0.0, with ECE no worse.
2. **Overconfidence:** among matches where the favorite was given more than 99%, count the upsets. Drop the config if there are more than its own predictions imply, beyond chance: $\text{upsets} > \sum p + 1.645 \sqrt{\sum p(1-p)}$, where $p$ is the underdog's chance.
3. **Getting worse over time:** drop the config if its gain over v2.0.0 in 2023–2024 is more than 0.002 below its gain in 2021–2022.
4. **`tau` of at least 0.5.**
5. Find the best validation Log-Loss among what is left. **Choose the largest `tau` within 0.001 of it.**

If step 2 leaves nothing, replace it by: drop the config if its ratio of upsets to expected upsets is higher than v2.0.0's.

Step 2 allows for chance because a strict comparison would reject about half of all perfectly calibrated configs. Step 5 leans towards a larger `tau` because recovery from a wrong rating is what validation was shown to miss, and 0.001 is half of the smallest difference that counts as an improvement.

**Reported, but not used to choose:** how fast a wrong rating recovers. Some established players' `μ` is shifted down by 10 at the start of 2021, and the share of the shift left after 10 and 20 more matches is measured.

> [!NOTE]
> **Changed while running.** The stored matches start in 2021, so no player is established by then. The shift was made at the start of 2023 instead, and its size was 200 of today's points for every rule, because rounds 1 and 2 use different `μ` scales.

### 11.10 Judging the Locked Versions

Locked on 2027-01-01 in `crates/cli/src/milestone4_locked.json`: today's rule (v2.0.0), and three candidates, with every constant.

- **Checksum (SHA-256):** `de656d10c7763ab093d01d5c4f3f497705828dc88521a91a92d9e3f6c4993ab7`, also in `milestone4_locked.sha256` beside the file. Check it with `sha256sum -c milestone4_locked.sha256`.
- A unit test fails if the file or the rating code changes what the four rules predict.

**Which matches count.** Rated USAB matches played **after 2027-01-01**, where everyone has at least 5 earlier ones. The cutoff is the lock date, because the newest match in the database (2026-12-20) is older. All history is replayed in date order first. An older match that arrives late is therefore used for the ratings of all four rules, but is never scored.

**One look, at 5,000 scored matches.** The command prints only the count until then. It judges the first 5,000, to the end of that match day, so waiting longer does not change which matches count. The first run that shows scores is the result: save its output. A later sync could still add or correct matches inside the window.

> [!NOTE]
> **Changed from 10,000 to 5,000 on 2027-01-01,** by the maintainer, to shorten the wait. No match after the cutoff existed in the database yet, so none had been scored. The locked rules did not change, only the target and therefore the checksum.

**How long that takes.** Validation had about 585 scored matches a month, which makes 9 months. 2025 and 2026 had about 1,000 a month, which makes 5. So roughly 5 to 9 months, instead of 10 to 17.

**What the smaller test can show.** From the spread of paired differences on validation, with whole match days resampled, the chance that the first mark below shows a true gain over today's rule:

| True gain | The blend | Round 1's rule C | Round 2's `tau = 0.8` |
|---:|---:|---:|---:|
| 0.02 | 90% | 96% | 55% |
| 0.03 | over 99% | over 99% | 92% |
| 0.04 | over 99% | over 99% | over 99% |

The chance of passing is lower than that, because the other marks also have to hold. A separate estimate, from the session that runs the club simulation, puts it at about 77% for round 2's version and 99% for round 1's rule C at a true gain of 0.04. That estimate was not checked here.

A difference of 0.01 between round 2's version and the blend would show only about half the time (80% at 10,000), so ties are more likely. The blend and round 1 differ by only 0.003 on validation, so they will probably tie.

**Marks.** A candidate passes if all of these hold on the new matches:

1. **Primary:** mean paired Log-Loss gain over today's rule of at least 0.002, with the lower end of its interval above 0. The interval resamples whole match days and is widened (98.4% instead of 95%) because three candidates share one test.
2. Overall ECE no worse than today's rule **on the same new matches**, not the published values. With few matches even a perfectly calibrated rule measures an ECE well above 0, so a fixed cutoff would be unfair.
3. Among favorites given more than 99%, no more upsets than chance explains, or a ratio of upsets to expected upsets no higher than today's rule.

**Picking the winner.** The passing candidate with the lowest Log-Loss, unless another passing one is not clearly worse (the 95% interval of their paired difference includes 0). Among such ties the order is: the blend, round 1's rule C, round 2's `tau = 0.8`. The first two keep a points scale close to today's, and the blend corrects wrong ratings faster than round 1. If none passes, today's rule stays.

Passing here is necessary but not enough. The winner also has to meet the club simulation mark (Section 11.5).

```bash
# After syncing new matches. Reads the database, writes nothing.
badminton-openskill judge-locked-rules
badminton-openskill judge-locked-rules --check   # code and data still give the locked 2021-2024 results
```

**Club simulation of the blend.** Run with the locked constants in the session that does the simulations, and recorded here as reported:

- It passes the 50-point mark in every case. The always-losing daughter is 4 to 32 points low, and an even split stays within 7.
- It corrects an error of 400 or 800 points in a median of 12 to 19 games.
- It lowers the father's rating after 44% to 48% of his wins, typically by 10 to 28 points.
- If the blend is adopted, `μ − 3σ` would show everyone about 180 to 240 points lower than their level. The shown rating would need a change first, for example subtracting only the part of `σ` above its steady level of about 3.
