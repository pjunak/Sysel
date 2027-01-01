//! Which old backups to keep.
//!
//! The rules count *backups*, not days on the calendar. If nothing has succeeded
//! for a month, the newest backups are still kept, however old they are. Deleting
//! purely by age would throw away the last good copy exactly when it is needed.

use std::collections::BTreeSet;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

/// How many backups to keep.
///
/// "7 daily" keeps the last backup of each of the 7 most recent days that have
/// one, and likewise for weeks and months. One backup can fill several places.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Retention {
    /// Days to keep a backup for.
    pub daily: u16,
    /// Weeks, starting on Monday, to keep a backup for.
    pub weekly: u16,
    /// Months to keep a backup for.
    pub monthly: u16,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            daily: 7,
            weekly: 4,
            monthly: 12,
        }
    }
}

impl Retention {
    /// Returns the backups that the rules keep. The newest is always among them.
    #[must_use]
    pub fn keep(&self, backups: &[Timestamp], zone: &TimeZone) -> BTreeSet<Timestamp> {
        let mut newest_first = backups.to_vec();
        newest_first.sort_unstable_by(|a, b| b.cmp(a));

        let mut kept: BTreeSet<Timestamp> = newest_first.first().copied().into_iter().collect();
        let day = |time: Timestamp| time.to_zoned_datetime(zone.clone()).date();
        let week = |date: Date| (date.iso_week_date().year(), date.iso_week_date().week());

        keep_latest_of_each(&newest_first, self.daily, day, &mut kept);
        keep_latest_of_each(&newest_first, self.weekly, |t| week(day(t)), &mut kept);
        keep_latest_of_each(
            &newest_first,
            self.monthly,
            |t| day(t).first_of_month(),
            &mut kept,
        );
        kept
    }
}

/// Keeps the newest backup of each of the `limit` most recent periods.
fn keep_latest_of_each<P: PartialEq>(
    newest_first: &[Timestamp],
    limit: u16,
    period_of: impl Fn(Timestamp) -> P,
    kept: &mut BTreeSet<Timestamp>,
) {
    let mut remaining = limit;
    let mut previous = None;
    for &backup in newest_first {
        let period = Some(period_of(backup));
        if period == previous {
            continue;
        }
        if remaining == 0 {
            return;
        }
        remaining -= 1;
        kept.insert(backup);
        previous = period;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Timestamp {
        format!("{text}Z").parse().unwrap()
    }

    fn keep(retention: &Retention, backups: &[&str]) -> Vec<String> {
        let times: Vec<_> = backups.iter().map(|text| at(text)).collect();
        retention
            .keep(&times, &TimeZone::UTC)
            .into_iter()
            .map(|time| time.strftime("%m-%dT%H").to_string())
            .collect()
    }

    const DAILY_ONLY: Retention = Retention {
        daily: 2,
        weekly: 0,
        monthly: 0,
    };

    #[test]
    fn only_the_last_backup_of_a_day_is_kept() {
        let backups = [
            "2026-12-28T20:00:00",
            "2026-12-29T09:00:00",
            "2026-12-29T20:00:00",
            "2026-12-30T20:00:00",
        ];
        assert_eq!(keep(&DAILY_ONLY, &backups), ["12-29T20", "12-30T20"]);
    }

    #[test]
    fn old_backups_survive_when_there_are_no_new_ones() {
        let backups = ["2020-01-01T20:00:00", "2020-01-02T20:00:00"];
        assert_eq!(keep(&DAILY_ONLY, &backups), ["01-01T20", "01-02T20"]);
    }

    #[test]
    fn the_newest_is_kept_even_if_every_rule_is_zero() {
        let nothing = Retention {
            daily: 0,
            weekly: 0,
            monthly: 0,
        };
        let backups = ["2026-12-29T20:00:00", "2026-12-30T20:00:00"];
        assert_eq!(keep(&nothing, &backups), ["12-30T20"]);
        assert!(keep(&nothing, &[]).is_empty());
    }

    #[test]
    fn a_year_of_daily_backups_shrinks_to_the_default_rules() {
        let start = at("2026-01-01T20:00:00");
        let year: Vec<_> = (0..365)
            .map(|day| start + jiff::SignedDuration::from_hours(24 * day))
            .collect();
        let kept = Retention::default().keep(&year, &TimeZone::UTC);
        // 7 days + 4 weeks + 12 months, less those that fill several places.
        assert!((18..=23).contains(&kept.len()), "kept {}", kept.len());
        assert!(kept.contains(&at("2026-01-31T20:00:00")), "January is kept");
    }

    #[test]
    fn a_week_can_span_two_years() {
        let weekly = Retention {
            daily: 0,
            weekly: 2,
            monthly: 0,
        };
        // 31 December 2026 and 1 January 2027 are in the same week.
        let backups = [
            "2026-12-24T20:00:00",
            "2026-12-31T20:00:00",
            "2027-01-01T20:00:00",
        ];
        assert_eq!(keep(&weekly, &backups), ["12-24T20", "01-01T20"]);
    }
}
