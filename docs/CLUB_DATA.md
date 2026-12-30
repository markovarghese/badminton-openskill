# Managing Club Players, Matches & Score Overrides (`data/*.csv`)

Because `badminton-openskill` is a **100% read-only web server**, all non-`16feathers.org` data — local club players, club ladders/challenge matches, and manual score corrections or nullifications — is version-controlled in three CSV files under `data/`:

- [`data/club_players.csv`](../data/club_players.csv) — Club-only players and links to existing USAB IDs
- [`data/club_matches.csv`](../data/club_matches.csv) — Club singles and doubles matches (rated on the **Club (Combined)** ladders)
- [`data/match_overrides.csv`](../data/match_overrides.csv) — Score corrections, nullifications, or restorations for either USAB or club matches

> [!TIP]
> The **USAB Only** ladders (`usab_singles`, `usab_doubles`) include only `16feathers.org` USAB tournament matches (plus any `usab` rows in `match_overrides.csv`). The **+ Club Matches** ladders (`club_singles`, `club_doubles`) include **all USAB matches plus all `club_matches.csv` matches**, so USAB players and club-only players are rated on one shared scale. When `data/club_matches.csv` has 0 active matches, the UI automatically hides the `+ Club Matches` toggle and Club cards so visitors only see USAB ladders; adding your first club match reveals them automatically.

---

## Quick Workflow

1. Edit `data/club_players.csv`, `data/club_matches.csv`, and/or `data/match_overrides.csv` (keep the header row intact; use standard UTF-8 with LF line endings).
2. Validate locally before committing:
   ```bash
   cargo run --bin badminton-openskill -- validate-csv --data-dir ./data
   ```
3. *(Optional, local DB)* Import immediately into your local SQL Server container and recompute ratings:
   ```bash
   cargo run --bin badminton-openskill -- import-csv --data-dir ./data
   ```
4. Open a PR or push to `main`:
   - **GitHub Actions CI** automatically runs `validate-csv --data-dir ./data` and blocks malformed keys, dates, scores, or unknown references.
   - When the new image is deployed, the server hashes `data/*.csv` (normalized to LF) on startup and compares it to `sync_state.csv_bundle_hash`. If the hash changed, it **automatically reconciles the CSVs into SQL Server and recomputes all 4 ladders** before serving traffic.

---

## 1. Adding Club Players (`data/club_players.csv`)

Add a row to `data/club_players.csv` for any club player who does **not** yet have a USAB ID (or if you want to give an existing USAB player a friendly `club:<key>` alias).

> [!NOTE]
> Players who already exist in `16feathers.org` do **not** need a row in `club_players.csv` — you can reference them directly in `club_matches.csv` as `usab:<usab_id>` (e.g. `usab:1022354`).

### Columns

| Column | Required | Rules & Format |
|---|---|---|
| `club_player_key` | Yes | Unique URL-safe ID: `1–64` ASCII characters matching `[a-zA-Z0-9_-]` (e.g., `alex_chen`, `coach-kim`). Used in `club_matches.csv` as `club:<club_player_key>` and in player URLs as `/players/club/<club_player_key>`. |
| `name` | Yes | Full display name (`1–200` chars). Note: if linked to a synced USAB player, the official USAB display name is preserved. |
| `gender` | No | `M`, `F`, or blank. |
| `club` | No | Club name (e.g., `Northwest Badminton`, `1–128` chars) or blank. |
| `state` | No | Two-letter state/region code (e.g., `WA`, `CA`, `<= 32` chars) or blank. |
| `est_birth_year` | No | Four-digit birth year (`1900` through current year) used to derive junior age group (`U11`–`U19` / `open`), or blank. |
| `usab_id` | No | Numeric USAB member ID (`digits only`, `<= 32` chars) if this club player also has a USAB profile, or blank. Must be unique across `club_players.csv`. |

### Example

