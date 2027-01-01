use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::America::Chicago;

/// Calendar date in US Central Time (`America/Chicago`) at the instant `dt`,
/// accounting for CST (`UTC-6`) and CDT (`UTC-5`).
pub fn us_central_date(dt: DateTime<Utc>) -> NaiveDate {
    dt.with_timezone(&Chicago).date_naive()
}

/// Today's calendar date in US Central Time. This is the boundary for
/// age-group rollovers; live ratings use the latest match date, and audit timestamps stay in UTC.
pub fn us_central_today() -> NaiveDate {
    us_central_date(Utc::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    fn central(rfc3339: &str) -> String {
        us_central_date(rfc3339.parse::<DateTime<Utc>>().unwrap()).to_string()
    }

    #[test]
    fn converts_across_utc_midnight_in_standard_time() {
        assert_eq!(central("2027-01-01T02:00:00Z"), "2026-12-31");
        assert_eq!(central("2027-01-01T05:59:59Z"), "2026-12-31");
        assert_eq!(central("2027-01-01T06:00:00Z"), "2027-01-01");
    }

    #[test]
    fn converts_across_utc_midnight_in_daylight_time() {
        assert_eq!(central("2026-07-15T04:59:59Z"), "2026-07-14");
        assert_eq!(central("2026-07-15T05:00:00Z"), "2026-07-15");
    }

    #[test]
    fn age_group_rolls_over_at_central_midnight() {
        let player = crate::Player {
            player_id: 1,
            usab_id: None,
            club_player_key: None,
            international_key: None,
            name: "Junior".into(),
            gender: None,
            clubs: vec![],
            states: vec![],
            est_birth_year: Some(2016),
            country: None,
            is_international: false,
            is_inactive: false,
            is_alumni: false,
            last_synced_at: None,
        };
        let group_at = |ts: &str| {
            let date = us_central_date(ts.parse::<DateTime<Utc>>().unwrap());
            player.derived_age_group(date.year())
        };
        assert_eq!(group_at("2027-01-01T02:00:00Z"), "U11");
        assert_eq!(group_at("2027-01-01T06:00:00Z"), "U13");
    }
}
