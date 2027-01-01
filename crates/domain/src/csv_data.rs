use crate::score::{normalize_club_score_for_winner, parse_score};
use crate::types::{Discipline, MatchSource, MatchStatus, OverrideAction, WinnerSide};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::str::FromStr;
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClubPlayerCsvRow {
    pub club_player_key: String,
    pub name: String,
    pub gender: Option<String>,
    pub club: Option<String>,
    pub state: Option<String>,
    pub est_birth_year: Option<i32>,
    pub usab_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClubMatchCsvRow {
    pub match_key: String,
    pub played_date: NaiveDate,
    pub club_event: String,
    pub discipline: Discipline,
    pub team_a_p1: PlayerRef,
    pub team_a_p2: Option<PlayerRef>,
    pub team_b_p1: PlayerRef,
    pub team_b_p2: Option<PlayerRef>,
    pub winner: WinnerSide,
    pub scores: String,
    pub status: MatchStatus,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlayerRef {
    Usab(String),
    Club(String),
}

impl PlayerRef {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if let Some(id) = trimmed.strip_prefix("usab:") {
            let id = id.trim();
            if id.is_empty() || id.len() > 32 || !id.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!(
                    "invalid usab player reference '{trimmed}' (expected numeric usab:<digits>, <= 32 chars)"
                ));
            }
            Ok(PlayerRef::Usab(id.to_string()))
        } else if let Some(key) = trimmed.strip_prefix("club:") {
            let key = key.trim();
            if !is_valid_club_player_key(key) {
                return Err(format!(
                    "invalid club player reference '{trimmed}' (key must be 1..=64 ASCII [a-zA-Z0-9_-] chars)"
                ));
            }
            Ok(PlayerRef::Club(key.to_string()))
        } else {
            Err(format!(
                "player reference '{trimmed}' must start with 'usab:' or 'club:'"
            ))
        }
    }
}

