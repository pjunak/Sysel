//! Which backup is due, and what the app has to remember for that.
//!
//! Pure calculation. [`Schedule`](sysel_core::Schedule) knows the set times. This
//! adds what the user and past runs changed about them.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use sysel_core::config::{Id, Job};
use sysel_core::history::Record;
use sysel_core::{Config, Result, replace_file};

/// How long to wait after each failure that may go away by itself. After the
/// last one, the backup waits for its next set time.
const RETRY_AFTER: [SignedDuration; 2] =
    [SignedDuration::from_mins(5), SignedDuration::from_mins(30)];

/// A skipped run is at most a day ahead, and a day can have 25 hours.
const LONGEST_SKIP: SignedDuration = SignedDuration::from_hours(25);

/// What the app remembers when it is closed. It is stored next to the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// Nothing starts on its own while this is set.
    pub paused: bool,
    /// The new version of Sysel that the user was last told about.
    pub announced: String,
    /// When each backup was first seen in the settings.
    added: BTreeMap<Id, Timestamp>,
    /// The latest set time that needs no run any more, because there was one or
    /// because the user skipped it.
    handled: BTreeMap<Id, Timestamp>,
    /// Failed runs that will be repeated.
    retries: BTreeMap<Id, Retry>,
    /// How much data the last good run read, to estimate the next one.
    read_bytes: BTreeMap<Id, u64>,
}

/// A failed run that will be repeated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Retry {
    at: Timestamp,
    failures: usize,
}

/// How a run ended, as far as planning is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// There is a new backup, made from this much data.
    Done { read_bytes: u64 },
    /// It failed, but the same run may work later.
    TryAgain,
    /// It failed, or was stopped, and repeating it would not help.
    GiveUp,
}

impl Memory {
    /// Reads the file. If it is missing or damaged, the app starts afresh, as the
    /// history still says what has run.
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the file.
    pub fn save(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_vec_pretty(self).unwrap_or_default();
        replace_file(path, &text)
    }

    /// Notices new backups and forgets removed ones.
    ///
    /// It also forgets times that lie too far ahead. They are from a clock that was
    /// wrong, and nothing would run until then.
    pub fn follow(&mut self, jobs: &[Job], now: Timestamp) {
        let known = |id: &Id| jobs.iter().any(|job| job.id == *id);
        self.added.retain(|id, _| known(id));
        self.handled
            .retain(|id, time| known(id) && *time <= now + LONGEST_SKIP);
        self.retries
            .retain(|id, retry| known(id) && retry.at <= now + RETRY_AFTER[1]);
        self.read_bytes.retain(|id, _| known(id));
        for job in jobs {
            let added = self.added.entry(job.id.clone()).or_insert(now);
            *added = now.min(*added);
        }
    }

    /// When `job` should run next. A time that is not in the future means now.
    pub fn next(&self, plan: &Plan<'_>, job: &Job) -> Timestamp {
        if let Some(retry) = self.retries.get(&job.id) {
            return retry.at;
        }
        let ran = plan
            .records
            .iter()
            .filter(|record| record.job == job.id)
            .map(|record| record.started)
            .filter(|started| *started <= plan.now);
        let handled = self.handled.get(&job.id).copied();
        let added = self.added.get(&job.id).copied().unwrap_or(plan.now);
        plan.config
            .schedule_of(job)
            .next_run(ran.chain(handled).max(), added, plan.now, plan.zone)
    }

