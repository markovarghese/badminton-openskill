//! Benefit of the doubt for players who might still be U11.
//!
//! `16feathers.org` lists the earliest birth year that fits the age groups a player entered, so
//! a player who entered U11 in 2026 is listed as 2016 but may have been born in 2017 or later.

/// One USAB tournament entry of a player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JuniorEntry<'a> {
    pub year: i32,
    pub age_group: &'a str,
    pub tournament_type: Option<&'a str>,
}

impl JuniorEntry<'_> {
    fn is_u11_or_younger(&self) -> bool {
        matches!(self.age_group, "U9" | "U11")
    }

    /// Players must turn at least 9 in the year of an ORC or Junior Nationals. OLCs and some
    /// CRCs have no minimum age, and U9 events are exempt.
    fn requires_age_nine(&self) -> bool {
        matches!(self.tournament_type, Some("ORC" | "JN")) && self.age_group != "U9"
    }
}

/// Whether a player listed as born in `est_birth_year` could really be a year younger, and so
/// still be U11 in the year they would otherwise turn 11. Two things rule that out:
/// - an ORC or Junior Nationals in a year when a younger player would not have turned 9
/// - entering only older age groups in the year they would turn 11
pub fn may_still_be_u11(est_birth_year: i32, entries: &[JuniorEntry<'_>]) -> bool {
    let turning_11 = || entries.iter().filter(|e| e.year == est_birth_year + 11);
    let too_old = entries
        .iter()
        .any(|e| e.requires_age_nine() && e.year <= est_birth_year + 9);
    let moved_up = turning_11().next().is_some() && !turning_11().any(|e| e.is_u11_or_younger());

    entries.iter().any(|e| e.is_u11_or_younger()) && !too_old && !moved_up
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entries as `(year, tournament type, age group)` for a player listed as born in 2016.
    fn listed_2016(entries: &[(i32, &str, &str)]) -> bool {
        let entries: Vec<_> = entries
            .iter()
            .map(|&(year, tournament_type, age_group)| JuniorEntry {
                year,
                age_group,
                tournament_type: Some(tournament_type),
            })
            .collect();
        may_still_be_u11(2016, &entries)
    }

    #[test]
    fn unproven_u11_players_get_the_benefit_of_the_doubt() {
        assert!(listed_2016(&[(2026, "OLC", "U11")]));
        // A first ORC or Nationals in 2026 fits both 2016 and 2017.
        assert!(listed_2016(&[
            (2025, "CRC", "U11"),
            (2026, "ORC", "U11"),
            (2026, "JN", "U11"),
        ]));
        // Playing up does not prove an older age.
        assert!(listed_2016(&[(2026, "OLC", "U11"), (2026, "OLC", "U13")]));
    }

    #[test]
    fn minimum_age_events_prove_the_listed_year() {
        for kind in ["ORC", "JN"] {
            assert!(!listed_2016(&[(2025, kind, "U11"), (2026, "OLC", "U11")]));
        }
        assert!(!listed_2016(&[(2025, "ORC", "U13"), (2026, "OLC", "U11")]));
        // No minimum age applies to these.
        assert!(listed_2016(&[(2025, "OLC", "U11"), (2026, "OLC", "U11")]));
        assert!(listed_2016(&[(2025, "ORC", "U9"), (2026, "OLC", "U11")]));
    }

    #[test]
    fn entering_only_older_groups_in_the_turnover_year_ends_it() {
        assert!(!listed_2016(&[(2026, "OLC", "U11"), (2027, "OLC", "U13")]));
        assert!(listed_2016(&[
            (2026, "OLC", "U11"),
            (2027, "OLC", "U13"),
            (2027, "OLC", "U11"),
        ]));
    }

    #[test]
    fn players_without_u11_entries_keep_their_listed_year() {
        assert!(!listed_2016(&[]));
        assert!(!listed_2016(&[(2026, "OLC", "U13")]));
    }
}