fn is_valid_club_player_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_usab_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn normalize_lf_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchOverrideCsvRow {
    pub target_source: MatchSource,
    pub target_key: String,
    pub action: OverrideAction,
    pub new_winner: Option<WinnerSide>,
    pub new_scores: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CsvBundle {
    pub club_players: Vec<ClubPlayerCsvRow>,
    pub club_matches: Vec<ClubMatchCsvRow>,
    pub match_overrides: Vec<MatchOverrideCsvRow>,
    pub bundle_sha256: String,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{file}:{line}: {message}")]
pub struct CsvValidationError {
    pub file: String,
    pub line: usize,
    pub message: String,
}

impl CsvValidationError {
    fn new(file: &str, line: usize, message: impl Into<String>) -> Self {
        Self {
            file: file.to_string(),
            line,
            message: message.into(),
        }
    }
}

#[derive(Deserialize)]
struct RawClubPlayer {
    club_player_key: String,
    name: String,
    gender: String,
    club: String,
    state: String,
    est_birth_year: String,
    usab_id: String,
}

#[derive(Deserialize)]
struct RawClubMatch {
    match_key: String,
    played_date: String,
    club_event: String,
    discipline: String,
    team_a_p1: String,
    team_a_p2: String,
    team_b_p1: String,
    team_b_p2: String,
    winner: String,
    scores: String,
    status: String,
    notes: String,
}

#[derive(Deserialize)]
struct RawMatchOverride {
    target_source: String,
    target_key: String,
    action: String,
    new_winner: String,
    new_scores: String,
    reason: String,
}

/// Read, hash, and strictly validate `club_players.csv`, `club_matches.csv`, and
/// `match_overrides.csv` inside `dir`.
pub fn load_and_validate_csv_dir(dir: &Path) -> Result<CsvBundle, Vec<CsvValidationError>> {
    let mut errors = Vec::new();
    let files = [
        ("club_players.csv", dir.join("club_players.csv")),
        ("club_matches.csv", dir.join("club_matches.csv")),
        ("match_overrides.csv", dir.join("match_overrides.csv")),
    ];

    let mut raw_contents = Vec::with_capacity(3);
    let mut hasher = Sha256::new();
    for (name, path) in &files {
        match fs::read(path) {
            Ok(bytes) => {
                let norm = normalize_lf_bytes(&bytes);
                hasher.update(name.as_bytes());
                hasher.update(b"\0");
                hasher.update(&norm);
                hasher.update(b"\0");
                raw_contents.push(Some(norm));
            }
            Err(e) => {
                errors.push(CsvValidationError::new(
                    name,
                    0,
                    format!("failed to read {}: {e}", path.display()),
                ));
                raw_contents.push(None);
            }
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    let bundle_sha256 = hex::encode(hasher.finalize());
    let players_bytes = raw_contents[0].as_ref().unwrap();
    let matches_bytes = raw_contents[1].as_ref().unwrap();
    let overrides_bytes = raw_contents[2].as_ref().unwrap();

    // 1. Validate club_players.csv
    let mut club_players = Vec::new();
    let mut seen_club_keys = HashSet::new();
    let mut seen_usab_ids = HashSet::new();
    let mut club_key_to_usab: HashMap<String, String> = HashMap::new();
    let max_birth_year = crate::clock::us_central_today().year();
    let mut rdr = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(players_bytes.as_slice());

    for (idx, rec) in rdr.deserialize::<RawClubPlayer>().enumerate() {
        let line = idx + 2;
        let raw = match rec {
            Ok(r) => r,
            Err(e) => {
                errors.push(CsvValidationError::new(
                    "club_players.csv",
                    line,
                    e.to_string(),
                ));
                continue;
            }
        };

        if raw.club_player_key.is_empty() {
            errors.push(CsvValidationError::new(
                "club_players.csv",
                line,
                "club_player_key cannot be empty",
            ));
        } else if !is_valid_club_player_key(&raw.club_player_key) {
            errors.push(CsvValidationError::new(
                "club_players.csv",
                line,
                format!(
                    "club_player_key '{}' must be 1..=64 ASCII [a-zA-Z0-9_-] characters",
                    raw.club_player_key
                ),
            ));
        } else if !seen_club_keys.insert(raw.club_player_key.clone()) {
            errors.push(CsvValidationError::new(
                "club_players.csv",
                line,
                format!("duplicate club_player_key '{}'", raw.club_player_key),
            ));
        }

        if raw.name.is_empty() {
            errors.push(CsvValidationError::new(
                "club_players.csv",
                line,
                "name cannot be empty",
            ));
        } else if raw.name.chars().count() > 200 {
            errors.push(CsvValidationError::new(
                "club_players.csv",
                line,
                "name exceeds maximum length of 200 characters",
            ));
        }

        let gender = if raw.gender.is_empty() {
            None
        } else {
            let g = raw.gender.to_ascii_uppercase();
            if g != "M" && g != "F" {
                errors.push(CsvValidationError::new(
                    "club_players.csv",
                    line,
                    format!("gender must be 'M', 'F', or empty; got '{}'", raw.gender),
                ));
                None
            } else {
                Some(g)
            }
        };

        let est_birth_year = if raw.est_birth_year.is_empty() {
            None
        } else {
            match raw.est_birth_year.parse::<i32>() {
                Ok(y) if (1920..=max_birth_year).contains(&y) => Some(y),
                _ => {
                    errors.push(CsvValidationError::new(
                        "club_players.csv",
                        line,
                        format!("invalid est_birth_year '{}'", raw.est_birth_year),
                    ));
                    None
                }
            }
        };

        let usab_id = if raw.usab_id.is_empty() {
            None
        } else if !is_valid_usab_id(&raw.usab_id) {
            errors.push(CsvValidationError::new(
                "club_players.csv",
                line,
                format!(
                    "invalid usab_id '{}' (expected numeric digits only, <= 32 chars; omit 'usab:' prefix)",
                    raw.usab_id
                ),
            ));
            None
        } else {
            if !seen_usab_ids.insert(raw.usab_id.clone()) {
                errors.push(CsvValidationError::new(
                    "club_players.csv",
                    line,
                    format!("duplicate usab_id '{}' in club_players.csv", raw.usab_id),
                ));
            }
            club_key_to_usab.insert(raw.club_player_key.clone(), raw.usab_id.clone());
            Some(raw.usab_id)
        };

        club_players.push(ClubPlayerCsvRow {
            club_player_key: raw.club_player_key,
            name: raw.name,
            gender,
            club: non_empty(raw.club),
            state: non_empty(raw.state),
            est_birth_year,
            usab_id,
        });
    }

    // 2. Validate club_matches.csv
    let mut club_matches = Vec::new();
    let mut seen_match_keys = HashSet::new();
    let mut rdr = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(matches_bytes.as_slice());

    for (idx, rec) in rdr.deserialize::<RawClubMatch>().enumerate() {
        let line = idx + 2;
        let raw = match rec {
            Ok(r) => r,
            Err(e) => {
                errors.push(CsvValidationError::new(
                    "club_matches.csv",
                    line,
                    e.to_string(),
                ));
                continue;
            }
        };

        if raw.match_key.is_empty() {
            errors.push(CsvValidationError::new(
                "club_matches.csv",
                line,
                "match_key cannot be empty",
            ));
        } else if raw.match_key.chars().count() > 128 {
            errors.push(CsvValidationError::new(
                "club_matches.csv",
                line,
                "match_key exceeds maximum length of 128 characters",
            ));
        } else if !seen_match_keys.insert(raw.match_key.clone()) {
            errors.push(CsvValidationError::new(
                "club_matches.csv",
                line,
                format!("duplicate match_key '{}'", raw.match_key),
            ));
        }

        if raw.club_event.chars().count() > 200 {
            errors.push(CsvValidationError::new(
                "club_matches.csv",
                line,
                "club_event exceeds maximum length of 200 characters",
            ));
        }
        if raw.scores.chars().count() > 128 {
            errors.push(CsvValidationError::new(
                "club_matches.csv",
                line,
                "scores exceeds maximum length of 128 characters",
            ));
        }
        if raw.notes.chars().count() > 128 {
            errors.push(CsvValidationError::new(
                "club_matches.csv",
                line,
                "notes exceeds maximum length of 128 characters",
            ));
        }

        let played_date = match NaiveDate::parse_from_str(&raw.played_date, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => {
                errors.push(CsvValidationError::new(
                    "club_matches.csv",
                    line,
                    format!(
                        "invalid played_date '{}' (expected YYYY-MM-DD)",
                        raw.played_date
                    ),
                ));
                continue;
            }
        };

        let discipline = match Discipline::from_str(&raw.discipline) {
            Ok(d) => d,
            Err(msg) => {
                errors.push(CsvValidationError::new("club_matches.csv", line, msg));
                continue;
            }
        };

        let team_a_p1 = match parse_and_check_ref(&raw.team_a_p1, &seen_club_keys) {
            Ok(r) => r,
            Err(msg) => {
                errors.push(CsvValidationError::new(
                    "club_matches.csv",
                    line,
                    format!("team_a_p1: {msg}"),
                ));
                continue;
            }
        };

        let team_b_p1 = match parse_and_check_ref(&raw.team_b_p1, &seen_club_keys) {
            Ok(r) => r,
            Err(msg) => {
                errors.push(CsvValidationError::new(
                    "club_matches.csv",
                    line,
                    format!("team_b_p1: {msg}"),
                ));
                continue;
            }
        };

        let (team_a_p2, team_b_p2) = match discipline {
            Discipline::Singles => {
                if !raw.team_a_p2.is_empty() || !raw.team_b_p2.is_empty() {
                    errors.push(CsvValidationError::new(
                        "club_matches.csv",
                        line,
                        "singles match must leave team_a_p2 and team_b_p2 empty",
                    ));
                }
                (None, None)
            }
            Discipline::Doubles => {
                let a2 = match parse_and_check_ref(&raw.team_a_p2, &seen_club_keys) {
                    Ok(r) => Some(r),
                    Err(msg) => {
                        errors.push(CsvValidationError::new(
                            "club_matches.csv",
                            line,
                            format!("doubles team_a_p2: {msg}"),
                        ));
                        None
                    }
                };
                let b2 = match parse_and_check_ref(&raw.team_b_p2, &seen_club_keys) {
                    Ok(r) => Some(r),
                    Err(msg) => {
                        errors.push(CsvValidationError::new(
                            "club_matches.csv",
                            line,
                            format!("doubles team_b_p2: {msg}"),
                        ));
                        None
                    }
                };
                (a2, b2)
            }
        };

        // Ensure no duplicate player appears twice in the same match (including linked club:<key> + usab:<id>)
        let mut match_players = HashSet::new();
        for pref in [
            Some(&team_a_p1),
            team_a_p2.as_ref(),
            Some(&team_b_p1),
            team_b_p2.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            let canonical_ref = match pref {
                PlayerRef::Club(k) => club_key_to_usab
                    .get(k)
                    .map(|uid| PlayerRef::Usab(uid.clone()))
                    .unwrap_or_else(|| pref.clone()),
                PlayerRef::Usab(_) => pref.clone(),
            };
            if !match_players.insert(canonical_ref) {
                errors.push(CsvValidationError::new(
                    "club_matches.csv",
                    line,
                    format!("duplicate player {pref:?} within the same match"),
                ));
            }
        }

        let winner = match WinnerSide::from_str(&raw.winner) {
            Ok(w) => w,
            Err(msg) => {
                errors.push(CsvValidationError::new("club_matches.csv", line, msg));
                continue;
            }
        };

        let status = match MatchStatus::from_str(&raw.status) {
            Ok(s @ (MatchStatus::Completed | MatchStatus::Retired | MatchStatus::Walkover)) => s,
            Ok(MatchStatus::Nullified) => {
                errors.push(CsvValidationError::new(
                    "club_matches.csv",
                    line,
                    "status cannot be 'nullified' in club_matches.csv; use match_overrides.csv",
                ));
                continue;
            }
            Err(msg) => {
                errors.push(CsvValidationError::new("club_matches.csv", line, msg));
                continue;
            }
        };

        if !raw.scores.is_empty() {
            match parse_score(&raw.scores) {
                Err(e) => {
                    errors.push(CsvValidationError::new(
                        "club_matches.csv",
                        line,
                        format!("malformed scores '{}': {e}", raw.scores),
                    ));
                }
                Ok(parsed) => {
                    let inferred = parsed.inferred_status();
                    if (status == MatchStatus::Completed
                        && matches!(inferred, MatchStatus::Walkover | MatchStatus::Retired))
                        || (status == MatchStatus::Walkover
                            && matches!(inferred, MatchStatus::Completed | MatchStatus::Retired))
                        || (status == MatchStatus::Retired && inferred == MatchStatus::Walkover)
                    {
                        errors.push(CsvValidationError::new(
                            "club_matches.csv",
                            line,
                            format!(
                                "status '{}' conflicts with scores '{}' (parsed as '{}')",
                                status, raw.scores, inferred
                            ),
                        ));
                    }
                    if status == MatchStatus::Completed
                        && winner == WinnerSide::A
                        && let Some(games) = parsed.completed_games()
                    {
                        let a_games = games.iter().filter(|g| g.winner_pts > g.loser_pts).count();
                        let b_games = games.iter().filter(|g| g.loser_pts > g.winner_pts).count();
                        if b_games > a_games {
                            errors.push(CsvValidationError::new(
                                "club_matches.csv",
                                line,
                                format!(
                                    "winner is 'A' but scores '{}' show side B won more games ({b_games}-{a_games})",
                                    raw.scores
                                ),
                            ));
                        }
                    }
                }
            }
        }

        let canonical_scores =
            normalize_club_score_for_winner(&raw.scores, winner == WinnerSide::B);

        club_matches.push(ClubMatchCsvRow {
            match_key: raw.match_key,
            played_date,
            club_event: raw.club_event,
            discipline,
            team_a_p1,
            team_a_p2,
            team_b_p1,
            team_b_p2,
            winner,
            scores: canonical_scores,
            status,
            notes: non_empty(raw.notes),
        });
    }

    // 3. Validate match_overrides.csv
    let mut match_overrides = Vec::new();
    let mut seen_override_targets = HashSet::new();
    let mut rdr = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(overrides_bytes.as_slice());

    for (idx, rec) in rdr.deserialize::<RawMatchOverride>().enumerate() {
        let line = idx + 2;
        let raw = match rec {
            Ok(r) => r,
            Err(e) => {
                errors.push(CsvValidationError::new(
                    "match_overrides.csv",
                    line,
                    e.to_string(),
                ));
                continue;
            }
        };

        let target_source = match MatchSource::from_str(&raw.target_source) {
            Ok(s) => s,
            Err(msg) => {
                errors.push(CsvValidationError::new("match_overrides.csv", line, msg));
                continue;
            }
        };

        if raw.target_key.is_empty() {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                "target_key cannot be empty",
            ));
            continue;
        }
        if raw.target_key.chars().count() > 128 {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                "target_key exceeds maximum length of 128 characters",
            ));
        }
        if target_source == MatchSource::Usab && !is_valid_sha256_hex(&raw.target_key) {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                format!(
                    "usab override target_key '{}' must be a 64-character SHA-256 match_fingerprint",
                    raw.target_key
                ),
            ));
        }
        if raw.new_scores.chars().count() > 128 {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                "new_scores exceeds maximum length of 128 characters",
            ));
        }
        if raw.reason.chars().count() > 500 {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                "reason exceeds maximum length of 500 characters",
            ));
        }

        if !seen_override_targets.insert((target_source, raw.target_key.clone())) {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                format!(
                    "duplicate override target ({target_source}, '{}')",
                    raw.target_key
                ),
            ));
        }

        if target_source == MatchSource::Club && !seen_match_keys.contains(&raw.target_key) {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                format!("unknown club match_key '{}'", raw.target_key),
            ));
        }

        let action = match OverrideAction::from_str(&raw.action) {
            Ok(a) => a,
            Err(msg) => {
                errors.push(CsvValidationError::new("match_overrides.csv", line, msg));
                continue;
            }
        };

        let new_winner = if raw.new_winner.is_empty() {
            None
        } else {
            match WinnerSide::from_str(&raw.new_winner) {
                Ok(w) => Some(w),
                Err(msg) => {
                    errors.push(CsvValidationError::new("match_overrides.csv", line, msg));
                    None
                }
            }
        };

        let new_scores = non_empty(raw.new_scores);
        if let Some(ref sc) = new_scores
            && let Err(e) = parse_score(sc)
        {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                format!("malformed new_scores '{sc}': {e}"),
            ));
        }

        if action == OverrideAction::OverrideScore && new_winner.is_none() && new_scores.is_none() {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                "override_score requires new_winner and/or new_scores",
            ));
        }
        if matches!(action, OverrideAction::Nullify | OverrideAction::Restore)
            && (new_winner.is_some() || new_scores.is_some())
        {
            errors.push(CsvValidationError::new(
                "match_overrides.csv",
                line,
                format!("action '{action}' must leave new_winner and new_scores empty"),
            ));
        }

        match_overrides.push(MatchOverrideCsvRow {
            target_source,
            target_key: raw.target_key,
            action,
            new_winner,
            new_scores,
            reason: non_empty(raw.reason),
        });
    }

    if errors.is_empty() {
        Ok(CsvBundle {
            club_players,
            club_matches,
            match_overrides,
            bundle_sha256,
        })
    } else {
        Err(errors)
    }
}