    /// The backup that is due, if any.
    pub fn due<'a>(&self, plan: &Plan<'a>) -> Option<&'a Job> {
        let jobs = plan.config.jobs.iter();
        jobs.map(|job| (self.next(plan, job), job))
            .filter(|(next, _)| *next <= plan.now)
            .min_by_key(|(next, _)| *next)
            .map(|(_, job)| job)
    }

    /// Notes the end of a run. Returns whether it will be repeated.
    pub fn finished(
        &mut self,
        job: &Id,
        started: Timestamp,
        now: Timestamp,
        ending: Ending,
    ) -> bool {
        // The history says so too, but it may be on a disk that is full. Without
        // this, the same backup would then start again and again.
        let handled = self.handled.entry(job.clone()).or_insert(started);
        // A run by hand must not take back a skipped one that is still ahead.
        *handled = started.max(*handled);
        let retry = self.retries.remove(job);
        match ending {
            Ending::Done { read_bytes } => {
                self.read_bytes.insert(job.clone(), read_bytes);
                false
            }
            Ending::GiveUp => false,
            Ending::TryAgain => {
                let failures = retry.map_or(0, |retry| retry.failures);
                let Some(&wait) = RETRY_AFTER.get(failures) else {
                    return false;
                };
                let retry = Retry {
                    at: now + wait,
                    failures: failures + 1,
                };
                self.retries.insert(job.clone(), retry);
                true
            }
        }
    }

    /// Whether the last run of `job` failed and will be repeated.
    pub fn will_retry(&self, job: &Id) -> bool {
        self.retries.contains_key(job)
    }

    /// How much data the last good run read.
    pub fn read_bytes(&self, job: &Id) -> Option<u64> {
        self.read_bytes.get(job).copied()
    }

    /// Whether a backup is still to come today.
    pub fn can_skip(&self, plan: &Plan<'_>) -> bool {
        let jobs = &plan.config.jobs;
        jobs.iter()
            .any(|job| self.next(plan, job) < plan.tomorrow())
    }

    /// Leaves out everything that would still run today.
    pub fn skip_today(&mut self, plan: &Plan<'_>) {
        for job in &plan.config.jobs {
            self.retries.remove(&job.id);
            loop {
                let next = self.next(plan, job);
                if next >= plan.tomorrow() || self.handled.get(&job.id) == Some(&next) {
                    break;
                }
                self.handled.insert(job.id.clone(), next);
            }
        }
    }

    /// Takes back [`skip_today`](Self::skip_today).
    pub fn unskip(&mut self, now: Timestamp) {
        self.handled.retain(|_, time| *time <= now);
    }

    /// Whether a run that is still ahead has been skipped.
    pub fn is_skipping(&self, now: Timestamp) -> bool {
        self.handled.values().any(|time| *time > now)
    }
}

/// What the plan depends on.
#[derive(Clone, Copy)]
pub struct Plan<'a> {
    pub config: &'a Config,
    pub records: &'a [Record],
    pub now: Timestamp,
    pub zone: &'a TimeZone,
}

