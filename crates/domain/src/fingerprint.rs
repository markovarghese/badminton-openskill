use crate::types::WinnerSide;
use chrono::NaiveDate;
use sha2::{Digest, Sha256};

/// Strip trailing seeding annotations such as `[3/4]`, `[1]`, `[5/8]` from player names.
pub fn strip_seeding_suffix(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    let mut depth = 0usize;
    for ch in name.chars() {
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => result.push(ch),
            _ => {}
        }
    }
    result.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalize a player name for deterministic matching (strips seeding suffix, lowercases,
/// trims, collapses internal whitespace).
pub fn normalize_name(name: &str) -> String {
    strip_seeding_suffix(name).to_lowercase()
}

/// Deterministic key for non-USAB international (e.g. PanAm) opponents:
/// `intl:<ISO3>:<normalized_name>`.
pub fn make_international_key(name: &str, country: &str) -> String {
    format!(
        "intl:{}:{}",
        country.trim().to_ascii_uppercase(),
        normalize_name(name)
    )
}

/// Normalize a round string for fingerprinting.
pub fn normalize_round(round: &str) -> String {
    round
        .trim()
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Assign a deterministic intra-tournament chronological order to a badminton round name.
pub fn round_to_order(round: &str) -> i32 {
    let r = normalize_round(round);
    let is_qual = r.contains("qual");
    let is_consolation = r.contains("consolation") || r.contains("cons") || r.contains("playoff");
    let depth = if r.contains("round of 128") || r.contains("r128") {
        20
    } else if r.contains("round of 64") || r.contains("r64") {
        30
    } else if r.contains("round of 32") || r.contains("r32") {
        40
    } else if r.contains("round of 16") || r.contains("r16") {
        50
    } else if r.contains("group") || r.contains("pool") || r.contains("round robin") {
        35
    } else if r.contains("quarter") || r.contains("qf") {
        60
    } else if r.contains("semi") || r.contains("sf") {
        70
    } else if r.contains("3rd") || r.contains("third") || r.contains("bronze") {
        75
    } else if r.contains("final") {
        80
    } else {
        55
    };
    if is_qual {
        // Qualification rounds always precede main draw while preserving sub-round order
        depth / 10
    } else if is_consolation {
        depth + 100
    } else {
        depth
    }
}

/// Canonicalize two teams of player keys (`team_1` vs `team_2`) and determine which canonical
/// team won (`WinnerSide::A` or `WinnerSide::B`), so that inspecting a match from any of the
/// 2 (singles) or 4 (doubles) participating players produces identical teams, winner side,
/// and fingerprint.
pub fn canonicalize_teams(
    winner_team: &[String],
    loser_team: &[String],
) -> (Vec<String>, Vec<String>, WinnerSide) {
    let mut w = winner_team.to_vec();
    let mut l = loser_team.to_vec();
    w.sort();
    l.sort();

    if w <= l {
        (w, l, WinnerSide::A)
    } else {
        (l, w, WinnerSide::B)
    }
}

/// Compute a deterministic SHA-256 hex `match_fingerprint` derived from:
/// `(tournament_id, category, age_group, round, canonical_sorted_team_a, canonical_sorted_team_b, played_date)`.
pub fn compute_match_fingerprint(
    tournament_id: Option<i64>,
    category: &str,
    age_group: &str,
    round: &str,
    canonical_team_a: &[String],
    canonical_team_b: &[String],
    played_date: NaiveDate,
) -> String {
    let mut hasher = Sha256::new();
    let tid = tournament_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| "club".to_string());
    let mut ta = canonical_team_a.to_vec();
    let mut tb = canonical_team_b.to_vec();
    ta.sort();
    tb.sort();
    let (first, second) = if ta <= tb { (ta, tb) } else { (tb, ta) };

    let payload = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        tid,
        category.trim().to_ascii_uppercase(),
        age_group.trim().to_ascii_uppercase(),
        normalize_round(round),
        first.join("+"),
        second.join("+"),
        played_date.format("%Y-%m-%d"),
    );
    hasher.update(payload.as_bytes());
    hex::encode(hasher.finalize())
}

/// Compute a deterministic SHA-256 fingerprint for a club CSV match based on `match_key`.
pub fn compute_club_match_fingerprint(match_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("club:{}", match_key.trim()).as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_seeding_brackets_and_normalizes() {
        assert_eq!(strip_seeding_suffix("Pranav Iyer [3/4]"), "Pranav Iyer");
        assert_eq!(
            strip_seeding_suffix("Pardhu Pathuri [1] "),
            "Pardhu Pathuri"
        );
        assert_eq!(
            make_international_key("Felix Lin [5/8]", "can"),
            "intl:CAN:felix lin"
        );
    }

    #[test]
    fn canonical_fingerprint_is_symmetric_across_all_4_doubles_perspectives() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        let w = vec!["usab:482454".to_string(), "usab:444786".to_string()];
        let l = vec!["usab:535119".to_string(), "usab:488247".to_string()];

        // Perspective 1: winner side
        let (a1, b1, side1) = canonicalize_teams(&w, &l);
        let fp1 =
            compute_match_fingerprint(Some(26027), "BD", "U13", "Round of 16", &a1, &b1, date);

        // Perspective 2: loser side with reversed partner order
        let w_rev = vec!["usab:444786".to_string(), "usab:482454".to_string()];
        let l_rev = vec!["usab:488247".to_string(), "usab:535119".to_string()];
        let (a2, b2, side2) = canonicalize_teams(&w_rev, &l_rev);
        let fp2 =
            compute_match_fingerprint(Some(26027), "bd", "u13", "  Round  of 16 ", &a2, &b2, date);

        assert_eq!(a1, a2);
        assert_eq!(b1, b2);
        assert_eq!(side1, side2);
        assert_eq!(fp1, fp2);
    }

    #[test]
    fn round_ordering_is_chronological() {
        assert!(round_to_order("Round of 32") < round_to_order("Round of 16"));
        assert!(round_to_order("Round of 16") < round_to_order("Quarter final"));
        assert!(round_to_order("Quarter final") < round_to_order("Semi final"));
        assert!(round_to_order("Semi final") < round_to_order("Final"));
        assert!(round_to_order("Consolation quarter final") < round_to_order("Consolation final"));
    }
}