```csv
club_player_key,name,gender,club,state,est_birth_year,usab_id
alex_chen,Alex Chen,M,Northwest Badminton,WA,2011,
maya_patel,Maya Patel,F,Northwest Badminton,WA,2010,1022354
```

### Linking a Club-Only Player to a USAB ID Later

If a club-only player (`club:alex_chen`) later joins USAB and appears in `16feathers.org` (say as USAB ID `1099887`):

1. Keep the same `club_player_key` (`alex_chen`) and fill in `usab_id` (`1099887`) on their row in `data/club_players.csv`.
2. On the next `import-csv` or server startup, the reconciler **automatically merges** their existing club match history onto the unified USAB player record so all past club matches and USAB tournament matches remain on one profile and one continuous rating curve.
3. Safety guard: the reconciler refuses to reassign an already-linked `club_player_key` to a *different* USAB ID or merge two distinct existing USAB players.

---

## 2. Adding Club Matches (`data/club_matches.csv`)

Add one row per club match to `data/club_matches.csv`.

### Columns

| Column | Required | Rules & Format |
|---|---|---|
| `match_key` | Yes | Unique immutable identifier for this match (`1–128` chars, e.g., `club-2026-09-12-001`). Never reuse a retired `match_key`; removing a row from `club_matches.csv` soft-nullifies that match in the database. |
| `played_date` | Yes | ISO date `YYYY-MM-DD` (cannot be more than 1 day in the future). |
| `club_event` | Yes | Session or event name (`1–200` chars, e.g., `Friday Ladder`, `Fall Club Open`). |
| `discipline` | Yes | `singles` or `doubles`. |
| `team_a_p1` | Yes | Player reference: `club:<club_player_key>` (must exist in `club_players.csv`) or `usab:<usab_id>`. |
| `team_a_p2` | Doubles only | Required for `doubles`; must be blank for `singles`. |
| `team_b_p1` | Yes | Player reference (`club:...` or `usab:...`). All participants in a match must be distinct. |
| `team_b_p2` | Doubles only | Required for `doubles`; must be blank for `singles`. |
| `winner` | Yes | `A` or `B`. |
| `scores` | Unless `walkover` | Comma- or space-separated game scores in **`TeamA-TeamB`** order (e.g., `21-16, 21-14`, `15-12, 11-15, 15-13`, or `16-21, 14-21` when `winner=B`). Must be blank or `Walkover` when `status=walkover`; quote the field in CSV if it contains commas. |
| `status` | Yes | `completed`, `retired`, or `walkover`. |
| `notes` | No | Optional free-text notes (e.g., round name or context). |

### Score Direction & Status Rules

- **Write scores from Team A's perspective (`TeamA-TeamB`)**:
  - If `winner = A`, Team A must have won at least as many games as Team B (e.g., `21-16, 21-14`).
  - If `winner = B`, Team B's games can be written in `TeamA-TeamB` order (e.g., `14-21, 18-21`) **or** winner-first order (`21-14, 21-18`) — the importer automatically normalizes stored scores to winner-first order while preserving `winner = B`.
- **Scoring formats supported**: Standard 21-point games, 15-point games, and deuce extensions (e.g., `22-20`, `30-29`, `17-15`).
- **How statuses affect ratings**:
  - `completed` — Rated with normalized score-margin amplification (`margin = 2.5`).
  - `retired` — Rated as pure Win/Loss (`1.0x`, no score-margin amplification).
  - `walkover` — Shown in match history with a `Walkover` badge; **skipped** during rating updates.

### Example