impl Plan<'_> {
    /// Midnight at the end of today.
    fn tomorrow(&self) -> Timestamp {
        self.now
            .to_zoned_datetime(self.zone.clone())
            .tomorrow()
            .and_then(|day| day.start_of_day())
            .map_or(Timestamp::MAX, |day| day.timestamp())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Timestamp {
        format!("{text}Z").parse().unwrap()
    }

    fn config() -> Config {
        Config::from_toml(
            r#"
            version = 1
            [[jobs]]
            id = "apps"
            name = "Apps"
            destination = "C:/Backups"
            encrypt = false
            source = { kind = "local", folder = "C:/Apps" }
            "#,
        )
        .unwrap()
    }

    /// One day of the app's life. The schedule is every day at 20:00.
    struct Day {
        config: Config,
        memory: Memory,
    }

    impl Day {
        fn new() -> Self {
            let (config, mut memory) = (config(), Memory::default());
            memory.follow(&config.jobs, at("2026-12-29T10:00:00"));
            Self { config, memory }
        }

        fn plan<R>(&mut self, now: &str, use_it: impl FnOnce(&mut Memory, &Plan<'_>) -> R) -> R {
            let plan = Plan {
                config: &self.config,
                records: &[],
                now: at(now),
                zone: &TimeZone::UTC,
            };
            use_it(&mut self.memory, &plan)
        }

        #[track_caller]
        fn expect_next(&mut self, now: &str, expected: &str) {
            let next = self.plan(now, |memory, plan| memory.next(plan, &plan.config.jobs[0]));
            assert_eq!(next, at(expected), "got {next}");
        }

        fn finish(&mut self, started: &str, ending: Ending) -> bool {
            let id = self.config.jobs[0].id.clone();
            self.memory.finished(&id, at(started), at(started), ending)
        }
    }

    #[test]
    fn a_backup_is_due_at_its_time_and_then_the_next_day() {
        let mut day = Day::new();
        assert!(day.plan("2026-12-29T19:59:59", |m, p| m.due(p).is_none()));
        assert!(day.plan("2026-12-29T20:00:00", |m, p| m.due(p).is_some()));
        day.finish("2026-12-29T20:00:00", Ending::Done { read_bytes: 1 });
        day.expect_next("2026-12-29T20:05:00", "2026-12-30T20:00:00");
    }

    #[test]
    fn a_temporary_failure_is_tried_three_times_in_all() {
        let mut day = Day::new();
        assert!(day.finish("2026-12-29T20:00:00", Ending::TryAgain));
        day.expect_next("2026-12-29T20:00:01", "2026-12-29T20:05:00");
        assert!(day.finish("2026-12-29T20:05:00", Ending::TryAgain));
        day.expect_next("2026-12-29T20:05:01", "2026-12-29T20:35:00");
        assert!(!day.finish("2026-12-29T20:35:00", Ending::TryAgain));
        day.expect_next("2026-12-29T20:35:01", "2026-12-30T20:00:00");
        // The next day starts counting from the beginning.
        assert!(day.finish("2026-12-30T20:00:00", Ending::TryAgain));
    }

    #[test]
    fn other_failures_wait_for_the_next_day() {
        let mut day = Day::new();
        assert!(!day.finish("2026-12-29T20:00:00", Ending::GiveUp));
        day.expect_next("2026-12-29T20:00:01", "2026-12-30T20:00:00");
    }

    #[test]
    fn skipping_leaves_out_today_only_and_can_be_taken_back() {
        let mut day = Day::new();
        let now = "2026-12-29T12:00:00";
        assert!(day.plan(now, |m, p| m.can_skip(p)));
        day.plan(now, |m, p| m.skip_today(p));
        day.expect_next(now, "2026-12-30T20:00:00");
        assert!(day.memory.is_skipping(at(now)));
        assert!(!day.plan(now, |m, p| m.can_skip(p)));

        day.memory.unskip(at(now));
        day.expect_next(now, "2026-12-29T20:00:00");
        assert!(!day.memory.is_skipping(at(now)));
    }

    #[test]
    fn skipping_also_covers_a_missed_run_and_a_retry() {
        let mut day = Day::new();
        // Off since the 29th: that run is due, and so is the one in the evening.
        let now = "2026-12-30T12:00:00";
        day.expect_next(now, "2026-12-29T20:00:00");
        day.plan(now, |m, p| m.skip_today(p));
        day.expect_next(now, "2026-12-31T20:00:00");

        let mut day = Day::new();
        day.finish("2026-12-29T20:00:00", Ending::TryAgain);
        day.plan("2026-12-29T20:01:00", |m, p| m.skip_today(p));
        day.expect_next("2026-12-29T20:01:00", "2026-12-30T20:00:00");
    }

    #[test]
    fn a_clock_that_was_wrong_does_not_stop_the_backups() {
        let mut day = Day::new();
        let wrong = "2031-05-05T20:00:00";
        day.memory.follow(&day.config.jobs, at(wrong));
        day.finish(wrong, Ending::TryAgain);
        let record = Record {
            job: day.config.jobs[0].id.clone(),
            started: at(wrong),
            finished: at(wrong),
            result: sysel_core::history::RunResult::Stopped,
        };

        let now = at("2026-12-30T10:00:00");
        day.memory.follow(&day.config.jobs, now);
        let plan = Plan {
            config: &day.config,
            records: &[record],
            now,
            zone: &TimeZone::UTC,
        };
        let next = day.memory.next(&plan, &day.config.jobs[0]);
        assert_eq!(next, at("2026-12-29T20:00:00"));
    }

    #[test]
    fn a_removed_backup_is_forgotten() {
        let mut day = Day::new();
        day.finish("2026-12-29T20:00:00", Ending::TryAgain);
        day.memory.follow(&[], at("2026-12-29T21:00:00"));
        assert_eq!(day.memory, Memory::default());
    }

    #[test]
    fn everything_is_remembered_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.json");
        assert_eq!(Memory::load(&path), Memory::default());
        let mut day = Day::new();
        day.finish("2026-12-29T20:00:00", Ending::TryAgain);
        day.memory.paused = true;
        day.memory.save(&path).unwrap();
        assert_eq!(Memory::load(&path), day.memory);
        fs::write(&path, "{ damaged").unwrap();
        assert_eq!(Memory::load(&path), Memory::default());
    }
}
