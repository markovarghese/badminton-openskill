# `badminton-openskill` — Technical Specification & Milestone 1 (`v0.1.0`) Plan

> [!NOTE]
> This specification was finalized through a structured design interview and live inspection of `https://www.16feathers.org` and `https://openskill.philihp.com` (v5.2.0). It is ready to hand directly to `/goal` for Milestone 1 (`v0.1.0`) implementation.

---

## 1. Goals & Architectural Overview

Build a Rust web application (`https://github.com/markovarghese/badminton-openskill`, local workspace `C:\Users\marko\source\repos\badminton-openskill`) that computes and displays **OpenSkill** ratings for badminton players, complementing **`16feathers.org`** (linking back to `https://www.16feathers.org/#player/<usab_id>` for USAB player profiles instead of duplicating bios/medals).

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
├── docker-compose.yml          # Local MSSQL 2022 Developer container + optional app service
├── .env.example                # Local env template (MSSQL_CONNECTION_STRING, etc.)
├── crates/
│   ├── domain/                 # Canonical types, score parser, match fingerprinting, CSV schemas & validator
│   ├── ratings/                # Pure-Rust, zero-IO OpenSkill v5.2.0 engine + deterministic replay
│   ├── db/                     # mssql-tds client, Azure SQL wake-up retry, embedded T-SQL migrations, repos
│   ├── sync/                   # 16feathers.org polite HTTP client, W/L diff sync, rolling sweep, CSV reconciler
│   ├── server/                 # Axum router, in-memory RankingsCache, JSON API, SPA static serving, daily sync task
│   └── cli/                    # Unified binary entrypoint: serve | migrate | validate-csv | import-csv | sync | recompute | evaluate
├── frontend/                   # Svelte 5 + Vite + TypeScript SPA
├── data/                       # Repo-managed CSVs (checked by CI)
│   ├── club_players.csv
│   ├── club_matches.csv
│   └── match_overrides.csv
├── migrations/                 # Versioned T-SQL scripts embedded via include_str!
│   └── 0001_initial_schema.sql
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
  - Stored with `usab_id = NULL`, `country = <ISO3>`, `is_international = 1`, deterministically keyed by `(normalized_name, country)` (treated as non-USAB/club-style players with no `16feathers.org` USAB profile link).
  - Initialized with an **experienced-player prior** (configurable, default `mu = 32.0, sigma = 6.0` — instead of newcomer `mu = 25.0, sigma = 8.333`) so USAB juniors get fair rating credit when competing against PanAm international rosters.

### 3.3 Exact OpenSkill v5.2.0 Parameters & Score Margin Formula
- **Model**: **Plackett-Luce** (`openskill.js` v5.2.0 default).
- **Hyperparameters**:
  - `mu = 25.0` (newcomer default; international prior `mu = 32.0, sigma = 6.0`)
  - `sigma = 25.0 / 3.0` (`8.333333333333334`)
  - `beta = 25.0 / 6.0` (`4.166666666666667`)
  - `tau = 25.0 / 300.0` (`0.08333333333333333`) — applied unconditionally before each rated match (`sigma_pre = sqrt(sigma^2 + tau^2)`)
  - `kappa = 0.0001` — per-match `sigma` shrink floor
  - `limit_sigma = true` — clamps `sigma_final = min(sigma_old, sigma_new)` so winning a match never lowers a player's `ordinal` on leaderboards
  - `pairwise_margin = false` — uses `openskill.js` v5.2.0 default margin amplification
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
    3. Pass OpenSkill `score = [10.0, 10.0 - 10.0 * avg_margin]` with configurable `margin = 2.5` (so `diff = 10.0 * avg_margin`):
       - Wins up to ~25% point margin (e.g., `21–16`) have `diff <= 2.5` $\rightarrow$ standard `1.0x` update.
       - Dominant wins (`diff > 2.5`, e.g., `21–10` or `21–5`) amplify $\mu$ deltas by OpenSkill's `1 + ln(1 + diff - margin)` while keeping $\sigma$ unaffected.
- **Display Ordinal**:
  $$\text{ordinal} = \text{target} + \alpha \times (\mu - z \times \sigma) = 1500.0 + 20.0 \times (\mu - 3.0 \times \sigma)$$
  - Newcomer starts at `1500.0`; settled `mu = 25` sits near `2000`. Raw `mu` and `sigma` are displayed in player detail views and API responses.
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
All non-`16feathers.org` data lives in `data/` in Git:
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

