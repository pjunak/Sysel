//! Which backup is due, and what the app has to remember for that.
//!
//! Pure calculation. [`Schedule`](sysel_core::Schedule) knows the set times. This
//! adds what the user and past runs changed about them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use sysel_core::config::{Id, Job};
use sysel_core::history::{Record, RunResult};
use sysel_core::{Config, Result, replace_file};

/// How long to wait after each failure that may go away by itself. After the
/// last one, the backup waits for its next set time.
const RETRY_AFTER: [SignedDuration; 2] =
    [SignedDuration::from_mins(5), SignedDuration::from_mins(30)];

/// How long to wait after each failed upload. The last one applies from then on. An
/// upload disturbs nobody and goes on where it stopped, so this never gives up.
const SEND_AGAIN_AFTER: [SignedDuration; 3] = [
    SignedDuration::from_mins(5),
    SignedDuration::from_mins(30),
    SignedDuration::from_hours(6),
];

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
    /// What became of the newest backup on its way to Google Drive.
    transfers: BTreeMap<Id, Transfer>,
}

/// An upload to Google Drive that has ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transfer {
    /// The backup, as the history calls it.
    pub archive: PathBuf,
    #[serde(flatten)]
    pub result: TransferResult,
}

/// How an upload ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "lowercase")]
pub enum TransferResult {
    /// It is there, undamaged.
    Done {
        /// Why older copies could not be deleted there.
        cleanup_error: Option<String>,
    },
    /// The user stopped it.
    Stopped,
    Failed {
        reason: String,
        failures: usize,
        /// When to try again. Missing if the user has to do something first.
        again: Option<Timestamp>,
    },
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

/// How an upload ended, as far as planning is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferEnd {
    Done {
        cleanup_error: Option<String>,
    },
    Stopped,
    Failed {
        reason: String,
        /// When that was, if the same may work later.
        at: Option<Timestamp>,
    },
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
        self.transfers.retain(|id, transfer| {
            if let TransferResult::Failed { again, .. } = &mut transfer.result {
                *again = again.map(|again| again.min(now + SEND_AGAIN_AFTER[2]));
            }
            known(id)
        });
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

