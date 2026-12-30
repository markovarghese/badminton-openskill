# badminton-openskill

[OpenSkill v5.2.0](https://openskill.philihp.com) (Plackett-Luce, based on [philihp/openskill.js](https://github.com/philihp/openskill.js) and [Weng & Lin, JMLR 2011](https://jmlr.org/papers/v12/weng11a.html)) badminton rating system for USAB tournaments (politely synced from [16feathers.org](https://www.16feathers.org)) and repo-managed club play.

- **Live App**: [https://badminton-openskill.wonderfulpond-0f89c2b8.centralus.azurecontainerapps.io](https://badminton-openskill.wonderfulpond-0f89c2b8.centralus.azurecontainerapps.io)
- **Specification**: [docs/SPEC.md](docs/SPEC.md)
- **Azure Deployment Guide**: [infra/AZURE_SETUP.md](infra/AZURE_SETUP.md)

## Architecture Highlights

- **Pure-Rust OpenSkill v5.2.0 Engine (`crates/ratings`)**: Plackett-Luce with normalized score-margin amplification, `limitSigma = true`, international experienced prior, `predictWin` / `predictDraw`, `<1s` deterministic full replay, and prequential walk-forward accuracy evaluator (`cli evaluate`).
- **Zero-DB Web Traffic (`crates/server`)**: Axum JSON API + Svelte 5 SPA reads 100% from an in-memory `Arc<RankingsCache>`. Short-lived `mssql-tds` connections (`crates/db`) open only on startup and when upstream data changes, allowing Azure SQL Free Serverless to auto-pause.
- **Head-to-Head & Matchup Predictor (`/predict`)**: Interactive 1v1 and 2v2 win probability, match competitiveness, projected rating stakes, mirrored stat comparison, dual-line rating history chart with H2H markers, direct match history, and Competitors in Common with expandable match scores.
- **Git-Managed Club Data (`data/*.csv`)**: `club_players.csv`, `club_matches.csv`, and `match_overrides.csv` are validated in CI (`cli validate-csv`) and reconciled automatically by SHA-256 hash.

## Local Development Quickstart

Run everything in Docker (SQL Server 2022 + web app on `http://localhost:8080`):

```bash
docker compose --profile app up -d --build
```

Or run the Rust backend and Svelte SPA locally against the Docker MSSQL container:

```bash
# 1. Start local SQL Server 2022 Developer container
docker compose up -d mssql

# 2. Copy env template
cp .env.example .env

# 3. Run migrations, import sample club CSVs, and polite smoke sync (10 players)
cargo run --bin badminton-openskill -- migrate
cargo run --bin badminton-openskill -- import-csv --data-dir ./data
cargo run --bin badminton-openskill -- sync --limit-players 10

# 4. Build Svelte 5 SPA
cd frontend && npm ci && npm run check && npm run build && cd ..

# 5. Start web server on http://localhost:8080
cargo run --bin badminton-openskill -- serve
```

## CLI Subcommands

| Command | Description |
|---|---|
| `serve` | Start read-only Axum server + SPA from in-memory `RankingsCache` |
| `migrate` | Apply embedded T-SQL schema migrations idempotently |
| `validate-csv` | Validate `data/*.csv` schemas, keys, dates, and scores |
| `import-csv` | Reconcile `data/*.csv` into MSSQL and recompute ratings |
| `sync` | Politely sync `16feathers.org` tournaments & player matches |
| `recompute` | Deterministically replay all matches across all 4 ladders |
| `evaluate` | Run zero-leakage walk-forward accuracy & calibration metrics |

## CI/CD & Releases

- **Continuous Integration (`.github/workflows/ci.yml`)**: Runs on every push to `main` and pull request — Svelte typecheck & Vite build, `cargo fmt --check`, `cargo clippy -- -D warnings`, Rust unit & API tests, `data/*.csv` validation (`validate-csv`), and Docker image build verification.
- **Automated SemVer Releases & Deploys (`.github/workflows/release-please.yml` → `.github/workflows/deploy.yml`)**:
  1. Push Conventional Commits (`feat:`, `fix:`, etc.) to `main`.
  2. `release-please.yml` maintains a Release PR bumping `Cargo.toml`, `frontend/package.json`, and `CHANGELOG.md`.
  3. Merging the Release PR creates tag `vX.Y.Z` + a GitHub Release, then automatically invokes `deploy.yml` via `workflow_call` to build/push `ghcr.io/markovarghese/badminton-openskill:X.Y.Z` and update the Azure Container App via passwordless Entra ID OIDC.
- **Manual Redeploy / Rollback**: Trigger `deploy.yml` directly via `workflow_dispatch` from the GitHub Actions UI or CLI:
  ```bash
  gh workflow run deploy.yml --ref main -f version=0.2.0
  ```
