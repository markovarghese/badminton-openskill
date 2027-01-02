use crate::types::MatchStatus;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScoringFormat {
    Pt15,
    Pt21,
}

impl ScoringFormat {
    pub fn target_points(self) -> u32 {
        match self {
            ScoringFormat::Pt15 => 15,
            ScoringFormat::Pt21 => 21,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ScoringFormat::Pt15 => "15pt",
            ScoringFormat::Pt21 => "21pt",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameScore {
    pub winner_pts: u32,
    pub loser_pts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedScore {
    Walkover,
    Retired(Vec<GameScore>),
    Completed(Vec<GameScore>),
    CompletedNoScore,
}

impl ParsedScore {
    pub fn inferred_status(&self) -> MatchStatus {
        match self {
            ParsedScore::Walkover => MatchStatus::Walkover,
            ParsedScore::Retired(_) => MatchStatus::Retired,
            ParsedScore::Completed(_) | ParsedScore::CompletedNoScore => MatchStatus::Completed,
        }
    }

    /// Returns parsed games only if this is a completed match with numeric scores.
    pub fn completed_games(&self) -> Option<&[GameScore]> {
        match self {
            ParsedScore::Completed(games) if !games.is_empty() => Some(games),
            _ => None,
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ScoreParseError {
    #[error("invalid score token '{0}'")]
    InvalidToken(String),
}

/// Parse a badminton score string into structured game scores and status.
///
/// Supports:
/// - `"Walkover"`, `"W.O."`, `"WO"`, `"w/o"`
/// - `"21-15, 5-2 Ret."`, `"21-15, 5-2 Retired"`, and `"Retired(21-15, 5-2)"` (how `16feathers.org` writes it)
/// - 15-point, 21-point, single-game consolation, and deuce games (`"24-22, 16-21, 21-18"`, `"30-29, 21-19"`)
/// - Blank/empty score (`CompletedNoScore`)
pub fn parse_score(raw: &str) -> Result<ParsedScore, ScoreParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(ParsedScore::CompletedNoScore);
    }

    if let Some(inner) = games_inside_retired_marker(trimmed)
        && let Ok(ParsedScore::Completed(games)) = parse_score(inner)
    {
        return Ok(ParsedScore::Retired(games));
    }

    let tokens: Vec<String> = trimmed
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|s| !s.is_empty())
        .map(normalize_marker_token)
        .collect();

    if tokens
        .iter()
        .any(|t| matches!(t.as_str(), "walkover" | "wo" | "w/o"))
    {
        return Ok(ParsedScore::Walkover);
    }

    let is_retired = tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "ret" | "retired" | "retirement" | "def" | "default" | "inj" | "injury"
        )
    });

    let cleaned = strip_status_markers(trimmed);
    if cleaned.is_empty() {
        return if is_retired {
            Ok(ParsedScore::Retired(Vec::new()))
        } else {
            Ok(ParsedScore::CompletedNoScore)
        };
    }

    let mut games = Vec::new();
    for part in cleaned.split([',', ';']) {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        // Handle whitespace-separated games if there are no commas
        for sub in token.split_whitespace() {
            let sub_trimmed = sub.trim();
            if sub_trimmed.is_empty() {
                continue;
            }
            let (a, b) = parse_game_pair(sub_trimmed)?;
            games.push(GameScore {
                winner_pts: a,
                loser_pts: b,
            });
        }
    }

    if is_retired {
        Ok(ParsedScore::Retired(games))
    } else if games.is_empty() {
        Ok(ParsedScore::CompletedNoScore)
    } else {
        Ok(ParsedScore::Completed(games))
    }
}

/// Returns `21-15, 5-2` for `Retired(21-15, 5-2)`.
fn games_inside_retired_marker(raw: &str) -> Option<&str> {
    let (marker, rest) = raw.split_once('(')?;
    let inner = rest.strip_suffix(')')?;
    matches!(
        normalize_marker_token(marker.trim()).as_str(),
        "ret" | "retired" | "retirement"
    )
    .then_some(inner)
}

fn normalize_marker_token(token: &str) -> String {
    let trimmed = token
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/')
        .to_ascii_lowercase();
    if trimmed == "w.o" || trimmed == "w.o." {
        return "wo".to_string();
    }
    trimmed.replace('.', "")
}

fn strip_status_markers(raw: &str) -> String {
    let mut out = Vec::new();
    for token in raw.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        if token.is_empty() {
            continue;
        }
        let low = normalize_marker_token(token);
        if matches!(
            low.as_str(),
            "ret"
                | "retired"
                | "retirement"
                | "wo"
                | "w/o"
                | "walkover"
                | "def"
                | "default"
                | "inj"
                | "injury"
        ) {
            continue;
        }
        out.push(token);
    }
    out.join(" ")
}