    /// The newest backup of `job` that belongs on Google Drive, and what became of it.
    pub fn transfer<'a>(
        &'a self,
        plan: &Plan<'a>,
        job: &Job,
    ) -> Option<(&'a Path, Option<&'a TransferResult>)> {
        job.google_drive?;
        let archive = plan.records.iter().rev().find_map(|record| {
            let RunResult::Done { archive, .. } = &record.result else {
                return None;
            };
            (record.job == job.id).then_some(archive)
        })?;
        // After a change of the settings, the next backup is the first to go there.
        let encrypted = archive.extension().is_some_and(|kind| kind == "age");
        if !encrypted || archive.parent() != Some(&job.destination) {
            return None;
        }
        let transfer = self.transfers.get(&job.id);
        let result = transfer
            .filter(|transfer| transfer.archive == *archive)
            .map(|transfer| &transfer.result);
        Some((archive, result))
    }

    /// When the newest backup of `job` should go to Google Drive, unless it is there.
    pub fn next_transfer(&self, plan: &Plan<'_>, job: &Job) -> Option<Timestamp> {
        match self.transfer(plan, job)?.1 {
            None => Some(plan.now),
            Some(TransferResult::Failed { again, .. }) => *again,
            Some(_) => None,
        }
    }

    /// Notes the end of an upload. Returns whether the user should hear about it.
    pub fn transferred(&mut self, job: &Id, archive: &Path, end: TransferEnd) -> bool {
        let before = self.transfers.get(job).filter(|old| old.archive == archive);
        let failures = match before.map(|before| &before.result) {
            Some(TransferResult::Failed { failures, .. }) => failures + 1,
            _ => 1,
        };
        let (result, is_news) = match end {
            TransferEnd::Done { cleanup_error } => (TransferResult::Done { cleanup_error }, false),
            TransferEnd::Stopped => (TransferResult::Stopped, false),
            TransferEnd::Failed { reason, at } => {
                let wait = SEND_AGAIN_AFTER[failures.min(SEND_AGAIN_AFTER.len()) - 1];
                let result = TransferResult::Failed {
                    reason,
                    failures,
                    again: at.map(|at| at + wait),
                };
                (result, at.is_none() || failures == SEND_AGAIN_AFTER.len())
            }
        };
        let transfer = Transfer {
            archive: archive.to_owned(),
            result,
        };
        self.transfers.insert(job.clone(), transfer);
        is_news
    }

    /// Makes uploads that did not work due again: that of `job`, or all. Returns
    /// whose they are.
    pub fn transfer_again(&mut self, job: Option<&Id>) -> Vec<Id> {
        let again = self.transfers.extract_if(.., |id, transfer| {
            !matches!(transfer.result, TransferResult::Done { .. })
                && job.is_none_or(|job| job == id)
        });
        again.map(|(id, _)| id).collect()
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
            result: RunResult::Stopped,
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

    /// A day on which a backup was made that belongs on Google Drive.
    fn day_with_a_backup(archive: &str) -> (Day, Vec<Record>) {
        let mut day = Day::new();
        day.config.jobs[0].google_drive = Some(sysel_core::config::GoogleDrive::Copy);
        let record = Record {
            job: day.config.jobs[0].id.clone(),
            started: at("2026-12-29T20:00:00"),
            finished: at("2026-12-29T20:03:00"),
            result: RunResult::Done {
                archive: archive.into(),
                size: 1,
                files: 1,
                databases: 0,
                skipped: 0,
                skipped_files: Vec::new(),
                warnings: Vec::new(),
                cleanup_error: None,
            },
        };
        (day, vec![record])
    }

    #[test]
    fn an_upload_is_tried_until_it_works_and_then_never_again() {
        let archive = "C:/Backups/apps_1.tar.zst.age";
        let (mut day, records) = day_with_a_backup(archive);
        let id = day.config.jobs[0].id.clone();
        let next = |day: &Day, now: &str| {
            let plan = Plan {
                config: &day.config,
                records: &records,
                now: at(now),
                zone: &TimeZone::UTC,
            };
            day.memory.next_transfer(&plan, &day.config.jobs[0])
        };
        let fail = |day: &mut Day, now: &str| {
            let end = TransferEnd::Failed {
                reason: "no answer".into(),
                at: Some(at(now)),
            };
            day.memory.transferred(&id, Path::new(archive), end)
        };
        let start = "2026-12-29T20:03:00";
        assert_eq!(next(&day, start), Some(at(start)));
        assert!(!fail(&mut day, start));
        assert_eq!(next(&day, start), Some(at("2026-12-29T20:08:00")));
        assert!(!fail(&mut day, start));
        // The user hears about it once, but Sysel goes on.
        assert!(fail(&mut day, start));
        assert!(!fail(&mut day, start));
        assert_eq!(next(&day, start), Some(at("2026-12-30T02:03:00")));

        assert_eq!(day.memory.transfer_again(None), std::slice::from_ref(&id));
        assert_eq!(next(&day, start), Some(at(start)));
        let done = TransferEnd::Done {
            cleanup_error: None,
        };
        day.memory.transferred(&id, Path::new(archive), done);
        assert!(day.memory.transfer_again(Some(&id)).is_empty());
        assert_eq!(next(&day, "2027-01-05T20:03:00"), None);
    }

    #[test]
    fn only_encrypted_backups_in_the_present_folder_are_sent() {
        for (archive, expected) in [
            ("C:/Backups/apps_1.tar.zst.age", true),
            ("C:/Backups/apps_1.tar.zst", false),
            ("D:/Old/apps_1.tar.zst.age", false),
        ] {
            let (day, records) = day_with_a_backup(archive);
            let plan = Plan {
                config: &day.config,
                records: &records,
                now: at("2026-12-29T20:03:00"),
                zone: &TimeZone::UTC,
            };
            let next = day.memory.next_transfer(&plan, &day.config.jobs[0]);
            assert_eq!(next.is_some(), expected, "{archive}");
        }
    }

    #[test]
    fn everything_is_remembered_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.json");
        assert_eq!(Memory::load(&path), Memory::default());
        let mut day = Day::new();
        day.finish("2026-12-29T20:00:00", Ending::TryAgain);
        day.memory.paused = true;
        let failed = TransferEnd::Failed {
            reason: "no answer".into(),
            at: Some(at("2026-12-29T20:00:00")),
        };
        let id = day.config.jobs[0].id.clone();
        day.memory.transferred(&id, Path::new("a"), failed);
        day.memory.save(&path).unwrap();
        assert_eq!(Memory::load(&path), day.memory);
        fs::write(&path, "{ damaged").unwrap();
        assert_eq!(Memory::load(&path), Memory::default());
    }
}
