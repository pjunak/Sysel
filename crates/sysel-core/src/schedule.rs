//! When the next backup is due.
//!
//! Pure calculation: the caller supplies the current time and starts the run.
//! Times are wall-clock times, so 20:00 stays 20:00 when the clocks change.

use std::num::NonZeroU16;

use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Span, Timestamp};
use serde::{Deserialize, Serialize};

/// How late a run may start before it counts as missed.
///
/// Covers the computer waking up a little after the set time.
const GRACE: SignedDuration = SignedDuration::from_mins(10);

/// A daily, weekly or every-few-days schedule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Schedule {
    /// Days between runs: 1 is every day, 7 is once a week.
    pub every_days: NonZeroU16,
    /// Local time of day.
    pub time: Time,
    /// Run as soon as possible if the computer was off at the set time.
    pub catch_up: bool,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            every_days: NonZeroU16::MIN,
            time: Time::constant(20, 0, 0, 0),
            catch_up: true,
        }
    }
}

impl Schedule {
    /// When the next run is due. A time that is not in the future means now.
    ///
    /// `last_start` is when the job last ran on its own or was started by hand,
    /// whether or not it succeeded. `None` means never. The first run is then due
    /// at the first set time after the job was `added`, so adding a job does not
    /// start it unexpectedly, and a computer that is always off at that time still
    /// catches up.
    #[must_use]
    pub fn next_run(
        &self,
        last_start: Option<Timestamp>,
        added: Timestamp,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Timestamp {
        let mut day = match last_start {
            Some(last_start) => add_days(
                self.slot_day_covering(last_start, zone),
                self.every_days.get(),
            ),
            None => add_days(self.slot_day_covering(added, zone), 1),
        };
        if !self.catch_up {
            while self.slot(day, zone) + GRACE < now {
                let next = add_days(day, self.every_days.get());
                if next == day {
                    break; // The calendar ends here, in the year 9999.
                }
                day = next;
            }
        }
        self.slot(day, zone)
    }

    /// The day whose slot a run started at `start` belongs to.
    ///
    /// A run at 11:00 makes up for yesterday's 20:00. It must not cancel
    /// today's.
    fn slot_day_covering(&self, start: Timestamp, zone: &TimeZone) -> Date {
        let day = start.to_zoned_datetime(zone.clone()).date();
        if start >= self.slot(day, zone) {
            day
        } else {
            day.yesterday().unwrap_or(day)
        }
    }

    /// The set time on `day`. A time that the clock change skips moves forward.
    fn slot(&self, day: Date, zone: &TimeZone) -> Timestamp {
        day.to_datetime(self.time)
            .to_zoned_datetime(zone.clone())
            .map_or(Timestamp::MAX, |zoned| zoned.timestamp())
    }
}

fn add_days(day: Date, days: u16) -> Date {
    day.saturating_add(Span::new().days(i64::from(days)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prague() -> TimeZone {
        TimeZone::get("Europe/Prague").unwrap()
    }

    /// A Prague wall-clock time as a point in time.
    fn at(text: &str) -> Timestamp {
        text.parse::<jiff::civil::DateTime>()
            .unwrap()
            .to_zoned_datetime(prague())
            .unwrap()
            .timestamp()
    }

    fn every(days: u16, catch_up: bool) -> Schedule {
        Schedule {
            every_days: NonZeroU16::new(days).unwrap(),
            catch_up,
            ..Schedule::default()
        }
    }

    #[track_caller]
    fn check(schedule: &Schedule, last: Option<&str>, now: &str, expected: &str) {
        check_added(schedule, last, now, now, expected);
    }

    #[track_caller]
    fn check_added(
        schedule: &Schedule,
        last: Option<&str>,
        added: &str,
        now: &str,
        expected: &str,
    ) {
        let next = schedule.next_run(last.map(at), at(added), at(now), &prague());
        assert_eq!(
            next,
            at(expected),
            "got {}",
            next.to_zoned_datetime(prague())
        );
    }

    #[test]
    fn a_new_job_waits_for_its_time() {
        let daily = every(1, true);
        check(&daily, None, "2026-12-30T10:00", "2026-12-30T20:00");
        check(&daily, None, "2026-12-30T21:00", "2026-12-31T20:00");
    }

    #[test]
    fn a_computer_that_is_off_at_the_set_time_still_makes_its_first_backup() {
        let (added, now) = ("2026-12-30T10:00", "2026-12-31T09:00");
        check_added(&every(1, true), None, added, now, "2026-12-30T20:00");
        check_added(&every(7, true), None, added, now, "2026-12-30T20:00");
        check_added(&every(1, false), None, added, now, "2026-12-31T20:00");
    }

    #[test]
    fn a_run_on_time_is_followed_by_the_next_day() {
        check(
            &every(1, true),
            Some("2026-12-29T20:00:01"),
            "2026-12-29T20:05",
            "2026-12-30T20:00",
        );
    }

    #[test]
    fn a_missed_run_is_due_at_once_and_does_not_replace_the_next_one() {
        let daily = every(1, true);
        // Off since the evening of the 24th: the slot has passed, so it is due.
        check(
            &daily,
            Some("2026-12-23T20:00"),
            "2026-12-25T11:12",
            "2026-12-24T20:00",
        );
        // Caught up at 11:12. The 25th still gets its own run.
        check(
            &daily,
            Some("2026-12-25T11:12"),
            "2026-12-25T11:20",
            "2026-12-25T20:00",
        );
    }

    #[test]
    fn without_catching_up_a_missed_run_is_skipped() {
        let daily = every(1, false);
        check(
            &daily,
            Some("2026-12-23T20:00"),
            "2026-12-25T11:12",
            "2026-12-25T20:00",
        );
        // A few minutes late still counts as on time.
        check(
            &daily,
            Some("2026-12-23T20:00"),
            "2026-12-24T20:05",
            "2026-12-24T20:00",
        );
    }

    #[test]
    fn longer_intervals_count_from_the_last_run() {
        check(
            &every(7, true),
            Some("2026-12-20T20:00"),
            "2026-12-21T08:00",
            "2026-12-27T20:00",
        );
        check(
            &every(7, false),
            Some("2026-12-01T20:00"),
            "2026-12-21T08:00",
            "2026-12-22T20:00",
        );
    }

    #[test]
    fn the_clock_change_keeps_the_local_time() {
        // Central Europe leaves summer time on 25 October 2026.
        check(
            &every(1, true),
            Some("2026-10-24T20:00"),
            "2026-10-25T08:00",
            "2026-10-25T20:00",
        );
    }
}