fn parse_game_pair(token: &str) -> Result<(u32, u32), ScoreParseError> {
    let normalized = token.replace(['–', '—'], "-");
    let mut parts = normalized.split('-');
    let left = parts
        .next()
        .ok_or_else(|| ScoreParseError::InvalidToken(token.to_string()))?;
    let right = parts
        .next()
        .ok_or_else(|| ScoreParseError::InvalidToken(token.to_string()))?;
    if parts.next().is_some() {
        return Err(ScoreParseError::InvalidToken(token.to_string()));
    }
    let a: u32 = left
        .trim()
        .parse()
        .map_err(|_| ScoreParseError::InvalidToken(token.to_string()))?;
    let b: u32 = right
        .trim()
        .parse()
        .map_err(|_| ScoreParseError::InvalidToken(token.to_string()))?;
    if a > 50 || b > 50 {
        return Err(ScoreParseError::InvalidToken(token.to_string()));
    }
    Ok((a, b))
}

/// Canonicalize a score string into a deterministic format (`"21-15, 21-12"`,
/// `"21-15, 5-2 Ret."`, `"Walkover"`), optionally flipping every game pair (`a-b` -> `b-a`)
/// so both winner and loser perspectives produce identical canonical strings.
///
/// Text that `parse_score` can't read is kept as written, but its pairs are still flipped, so the
/// stored text never depends on which player's profile was loaded last.
pub fn canonicalize_score_string(raw: &str, flip: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match parse_score(trimmed) {
        Ok(ParsedScore::Walkover) => "Walkover".to_string(),
        Ok(ParsedScore::Completed(games)) => games
            .into_iter()
            .map(|g| {
                if flip {
                    format!("{}-{}", g.loser_pts, g.winner_pts)
                } else {
                    format!("{}-{}", g.winner_pts, g.loser_pts)
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        Ok(ParsedScore::Retired(games)) => {
            let formatted: Vec<String> = games
                .into_iter()
                .map(|g| {
                    if flip {
                        format!("{}-{}", g.loser_pts, g.winner_pts)
                    } else {
                        format!("{}-{}", g.winner_pts, g.loser_pts)
                    }
                })
                .collect();
            if formatted.is_empty() {
                "Ret.".to_string()
            } else {
                format!("{} Ret.", formatted.join(", "))
            }
        }
        Err(_) if flip => flip_pairs_in_text(trimmed),
        _ => trimmed.to_string(),
    }
}

/// Flip every standalone `a-b` pair in free text, leaving everything else untouched.
fn flip_pairs_in_text(raw: &str) -> String {
    let is_dash = |c: char| matches!(c, '-' | '–' | '—');
    let in_pair = |c: char| c.is_ascii_digit() || is_dash(c);

    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find(in_pair) {
        let (before, from_pair) = rest.split_at(start);
        let end = from_pair
            .find(|c: char| !in_pair(c))
            .unwrap_or(from_pair.len());
        let (run, after) = from_pair.split_at(end);
        out.push_str(before);
        match run.split_once(is_dash) {
            Some((a, b)) if !a.is_empty() && !b.is_empty() && !b.contains(is_dash) => {
                let dash = &run[a.len()..run.len() - b.len()];
                out.push_str(b);
                out.push_str(dash);
                out.push_str(a);
            }
            _ => out.push_str(run),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Flip each `a-b` pair in a score string to `b-a` (used when reading a match from
/// the losing player's perspective so canonical `raw_score` is always winner-first).
pub fn flip_score_string(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match parse_score(trimmed) {
        Ok(ParsedScore::Walkover) => trimmed.to_string(),
        Ok(_) => canonicalize_score_string(trimmed, true),
        Err(_) => trimmed.to_string(),
    }
}

/// Normalize a CSV score string so it is winner-first when `winner_is_team_b` and the
/// games indicate Team B won more games (Team A - Team B convention).
pub fn normalize_club_score_for_winner(raw: &str, winner_is_team_b: bool) -> String {
    if !winner_is_team_b {
        return raw.trim().to_string();
    }
    match parse_score(raw) {
        Ok(ParsedScore::Completed(ref games)) if !games.is_empty() => {
            let side1_wins = games.iter().filter(|g| g.winner_pts > g.loser_pts).count();
            let side2_wins = games.iter().filter(|g| g.loser_pts > g.winner_pts).count();
            if side2_wins > side1_wins {
                flip_score_string(raw)
            } else {
                raw.trim().to_string()
            }
        }
        Ok(ParsedScore::Retired(ref games)) if !games.is_empty() => {
            // In Team A - Team B CSV convention, when winner=B we always flip retired scores to winner-first
            // if Team B has more game wins or more total points.
            let side1_wins = games.iter().filter(|g| g.winner_pts > g.loser_pts).count();
            let side2_wins = games.iter().filter(|g| g.loser_pts > g.winner_pts).count();
            let side1_pts: u32 = games.iter().map(|g| g.winner_pts).sum();
            let side2_pts: u32 = games.iter().map(|g| g.loser_pts).sum();
            if side2_wins > side1_wins || (side2_wins == side1_wins && side2_pts > side1_pts) {
                flip_score_string(raw)
            } else {
                raw.trim().to_string()
            }
        }
        _ => raw.trim().to_string(),
    }
}

/// Returns true if a single game score `(hi, lo)` is valid under BWF/USAB 15-point rules
/// (normal finish at 15-0..13, win-by-2 deuce up to 20-18, or cap at 21-19 / 21-20).
fn is_valid_15pt_game(hi: u32, lo: u32) -> bool {
    (hi == 15 && lo <= 13)
        || ((16..=20).contains(&hi) && hi.saturating_sub(lo) == 2)
        || (hi == 21 && (lo == 19 || lo == 20))
}

/// Returns true if a single game score `(hi, lo)` is valid under BWF/USAB 21-point rules
/// (normal finish at 21-0..19, win-by-2 deuce up to 29-27, or cap at 30-28 / 30-29).
fn is_valid_21pt_game(hi: u32, lo: u32) -> bool {
    (hi == 21 && lo <= 19)
        || ((22..=29).contains(&hi) && hi.saturating_sub(lo) == 2)
        || (hi == 30 && (lo == 28 || lo == 29))
}

/// Classify a completed Best-of-3 match's parsed game scores into `ScoringFormat::Pt15`
/// or `ScoringFormat::Pt21`.
///
/// Strictly requires 2 or 3 completed games where the match winner won exactly 2 games
/// (`2-0` or `2-1`), excluding single-game consolation formats (`1x21`, `1x31`), incomplete
/// games, and malformed scores.
pub fn classify_bo3_format(games: &[GameScore]) -> Option<ScoringFormat> {
    if games.len() != 2 && games.len() != 3 {
        return None;
    }

    let mut winner_games = 0usize;
    let mut loser_games = 0usize;
    for g in games {
        if g.winner_pts > g.loser_pts {
            winner_games += 1;
        } else if g.loser_pts > g.winner_pts {
            loser_games += 1;
        } else {
            return None;
        }
    }
    if winner_games != 2 || loser_games != games.len() - 2 {
        return None;
    }

    let all_21 = games.iter().all(|g| {
        let hi = g.winner_pts.max(g.loser_pts);
        let lo = g.winner_pts.min(g.loser_pts);
        is_valid_21pt_game(hi, lo)
    });
    if all_21 {
        return Some(ScoringFormat::Pt21);
    }

    let all_15 = games.iter().all(|g| {
        let hi = g.winner_pts.max(g.loser_pts);
        let lo = g.winner_pts.min(g.loser_pts);
        is_valid_15pt_game(hi, lo)
    });
    if all_15 {
        return Some(ScoringFormat::Pt15);
    }

    None
}

/// Compute the clamped normalized average point margin from the match winner's perspective:
///
/// ```text
/// g_i = (w_i - l_i) / max(w_i, l_i)
/// avg_margin = clamp(mean(g_i), 0.0, 1.0)
/// ```
///
/// Clamping at `>= 0.0` ensures best-of-3 matches where the match winner scored fewer
/// total points (e.g. `21-19, 8-21, 21-19`) fall back cleanly to `0.0` (pure W/L).
pub fn compute_avg_margin(games: &[GameScore]) -> f64 {
    let mut sum = 0.0_f64;
    let mut count = 0usize;
    for g in games {
        let denom = g.winner_pts.max(g.loser_pts);
        if denom == 0 {
            continue;
        }
        sum += (g.winner_pts as f64 - g.loser_pts as f64) / (denom as f64);
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    (sum / (count as f64)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_21pt_15pt_and_deuce_scores() {
        let p21 = parse_score("21-14, 21-16").unwrap();
        assert_eq!(
            p21,
            ParsedScore::Completed(vec![
                GameScore {
                    winner_pts: 21,
                    loser_pts: 14
                },
                GameScore {
                    winner_pts: 21,
                    loser_pts: 16
                },
            ])
        );

        let p15 = parse_score("15-10, 15-13").unwrap();
        assert_eq!(
            p15,
            ParsedScore::Completed(vec![
                GameScore {
                    winner_pts: 15,
                    loser_pts: 10
                },
                GameScore {
                    winner_pts: 15,
                    loser_pts: 13
                },
            ])
        );

        let deuce = parse_score("24-22, 16-21, 30-29").unwrap();
        assert_eq!(
            deuce,
            ParsedScore::Completed(vec![
                GameScore {
                    winner_pts: 24,
                    loser_pts: 22
                },
                GameScore {
                    winner_pts: 16,
                    loser_pts: 21
                },
                GameScore {
                    winner_pts: 30,
                    loser_pts: 29
                },
            ])
        );

        let single_game = parse_score("15-1").unwrap();
        assert_eq!(
            single_game,
            ParsedScore::Completed(vec![GameScore {
                winner_pts: 15,
                loser_pts: 1
            }])
        );
    }

    #[test]
    fn parses_walkover_retirement_and_blank() {
        assert_eq!(parse_score("Walkover").unwrap(), ParsedScore::Walkover);
        assert_eq!(parse_score("w.o.").unwrap(), ParsedScore::Walkover);
        assert_eq!(parse_score("   ").unwrap(), ParsedScore::CompletedNoScore);

        let ret = parse_score("21-15, 5-2 Ret.").unwrap();
        assert_eq!(
            ret,
            ParsedScore::Retired(vec![
                GameScore {
                    winner_pts: 21,
                    loser_pts: 15
                },
                GameScore {
                    winner_pts: 5,
                    loser_pts: 2
                },
            ])
        );
        assert_eq!(ret.inferred_status(), MatchStatus::Retired);
        assert!(ret.completed_games().is_none());
    }

    #[test]
    fn clamps_bo3_loser_more_points_to_zero() {
        // Winner won 21-19, 8-21, 21-19 -> g1=+2/21, g2=-13/21, g3=+2/21 -> avg = -9/63 < 0 -> clamped to 0.0
        let parsed = parse_score("21-19, 8-21, 21-19").unwrap();
        let games = parsed.completed_games().unwrap();
        assert_eq!(compute_avg_margin(games), 0.0);
    }

    #[test]
    fn flips_score_string_correctly() {
        assert_eq!(flip_score_string("4-15, 5-15"), "15-4, 15-5");
        assert_eq!(flip_score_string("15-21, 2-5 Ret."), "21-15, 5-2 Ret.");
        assert_eq!(flip_score_string("15-21, 2-5 Injury"), "21-15, 5-2 Ret.");
        assert_eq!(flip_score_string("15-21, 2-5 Default"), "21-15, 5-2 Ret.");
        assert_eq!(flip_score_string("Walkover"), "Walkover");
        assert_eq!(flip_score_string("0-0 Walkover"), "0-0 Walkover");
    }

    #[test]
    fn handles_def_inj_walkover_and_retired_normalization() {
        assert_eq!(parse_score("0-0 Walkover").unwrap(), ParsedScore::Walkover);
        assert_eq!(
            parse_score("21-0 (Walkover)").unwrap(),
            ParsedScore::Walkover
        );
        assert_eq!(
            parse_score("21-15, 5-2 Def.").unwrap().inferred_status(),
            MatchStatus::Retired
        );
        assert_eq!(
            parse_score("21-15, 5-2 Inj.").unwrap().inferred_status(),
            MatchStatus::Retired
        );
        assert_eq!(
            normalize_club_score_for_winner("15-21, 2-5 Ret.", true),
            "21-15, 5-2 Ret."
        );
        // Comma- and semicolon-attached Ret. markers must parse cleanly
        assert_eq!(
            parse_score("21-15,Ret.").unwrap(),
            ParsedScore::Retired(vec![GameScore {
                winner_pts: 21,
                loser_pts: 15,
            }])
        );
        assert_eq!(
            parse_score("21-15;Retired").unwrap(),
            ParsedScore::Retired(vec![GameScore {
                winner_pts: 21,
                loser_pts: 15,
            }])
        );
        // Winner & loser canonicalization must produce bit-for-bit identical strings
        assert_eq!(
            canonicalize_score_string("21-15, 5-2 Retired", false),
            canonicalize_score_string("15-21, 2-5 Injury", true)
        );
        assert_eq!(
            canonicalize_score_string("21–15,21–12", false),
            canonicalize_score_string("15-21, 12-21", true)
        );
    }

    #[test]
    fn retired_scores_in_parentheses_are_stored_winner_first_from_both_sides() {
        // 16feathers.org writes the games inside the marker, each profile from its own side.
        for (winner_view, loser_view, stored) in [
            ("Retired(6-11)", "Retired(11-6)", "6-11 Ret."),
            (
                "Retired(21-15, 6-11)",
                "Retired(15-21, 11-6)",
                "21-15, 6-11 Ret.",
            ),
            (
                "Retired(12-21, 26-24, 14-7)",
                "Retired(21-12, 24-26, 7-14)",
                "12-21, 26-24, 14-7 Ret.",
            ),
        ] {
            assert_eq!(canonicalize_score_string(winner_view, false), stored);
            assert_eq!(canonicalize_score_string(loser_view, true), stored);
            // Loading the stored text again must not change it
            assert_eq!(canonicalize_score_string(stored, false), stored);
            let parsed = parse_score(winner_view).unwrap();
            assert_eq!(parsed.inferred_status(), MatchStatus::Retired);
            assert!(parsed.completed_games().is_none());
        }
    }

    #[test]
    fn unreadable_scores_are_stored_winner_first_from_both_sides() {
        for (winner_view, loser_view) in [
            ("21-15, 6-11 DNF", "15-21, 11-6 DNF"),
            ("21-15, Retired(6-11)", "15-21, Retired(11-6)"),
            ("Walkover(0-3)", "Walkover(3-0)"),
            ("61–11 ?", "11–61 ?"),
        ] {
            assert!(parse_score(winner_view).is_err());
            assert_eq!(canonicalize_score_string(winner_view, false), winner_view);
            assert_eq!(canonicalize_score_string(loser_view, true), winner_view);
        }
        // Not a pair of scores, so left alone
        assert_eq!(canonicalize_score_string("21-15-10", true), "21-15-10");
        assert_eq!(canonicalize_score_string("n/a", true), "n/a");
    }

    #[test]
    fn rejects_garbage_scores() {
        assert!(parse_score("abc-def").is_err());
        assert!(parse_score("21-15-10").is_err());
    }

    #[test]
    fn classifies_bo3_15pt_and_21pt_and_excludes_non_bo3() {
        let g21 = parse_score("21-14, 18-21, 24-22").unwrap();
        assert_eq!(
            classify_bo3_format(g21.completed_games().unwrap()),
            Some(ScoringFormat::Pt21)
        );

        let g21_cap = parse_score("30-29, 21-18").unwrap();
        assert_eq!(
            classify_bo3_format(g21_cap.completed_games().unwrap()),
            Some(ScoringFormat::Pt21)
        );

        let g15 = parse_score("15-10, 13-15, 16-14").unwrap();
        assert_eq!(
            classify_bo3_format(g15.completed_games().unwrap()),
            Some(ScoringFormat::Pt15)
        );

        let g15_cap = parse_score("21-20, 15-12").unwrap();
        assert_eq!(
            classify_bo3_format(g15_cap.completed_games().unwrap()),
            Some(ScoringFormat::Pt15)
        );

        let g15_deuce_21_19 = parse_score("21-19, 15-11").unwrap();
        assert_eq!(
            classify_bo3_format(g15_deuce_21_19.completed_games().unwrap()),
            Some(ScoringFormat::Pt15)
        );

        // Single-game consolation matches must be excluded
        let single21 = parse_score("21-15").unwrap();
        assert_eq!(
            classify_bo3_format(single21.completed_games().unwrap()),
            None
        );

        let single31 = parse_score("31-24").unwrap();
        assert_eq!(
            classify_bo3_format(single31.completed_games().unwrap()),
            None
        );

        // 1-1 incomplete or 3-0 invalid Bo3 excluded
        let three_wins = parse_score("21-10, 21-12, 21-14").unwrap();
        assert_eq!(
            classify_bo3_format(three_wins.completed_games().unwrap()),
            None
        );

        let one_one = parse_score("21-15, 15-21").unwrap();
        assert_eq!(
            classify_bo3_format(one_one.completed_games().unwrap()),
            None
        );
    }
}