### Core Tables (`0001_initial_schema.sql`)
- `players` (`player_id`, `usab_id`, `club_player_key`, `name`, `gender`, `clubs_json`, `states_json`, `est_birth_year`, `country`, `is_international`, `is_inactive`, `is_alumni`, `last_synced_at`)
- `tournaments` (`tournament_id`, `source`, `name`, `tournament_type`, `start_date`, `end_date`, `region`, `city`, `state`, `wl_checksum_sha256`, `last_synced_at`)
- `matches` (`match_id`, `source` [`usab`|`club`], `match_fingerprint`, `external_key`, `tournament_id`, `club_event`, `played_date`, `discipline` [`singles`|`doubles`], `category`, `age_group`, `round_name`, `round_order`, `team_a_p1`, `team_a_p2`, `team_b_p1`, `team_b_p2`, `winner_side` [`A`|`B`], `raw_score`, `status` [`completed`|`retired`|`walkover`|`nullified`], `duration_minutes`, `updated_at`)
- `match_overrides` (`override_id`, `target_source`, `target_key`, `action`, `new_winner`, `new_scores`, `reason`)
- `match_audit_log` (`audit_id`, `match_id`, `changed_at`, `change_type`, `old_payload_json`, `new_payload_json`)
- `player_ratings` (`rating_set` [`usab`|`club`], `discipline` [`singles`|`doubles`], `player_id`, `mu`, `sigma`, `ordinal`, `matches_played`, `wins`, `losses`, `last_match_date`, `last_delta_ordinal`, `is_provisional`, `rank_overall`)
- `rating_history` (`rating_set`, `discipline`, `player_id`, `match_id`, `played_date`, `mu_after`, `sigma_after`, `ordinal_after`, `delta_ordinal`)
- `sync_state` (`id`, `feathers_db_mtime`, `csv_bundle_hash`, `last_sync_started_at`, `last_sync_completed_at`, `last_recompute_duration_ms`, `rolling_cursor_player_id`)

---

## 6. Web Server (`Axum`) & Frontend (`Svelte / TypeScript`)

### 6.1 Read-Only JSON API (Served 100% From `Arc<RankingsCache>`)
- `GET /api/health` — `{ status, app_version, git_sha, cache_loaded, players_count, matches_count, last_sync_at }`
- `GET /api/meta` — OpenSkill parameters, available filter facets (clubs, states, age groups), `16feathers.org` `db_mtime`, CSV hash, SemVer version.
- `GET /api/rankings` — Query params: `set` (`usab`|`club`), `discipline` (`singles`|`doubles`), `gender` (`all`|`M`|`F`), `age_group` (`all`|`U11`..`U19`|`open`), `club`, `state`, `include_provisional` (`bool`), `include_international` (`bool`), `q` (name or USAB ID search), `page`, `page_size`.
- `GET /api/players/usab/:usab_id`, `GET /api/players/club/:club_key`, `GET /api/players/intl/:country/:slug` (plus backward-compatible `GET /api/players/:id`) — Player summary, stable `player_key`/`player_url`, `16feathers_url` (when `usab_id` present), USAB & Club Singles/Doubles ratings (`ordinal`, `mu`, `sigma`, `rank_overall`, `ladder_total`, `wins`, `losses`, `provisional`), full rating history series, and match history with per-match `delta_ordinal` and status badges.
- `GET /api/players/search?q=...&set=...&discipline=...` — Fast typeahead search for the Matchup Predictor.
- `POST /api/predict` — Body: `{ set, discipline, team_a: [player_id, ...], team_b: [player_id, ...] }` $\rightarrow$ returns `{ team_a_win_prob, team_b_win_prob, draw_quality, team_a_players, team_b_players, rating_stakes, h2h_exact_a_wins, h2h_exact_b_wins, direct_matches, common_opponents, team_a_history, team_b_history }`.

