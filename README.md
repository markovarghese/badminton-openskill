# badminton-openskill

[OpenSkill v5.2.0](https://openskill.philihp.com) (Plackett-Luce, based on [philihp/openskill.js](https://github.com/philihp/openskill.js) and [Weng & Lin, JMLR 2011](https://jmlr.org/papers/v12/weng11a.html)) badminton rating system for USAB tournaments (politely synced from [16feathers.org](https://www.16feathers.org)) and repo-managed club play.

- **Live App**: [https://shuttleskill.org](https://shuttleskill.org)
- **Specification**: [docs/SPEC.md](docs/SPEC.md)
- **Club Players, Matches & Overrides Guide**: [docs/CLUB_DATA.md](docs/CLUB_DATA.md)
- **Model Tuning & Calibration Report**: [docs/TUNING_REPORT.md](docs/TUNING_REPORT.md)
- **Azure Deployment Guide**: [infra/AZURE_SETUP.md](infra/AZURE_SETUP.md)
- **Security Policy**: [SECURITY.md](SECURITY.md)
- **License**: [MIT](LICENSE)

## Architecture Highlights

- **Tuned Pure-Rust OpenSkill v5.2.0 Engine (`crates/ratings`)**: Plackett-Luce with normalized score-margin amplification (`margin = 2.5`), empirically tuned dynamics/spread (`beta = 9.0`, `tau = 0.50`, `limitSigma = true`), `predictWin` / `predictDraw`, calibrated Best-of-3 set breakdown & score-band projections (`15-pt` and `21-pt`), `<1s` deterministic full replay with automatic config-hash recomputation, and prequential walk-forward tuning/calibration tools (`cli evaluate`, `cli tune`, `cli calibrate`).
- **Zero-DB Web Traffic (`crates/server`)**: Axum JSON API + Svelte 5 SPA reads 100% from an in-memory `Arc<RankingsCache>`. Short-lived `mssql-tds` connections (`crates/db`) open only on startup and when upstream data changes, allowing Azure SQL Free Serverless to auto-pause.
- **Head-to-Head & Matchup Predictor (`/predict`)**: Interactive 1v1 and 2v2 win probability, calibrated Expected Match Projection (`15-pt` default / `21-pt` toggle with 4-way set breakdown and IQR game score band), match competitiveness, projected rating stakes, mirrored stat comparison, dual-line rating history chart with H2H markers, direct match history, and Competitors in Common with expandable match scores.
- **Git-Managed Club Data (`data/*.csv`)**: `club_players.csv`, `club_matches.csv`, and `match_overrides.csv` are validated in CI (`cli validate-csv`) and reconciled automatically by SHA-256 hash.

## Local Development Quickstart

Run everything in Docker (SQL Server 2025 + web app on `http://localhost:8080`):

```bash
docker compose --profile app up -d --build
```

Or run the Rust backend and Svelte SPA locally against the Docker MSSQL container:

```bash
# 1. Start local SQL Server 2025 Developer container
docker compose up -d mssql

# 2. Copy env template
cp .env.example .env

# 3. Run migrations, import club CSVs (if populated), and polite smoke sync (10 players)
#    Please keep --limit-players small during local development to respect 16feathers.org bandwidth.
cargo run --bin badminton-openskill -- migrate
cargo run --bin badminton-openskill -- import-csv --data-dir ./data
cargo run --bin badminton-openskill -- sync --limit-players 10

# 4. Build Svelte 5 SPA
cd frontend && npm ci && npm run check && npm run build && cd ..

# 5. Start web server on http://localhost:8080
cargo run --bin badminton-openskill -- serve
```

## Managing Club Players, Matches & Overrides

All club players (`data/club_players.csv`), club matches (`data/club_matches.csv`), and score overrides/nullifications (`data/match_overrides.csv`) are managed in Git:

1. Add club-only players in `data/club_players.csv` (or reference existing USAB players directly via `usab:<id>` in `data/club_matches.csv`).
2. Add singles/doubles club matches in `data/club_matches.csv` and any USAB/club score fixes in `data/match_overrides.csv`.
3. Validate locally before pushing:
   ```bash
   cargo run --bin badminton-openskill -- validate-csv --data-dir ./data
   ```
4. On merge/deploy, CI validates the CSV bundle and the server automatically reconciles any hash changes on startup and recomputes ratings.

See **[docs/CLUB_DATA.md](docs/CLUB_DATA.md)** for full column schemas, player linking/merging, score normalization rules, and examples.

## CLI Subcommands

| Command | Description |
|---|---|
| `serve` | Start read-only Axum server + SPA from in-memory `RankingsCache` |
| `migrate` | Apply embedded T-SQL schema migrations idempotently |
| `validate-csv` | Validate `data/*.csv` schemas, keys, dates, and scores |
| `import-csv` | Reconcile `data/*.csv` into MSSQL and recompute ratings |
| `sync` | Politely sync `16feathers.org` tournaments & player matches |
| `recompute` | Deterministically replay all matches across all 4 ladders |
| `evaluate` | Run zero-leakage walk-forward accuracy & calibration metrics (`--sweep` for full grid) |
| `tune` | Run Milestone 2 hyperparameter tuning sweep (Elo + OpenSkill grid + decision check) |
| `calibrate` | Fit & validate `{Singles, Doubles} × {15-pt, 21-pt}` Best-of-3 score calibration curves |

## CI/CD & Releases

- **Continuous Integration (`.github/workflows/ci.yml`)**: Runs on every push to `main` and pull request — Svelte typecheck & Vite build, `cargo fmt --check`, `cargo clippy -- -D warnings`, Rust unit & API tests, `data/*.csv` validation (`validate-csv`), and Docker image build verification.
- **Automated SemVer Releases & Deploys (`.github/workflows/release-please.yml` → `.github/workflows/deploy.yml`)**:
  1. Push Conventional Commits (`feat:`, `fix:`, etc.) to `main`.
  2. `release-please.yml` maintains a Release PR bumping `Cargo.toml`, `frontend/package.json`, and `CHANGELOG.md`.
  3. Merging the Release PR creates tag `vX.Y.Z` + a GitHub Release, then automatically invokes `deploy.yml` via `workflow_call` to build/push `ghcr.io/markovarghese/badminton-openskill:X.Y.Z` and update the Azure Container App via passwordless Entra ID OIDC.
- **Manual Redeploy / Rollback**: Trigger `deploy.yml` directly via `workflow_dispatch` from the GitHub Actions UI or CLI:
  ```bash
  gh workflow run deploy.yml --ref main -f version=1.0.0
  ```

## License & Data Notice

- **Source Code**: Released under the [MIT License](LICENSE). Built on the MIT-licensed [OpenSkill](https://openskill.philihp.com) algorithm ([philihp/openskill.js](https://github.com/philihp/openskill.js); Weng & Lin, JMLR 2011).
- **Upstream Tournament Data**: USAB tournament records belong to their respective sources ([16feathers.org](https://www.16feathers.org) / USA Badminton) and are not covered by this repository's MIT code license. If you self-host or develop locally, please respect `16feathers.org`'s bandwidth (use `--limit-players 10` for development and keep polite rate limiting enabled).