```csv
match_key,played_date,club_event,discipline,team_a_p1,team_a_p2,team_b_p1,team_b_p2,winner,scores,status,notes
club-2026-09-12-001,2026-09-12,Friday Ladder,singles,club:alex_chen,,usab:1022354,,B,"16-21, 14-21",completed,Court 3
club-2026-09-12-002,2026-09-12,Friday Ladder,doubles,club:alex_chen,club:maya_patel,usab:1019612,usab:1021785,A,"15-12, 11-15, 15-13",completed,15-pt Best of 3
club-2026-09-12-003,2026-09-12,Friday Ladder,singles,club:alex_chen,,usab:1019612,,A,"15-11, 4-2 Ret.",retired,Opponent ankle tweak
club-2026-09-12-004,2026-09-12,Friday Ladder,singles,club:maya_patel,,usab:1021785,,A,,walkover,Opponent withdrew
```

### Editing or Removing a Club Match

- **Edit a match**: Update the existing row while keeping the same `match_key`. The next reconciliation updates the match in SQL Server and recomputes ratings from scratch.
- **Delete/void a club match**: Either remove the row from `data/club_matches.csv` (the reconciler marks any previously imported club match missing from the CSV as `status = 'nullified'`) or add a `nullify` row in `data/match_overrides.csv` if you want to keep an explicit audit trail with a `reason`.

---

## 3. Overriding or Nullifying Matches (`data/match_overrides.csv`)

Use `data/match_overrides.csv` to fix a wrong score/winner or nullify an erroneous match **without** losing your fix on the next `16feathers.org` sync. Overrides are applied as an overlay after ingestion and before rating replay.

### Columns

| Column | Required | Rules & Format |
|---|---|---|
| `target_source` | Yes | `usab` or `club`. |
| `target_key` | Yes | For `club`: the `match_key` from `data/club_matches.csv`. For `usab`: the 64-character lowercase hex SHA-256 `match_fingerprint` from `dbo.matches`. |
| `action` | Yes | `override_score`, `nullify`, or `restore`. |
| `new_winner` | `override_score` (optional) | `A` or `B` (must be **blank** for `nullify` and `restore`). |
| `new_scores` | `override_score` (optional) | Corrected game scores (must be **blank** for `nullify` and `restore`). At least one of `new_winner` or `new_scores` is required for `override_score`. |
| `reason` | Recommended | Human-readable explanation (`<= 500` chars) for auditability. |

### Finding a USAB `match_fingerprint`

For `target_source = usab`, look up the 64-hex `match_fingerprint` in SQL Server:

```sql
SELECT TOP 10 m.match_id, m.played_date, m.match_fingerprint, m.raw_score, m.winner_side, m.status
FROM dbo.matches m
JOIN dbo.players p ON p.player_id IN (m.team_a_p1, m.team_a_p2, m.team_b_p1, m.team_b_p2)
WHERE m.source = 'usab' AND p.usab_id = '1022354'
ORDER BY m.played_date DESC;
```

### Example

```csv
target_source,target_key,action,new_winner,new_scores,reason
club,club-2026-09-12-001,override_score,B,"16-21, 15-21",Corrected game 2 typo from scoresheet
usab,0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef,nullify,,,Duplicate exhibition entry reported by TD
```

### Notes on Override Semantics

- `override_score` updates the winner and/or score of an active match (and normalizes `new_scores` to winner-first order when `winner_side = B`), but does **not** un-nullify a `nullified` match — use `restore` explicitly if you want to restore a nullified match to `completed`.
- Removing a row from `data/match_overrides.csv` automatically removes that override on the next reconciliation and replays ratings cleanly.

---

## 4. Reference Fixtures & Troubleshooting

- End-to-end sample fixtures covering club players, USAB linking, singles/doubles/retired/walkover club matches, and overrides live in unit and integration tests ([`crates/domain/src/csv_data.rs`](../crates/domain/src/csv_data.rs) and [`crates/db/tests/mssql_integration.rs`](../crates/db/tests/mssql_integration.rs)) rather than polluting production `data/*.csv`.
- Run `cargo run --bin badminton-openskill -- validate-csv --data-dir ./data` anytime you edit `data/*.csv` — it reports every validation error with exact `file:line: message` diagnostics.