### 6.2 Svelte 5 + TypeScript SPA (4 Pages)
1. **Leaderboard (`/`)**: Plain-English scale cue (**higher is stronger**, starts at 1500, typical range ~900–2850) with collapsible **"How to read these ratings"** guide, `USAB` vs `Club (Combined)` and `Singles` vs `Doubles` toggles, full filter bar (gender, age group, club, state, provisional, international), live search, paginated table showing Rank, Player (internal link carrying the active `?ladder=` param + external `16feathers.org ↗` icon when `usab_id` exists), `Rating ↑`, `Skill (μ ± σ)`, `W–L`, and `Last Δ` (with accessible `?` tooltips on rating headers and `Prov` badges). All non-default filters/toggles/search/page sync to URL query parameters via `history.replaceState` for shareable links without polluting browser Back history.
2. **Player Rating Detail (`/players/usab/:usab_id`, `/players/club/:club_key`, `/players/intl/:country/:slug`)**: Permanent, wipe-proof natural-key URLs (with automatic canonicalization from legacy numeric `/players/:id`), side-by-side clickable USAB & Club Singles/Doubles cards showing Rating (`Higher ↑` cue), `Skill μ ± σ` with `?` tooltip, and `Rank #X / Total` (plus `Top X%` when in the top half), **"Compare Head-to-Head →"** button (pre-filling `/predict`) and prominent **"View full USAB profile on 16feathers.org ↗"** link (no duplicated USAB bio/medals), interactive **Rating History Chart** (SVG timeline with `Higher = stronger ↑` cue), and **Match History & Rating Delta Table** (`USAB Δ` / `Club Δ` with `?` tooltips, scores, partner/opponents with one-click `H2H` links, `Walkover`/`Nullified`/`Retired` badges) scoped by default to the currently selected ladder (calling out total vs. rated counts when unrated `Walkover`/`Nullified` matches are present), with an **All Matches** toggle to view all disciplines and sources together. Active `?ladder=` and `?matches=all` selections sync to URL query parameters via `history.replaceState`.
3. **Head-to-Head & Matchup Predictor (`/predict`)**: Interactive 1v1 (Singles) and 2v2 (Doubles) builder with typeahead player selection and side-swap, displaying live win probability bar, Match Competitiveness indicator (with `?` tooltip), **Projected Rating Stakes** (close vs. dominant win/loss ranges), WTN-inspired **Mirrored Stat Comparison** (rating, confidence derived from `σ`, ladder rank, overall record, direct H2H tally, common-opponents record), **Dual-Line Rating History Comparison** (1v1 shared calendar-date SVG chart with timeframe filter and vertical `H2H` meeting markers), **Direct Head-to-Head Match History** (exact pair-vs-pair + any-partner toggle in Doubles), and **Competitors in Common** (grouped W–L / Win % table with `All time / Past year / Past 6 mos` filter, `TOTAL` summary row, and expandable rows showing exact side-by-side match scores, dates, and rating deltas). Active `?set=`, `?discipline=`, `?a=`, and `?b=` stable natural player keys (e.g. `usab:539259`) sync to URL query parameters via `history.replaceState` and hydrate directly on shared link load.
4. **Methodology & Status (`/about`)**: Opens with a jargon-free **"Quick Guide for Players & Parents"** (higher is stronger vs. USTA WTN, 1500 baseline & ~900–2850 range, `μ ± σ` & `Prov`, cross-age & margin rules), followed by OpenSkill v5.2.0 Plackett-Luce math, normalized score-margin weighting, `limitSigma`, international experienced prior, full **OpenSkill** attribution (`openskill.philihp.com`, `philihp/openskill.js`, Weng & Lin JMLR 2011) and `16feathers.org` attribution, sync freshness, and app SemVer + commit SHA.

---

## 7. Hosting, CI/CD & SemVer Release Workflow

- **Azure Subscription**: `c00841b0-b03a-4065-a199-634f21d29d6b`.
- **Hosting**: **Azure Container Apps** (Consumption plan, `minReplicas = 1`, `maxReplicas = 1`, `0.25 vCPU / 0.5 GiB`, HTTPS ingress on port `8080`, health probe `/api/health`) — live at `https://badminton-openskill.wonderfulpond-0f89c2b8.centralus.azurecontainerapps.io`.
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
   - `.github/workflows/ci.yml`, `release-please.yml`, `deploy.yml`, `infra/main.bicep`, and `infra/AZURE_SETUP.md` are complete, lint-clean (valid YAML/Bicep), and reference subscription `c00841b0-b03a-4065-a199-634f21d29d6b` and GHCR `ghcr.io/markovarghese/badminton-openskill`.

---

## 9. Milestone 2 Roadmap (Post-v0.1.0)

- **Calibrated Expected Set Breakdown & Score Band on `/predict`**: Once the full ~77k-match `16feathers.org` backfill is loaded, fit an empirical calibration curve mapping pre-match OpenSkill `predictWin` / standardized rating gap $z$ to best-of-3 set probabilities (`2–0`, `2–1`, `1–2`, `0–2`) and expected per-game score ranges (e.g., `~21–15 ± 3` for 21-pt games and 15-pt equivalent).
- **Parameter Tuning Report**: Run `cli evaluate` on 2021–2024 (validation) and 2025–2026 (held-out test) real `16feathers.org` history to compare pure W/L vs. score-margin, `limitSigma`, `tau`/`beta`, international PanAm prior, and USAB points baseline.
