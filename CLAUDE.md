# ShuttleSkill (`badminton-openskill`) — Claude Code Guide

Rust (Axum + `mssql-tds`) + Svelte 5 (Vite + TypeScript) web app computing OpenSkill Plackett-Luce ratings for USAB tournaments (`16feathers.org`) and repo-managed club play. Full technical spec and Milestone plans live in `docs/SPEC.md` (Milestone 3 / `v2.0.0` is in Section 10).

## Local Environment & Toolchain Gotchas

- **Rust / Cargo is in WSL (Linux)**, not native Windows PowerShell:
  - Repo path in WSL: `/mnt/c/Users/marko/source/repos/badminton-openskill`
  - Cargo binary: `~/.cargo/bin/cargo`
  - **Speed tip**: Set `export CARGO_TARGET_DIR="$HOME/.cache/cargo-target/badminton-openskill"` in WSL so builds link on Linux ext4 instead of `/mnt/c` (cuts release link time from ~2m+ to ~15–30s).
- **Frontend `node_modules` currently uses Windows native bindings** (`@rolldown/binding-win32-x64-msvc`, `lightningcss-win32-x64-msvc`). Either run `npm` from Windows (`npm.cmd` in `frontend/`) OR run `npm ci` inside WSL before building from WSL.
- **Local SQL Server 2025** runs in Docker (`badminton-openskill-mssql` on `127.0.0.1:1433`, DB `badminton_openskill`). Local `.env` is configured for `dotenvy::dotenv()`, so CLI commands (`tune`, `calibrate`, `evaluate`, `recompute`, `serve`) connect automatically.

## Architecture & Key Files

- `crates/domain/`: Core types (`src/types.rs` — `OpenSkillConfig`, `Player::derived_age_group`), score parser (`src/score.rs`), canonical match fingerprinting & `round_to_order` (`src/fingerprint.rs`), CSV validator (`src/csv_data.rs`).
- `crates/ratings/`: Pure-Rust, zero-IO OpenSkill v5.2.0 Plackett-Luce engine (`src/openskill.rs`), deterministic chronological replay (`src/replay.rs`), prequential walk-forward evaluator & tuning sweep (`src/evaluate.rs`), Best-of-3 score calibration curves & `PRODUCTION_MODEL_VALIDATION` (`src/calibration.rs`).
- `crates/db/`: `mssql-tds` client/config (`src/config.rs`, `src/client.rs`), embedded T-SQL migrations (`migrations/`), repositories (`src/repo.rs`).
- `crates/sync/`: Polite `16feathers.org` client (`src/feathers_client.rs`), W/L diff sync (`src/sync_engine.rs`), CSV reconciler (`src/csv_reconcile.rs`), DB recompute (`src/recompute.rs`).
- `crates/server/`: In-memory `Arc<RankingsCache>` (`src/cache.rs`), read-only JSON API (`src/api.rs`), Axum router & daily sync task (`src/router.rs`).
- `crates/cli/`: Unified CLI binary (`src/main.rs`): `serve | migrate | validate-csv | import-csv | sync | recompute | evaluate | tune | calibrate`.
- `frontend/src/`: Svelte 5 SPA — `lib/api.ts`, `pages/{LeaderboardPage,PlayerDetailPage,PredictPage,AboutPage}.svelte`, `components/{RatingChart,DualRatingChart,InfoTip}.svelte`.

## Hard Architectural Invariants

1. **Zero DB reads on web traffic**: HTTP handlers must read 100% from in-memory `Arc<RankingsCache>`. DB connections open only on startup or sync/recompute so Azure SQL Serverless auto-pauses.
2. **Container memory budget**: Azure Container App runs at `0.25 vCPU / 0.5 GiB` (`minReplicas = 1`, `maxReplicas = 1`). Avoid duplicating large per-match/history maps in RAM.
3. **Deterministic replay**: Chronological sort order and match/player keys must never depend on SQL `IDENTITY` IDs.
4. **Backward-compatible model tests**: Preserve `OpenSkillConfig::stock_v5_2_0()` and `production_v1_0_0()` constructors and golden tests alongside any new `production_v2_0_0()` config.
5. **Config-hash auto-recompute**: Any new `OpenSkillConfig` field must be included in `config_hash_sha256()` so startup automatically recomputes ratings via `0002_openskill_config_hash.sql`.

## Exact CI & Verification Commands

Run these before committing (matches `.github/workflows/ci.yml`):

```bash
# Rust (in WSL)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --bin badminton-openskill -- validate-csv --data-dir ./data

# Tuning & Calibration (against local Docker MSSQL via .env)
cargo run --release --bin badminton-openskill -- tune
cargo run --release --bin badminton-openskill -- calibrate

# Frontend (in frontend/)
npm run check
npm run build
```

## Git & Release Rules

- Use **Conventional Commits** (`feat:`, `fix:`, `docs:`, `test:`, `chore:`) for `release-please`.
- **Never run `git push`**, never create tags/releases, and never run `az` deployment commands unless explicitly instructed.
- Keep `Cargo.lock` clean unless dependencies genuinely changed.