fn non_empty(s: String) -> Option<String> {
    if s.trim().is_empty() { None } else { Some(s) }
}

fn parse_and_check_ref(raw: &str, known_club_keys: &HashSet<String>) -> Result<PlayerRef, String> {
    let pref = PlayerRef::parse(raw)?;
    if let PlayerRef::Club(ref key) = pref
        && !known_club_keys.contains(key)
    {
        return Err(format!("unknown club player key '{key}'"));
    }
    Ok(pref)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn validates_repo_data_dir_cleanly() {
        let repo_data = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("data");
        let bundle =
            load_and_validate_csv_dir(&repo_data).expect("repo data/*.csv should be valid");
        assert!(!bundle.bundle_sha256.is_empty());
    }

    #[test]
    fn validates_full_club_fixture_and_normalizes_team_b_scores() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("club_players.csv"),
            "club_player_key,name,gender,club,state,est_birth_year,usab_id\n\
             alex_chen,Alex Chen,M,Metro Badminton,TX,1994,\n\
             priya_nair,Priya Nair,F,Metro Badminton,TX,1998,\n\
             david_kim,David Kim,M,Metro Badminton,TX,1991,\n\
             sofia_patel,Sofia Patel,F,Metro Badminton,TX,2001,\n\
             maya_lin,Maya Lin,F,Metro Badminton,TX,2005,\n\
             jordan_club,Jordan Lee,M,Northside,GA,2016,100001\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("club_matches.csv"),
            "match_key,played_date,club_event,discipline,team_a_p1,team_a_p2,team_b_p1,team_b_p2,winner,scores,status,notes\n\
             club_2026_01,2026-11-15,Metro Friday Ladder,singles,club:alex_chen,,club:david_kim,,A,\"21-16, 21-18\",completed,Weekly ladder\n\
             club_2026_03,2026-11-22,Metro Friday Ladder,singles,club:david_kim,,club:priya_nair,,B,\"19-21, 21-17, 17-21\",completed,Cross-gender ladder\n\
             club_2026_04,2026-11-22,Metro Friday Ladder,doubles,club:alex_chen,club:priya_nair,club:david_kim,club:sofia_patel,A,\"21-15, 21-12\",completed,Mixed club doubles\n\
             club_2026_07,2026-12-13,Metro Friday Ladder,singles,club:sofia_patel,,club:david_kim,,A,\"21-18, 9-4 Ret.\",retired,Ankle tweak in G2\n\
             club_2026_08,2026-12-13,Metro Friday Ladder,singles,club:alex_chen,,club:sofia_patel,,A,Walkover,walkover,Schedule conflict\n\
             club_2026_09,2026-12-21,Holiday Interclub,singles,usab:100001,,club:maya_lin,,A,\"21-13, 21-15\",completed,USAB-linked club match\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("match_overrides.csv"),
            "target_source,target_key,action,new_winner,new_scores,reason\n\
             club,club_2026_01,override_score,A,\"21-16, 21-18\",Confirmed scoresheet\n",
        )
        .unwrap();

        let bundle = load_and_validate_csv_dir(tmp.path()).expect("fixture should be valid");
        assert_eq!(bundle.club_players.len(), 6);
        assert_eq!(bundle.club_matches.len(), 6);
        assert_eq!(bundle.match_overrides.len(), 1);
        let m3 = bundle
            .club_matches
            .iter()
            .find(|m| m.match_key == "club_2026_03")
            .unwrap();
        assert_eq!(m3.scores, "21-19, 17-21, 21-17");
    }

    #[test]
    fn catches_malformed_csv_with_line_level_errors() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("club_players.csv"),
            "club_player_key,name,gender,club,state,est_birth_year,usab_id\n\
             p1,Alice,F,Club,TX,1995,\n\
             p1,Alice Dup,X,Club,TX,1800,\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("club_matches.csv"),
            "match_key,played_date,club_event,discipline,team_a_p1,team_a_p2,team_b_p1,team_b_p2,winner,scores,status,notes\n\
             m1,2026-99-99,Event,singles,club:p1,,club:missing,,A,21-10,completed,\n\
             m2,2026-12-01,Event,singles,club:p1,club:p1,club:missing,,A,bad-score,completed,\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("match_overrides.csv"),
            "target_source,target_key,action,new_winner,new_scores,reason\n\
             club,nonexistent_match,override_score,,,\n",
        )
        .unwrap();

        let errs = load_and_validate_csv_dir(tmp.path()).unwrap_err();
        assert!(errs.iter().any(|e| e.file == "club_players.csv"
            && e.line == 3
            && e.message.contains("duplicate")));
        assert!(errs.iter().any(|e| e.file == "club_matches.csv"
            && e.line == 2
            && e.message.contains("played_date")));
        assert!(errs.iter().any(|e| e.file == "club_matches.csv"
            && e.line == 3
            && e.message.contains("unknown club player")));
        assert!(errs.iter().any(|e| e.file == "match_overrides.csv"
            && e.line == 2
            && e.message.contains("unknown club match_key")));
    }

    #[test]
    fn rejects_cross_linked_self_match_and_walkover_status_mismatch() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("club_players.csv"),
            "club_player_key,name,gender,club,state,est_birth_year,usab_id\n\
             p1,Alice,F,Club,TX,2012,555001\n\
             p2,Bob,M,Club,TX,2012,\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("club_matches.csv"),
            "match_key,played_date,club_event,discipline,team_a_p1,team_a_p2,team_b_p1,team_b_p2,winner,scores,status,notes\n\
             m_self,2026-10-01,Ladder,singles,club:p1,,usab:555001,,A,21-10,completed,\n\
             m_wo,2026-10-02,Ladder,singles,club:p1,,club:p2,,A,Walkover,completed,\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("match_overrides.csv"),
            "target_source,target_key,action,new_winner,new_scores,reason\n",
        )
        .unwrap();

        let errs = load_and_validate_csv_dir(tmp.path()).unwrap_err();
        assert!(
            errs.iter().any(|e| e.file == "club_matches.csv"
                && e.line == 2
                && e.message.contains("duplicate player")),
            "expected linked self-match error, got: {errs:?}"
        );
        assert!(
            errs.iter().any(|e| e.file == "club_matches.csv"
                && e.line == 3
                && e.message.contains("walkover")),
            "expected walkover status mismatch error, got: {errs:?}"
        );
    }
}
