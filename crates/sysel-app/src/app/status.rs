//! What the tray and the window say about the app, in words.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::Serialize;
use sysel_core::Progress;
use sysel_core::config::{GoogleDrive, Id, Job};
use sysel_core::disk::size_text;
use sysel_core::history::RunResult;

use super::plan::{Memory, Plan, TransferResult};

/// Decides the look of the tray icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    #[default]
    Asleep,
    Working,
    Paused,
    Problem,
}

/// The state of the app, ready to show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub mood: Mood,
    pub title: String,
    pub detail: String,
    /// How far the running backup is, if that can be estimated.
    pub percent: Option<u8>,
    /// The backup that is running.
    pub working: Option<Id>,
    /// Whether there is anything to back up.
    pub ready: bool,
    pub paused: bool,
    /// Whether today's run has been skipped, and whether it could be.
    pub skipping: bool,
    pub can_skip: bool,
    /// The newest backup of each job that belongs on Google Drive.
    pub transfers: Vec<Transfer>,
}

/// Whether the newest backup of a job is on Google Drive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Transfer {
    pub job: Id,
    pub state: TransferState,
    /// What went wrong, as a sentence.
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferState {
    Waiting,
    Done,
    Stopped,
    Failed,
}

/// The backup that is running.
#[derive(Clone, Debug)]
pub struct Working {
    pub job: Id,
    pub name: String,
    /// Whether the backup is finished and on its way to Google Drive.
    pub sending: bool,
    pub step: Step,
}

/// [`Progress`] in a form that can be kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Step {
    #[default]
    Starting,
    Copying {
        bytes: u64,
        folder: String,
    },
    Checking {
        bytes: u64,
        total: u64,
    },
    Uploading {
        bytes: u64,
        total: u64,
    },
    Downloading {
        bytes: u64,
        total: u64,
    },
}

impl Step {
    /// Passes progress on, but only a few times a second.
    pub fn sender(mut send: impl FnMut(Self)) -> impl FnMut(Progress<'_>) {
        let mut is_time = every_moment();
        move |progress| {
            if is_time() {
                send(progress.into());
            }
        }
    }

    /// The same for steps.
    pub fn sometimes(mut send: impl FnMut(Self)) -> impl FnMut(Self) {
        let mut is_time = every_moment();
        move |step| {
            if is_time() {
                send(step);
            }
        }
    }
}

/// Says yes only a few times a second.
fn every_moment() -> impl FnMut() -> bool {
    const EVERY: Duration = Duration::from_millis(300);
    let mut last: Option<Instant> = None;
    move || {
        let is_time = last.is_none_or(|last| last.elapsed() >= EVERY);
        if is_time {
            last = Some(Instant::now());
        }
        is_time
    }
}

impl From<Progress<'_>> for Step {
    fn from(progress: Progress<'_>) -> Self {
        match progress {
            Progress::Copying { bytes, folder } => Self::Copying {
                bytes,
                folder: folder.to_owned(),
            },
            Progress::Checking { bytes, total } => Self::Checking { bytes, total },
            _ => Self::Starting,
        }
    }
}

impl Status {
    /// Nothing works until the user has repaired a file.
    pub fn broken(error: &sysel_core::Error) -> Self {
        Self {
            mood: Mood::Problem,
            title: "Sysel cannot make backups".into(),
            detail: sentence(&error.to_string()),
            ..Self::default()
        }
    }

    /// Describes the current state. `waiting` is a backup that is due, but has to
    /// wait for a full-screen program.
    pub fn new(
        plan: &Plan<'_>,
        memory: &Memory,
        working: Option<&Working>,
        waiting: Option<&Job>,
    ) -> Self {
        let mut status = Self {
            ready: !plan.config.jobs.is_empty(),
            paused: memory.paused,
            skipping: memory.is_skipping(plan.now),
            can_skip: memory.can_skip(plan),
            transfers: transfers(plan, memory),
            ..Self::default()
        };
        if let Some(working) = working {
            status.describe_work(working, memory.read_bytes(&working.job));
        } else if !status.ready {
            status.title = "No backups set up yet".into();
            status.detail = "Set up the first one to get started.".into();
        } else {
            status.describe_rest(plan, memory, waiting);
        }
        status
    }

    fn describe_work(&mut self, working: &Working, expected: Option<u64>) {
        self.mood = Mood::Working;
        self.working = Some(working.job.clone());
        self.title = if working.sending {
            format!("Uploading {} to Google Drive", working.name)
        } else {
            format!("Backing up {}", working.name)
        };
        self.detail = match &working.step {
            Step::Starting => "Starting.".into(),
            Step::Copying { bytes, folder } => {
                let what = if folder.is_empty() {
                    "files"
                } else {
                    folder.as_str()
                };
                let expected = expected.filter(|expected| expected > bytes);
                self.percent = expected.and_then(|expected| percent(*bytes, expected));
                match expected {
                    Some(expected) => format!(
                        "Copying {what}. {} of about {}, then a check of the finished file.",
                        size_text(*bytes),
                        size_text(expected)
                    ),
                    None => format!("Copying {what}. {} so far.", size_text(*bytes)),
                }
            }
            Step::Checking { bytes, total } => {
                self.percent = percent(*bytes, *total);
                "Checking the finished file.".into()
            }
            Step::Uploading { bytes, total } | Step::Downloading { bytes, total } => {
                self.percent = percent(*bytes, *total);
                format!("{} of {}.", size_text(*bytes), size_text(*total))
            }
        };
    }

    fn describe_rest(&mut self, plan: &Plan<'_>, memory: &Memory, waiting: Option<&Job>) {
        let jobs = &plan.config.jobs;
        let failed = jobs.iter().find_map(|job| {
            let last = plan.records.iter().rfind(|record| record.job == job.id)?;
            match &last.result {
                RunResult::Failed { reason } => Some((job, reason)),
                _ => None,
            }
        });
        let next = jobs.iter().map(|job| memory.next(plan, job)).min();
        let next = next.map_or(String::new(), |next| when_due(next, plan));
        let last = last_good(plan, None);
        let never = jobs
            .iter()
            .find(|job| newest_good(plan, Some(&job.id)).is_none());

        if let Some((job, reason)) = failed {
            self.mood = Mood::Problem;
            self.title = format!("{} was not backed up", job.name);
            let next = if memory.will_retry(&job.id) {
                format!("Sysel tries again {next}.")
            } else if memory.paused {
                "Sysel is paused.".into()
            } else {
                format!("The next run is {next}.")
            };
            self.detail = format!(
                "{} {} {next}",
                sentence(reason),
                last_good(plan, Some(&job.id))
            );
        } else if let Some((job, reason, again)) = unsent(plan, memory) {
            self.mood = Mood::Problem;
            self.title = format!("{} is not on Google Drive", job.name);
            let again = again.map_or(String::new(), |again| {
                let time = if again <= plan.now {
                    "soon".into()
                } else {
                    when(again, plan.now, plan.zone)
                };
                format!(" Sysel tries again {time}.")
            });
            self.detail = format!("{} {}{again}", sentence(reason), kept_here(job));
        } else if memory.paused {
            self.title = "Paused".into();
            self.detail = format!("Nothing starts until you continue. {last}");
        } else if let Some(job) = waiting {
            self.title = "Waiting for a full-screen program".into();
            self.detail = format!("{} starts when it is closed. {last}", job.name);
        } else if let Some(job) = never {
            self.title = format!("{} has no backup yet", job.name);
            let first = when_due(memory.next(plan, job), plan);
            self.detail = format!("The first one starts {first}.");
        } else if let Some((time, skipped)) = newest_good(plan, None) {
            self.title = "Your files are backed up".into();
            let time = when(time, plan.now, plan.zone);
            self.detail = format!("Last backup {time}, next one {next}.");
            if skipped > 0 {
                let files = if skipped == 1 { "file" } else { "files" };
                self.detail += &format!(" {skipped} {files} could not be read.");
            }
        }
        let is_fine = self.mood != Mood::Problem;
        if memory.paused || (waiting.is_some() && is_fine) {
            self.mood = Mood::Paused;
        }
    }
}

fn transfers(plan: &Plan<'_>, memory: &Memory) -> Vec<Transfer> {
    let transfers = plan.config.jobs.iter().filter_map(|job| {
        let (state, problem) = match memory.transfer(plan, job)?.1 {
            None => (TransferState::Waiting, None),
            Some(TransferResult::Stopped) => (TransferState::Stopped, None),
            Some(TransferResult::Failed { reason, .. }) => {
                (TransferState::Failed, Some(sentence(reason)))
            }
            Some(TransferResult::Done { cleanup_error }) => (
                TransferState::Done,
                cleanup_error.as_ref().map(|error| {
                    format!("Old copies there could not be deleted. {}", sentence(error))
                }),
            ),
        };
        Some(Transfer {
            job: job.id.clone(),
            state,
            problem,
        })
    });
    transfers.collect()
}

/// The first backup whose upload failed, why, and when it will be repeated.
fn unsent<'a>(
    plan: &Plan<'a>,
    memory: &'a Memory,
) -> Option<(&'a Job, &'a str, Option<Timestamp>)> {
    plan.config.jobs.iter().find_map(|job| {
        let TransferResult::Failed { reason, again, .. } = memory.transfer(plan, job)?.1? else {
            return None;
        };
        Some((job, reason.as_str(), *again))
    })
}

/// A sentence about what there is of a backup that is not on Google Drive.
pub fn kept_here(job: &Job) -> &'static str {
    match job.google_drive {
        Some(GoogleDrive::Only) => "It is safe on this PC for now.",
        _ => "The copy in the folder is fine.",
    }
}

/// A sentence about the last good backup, of one job or of any.
pub fn last_good(plan: &Plan<'_>, job: Option<&Id>) -> String {
    let Some((time, skipped)) = newest_good(plan, job) else {
        return "There is no good backup yet.".into();
    };
    let time = when(time, plan.now, plan.zone);
    if skipped > 0 {
        format!("The last good backup is from {time}, without {skipped} unreadable files.")
    } else {
        format!("The last good backup is from {time}.")
    }
}

/// When the last good backup ended, of one job or of any, and how many files it
/// could not read.
fn newest_good(plan: &Plan<'_>, job: Option<&Id>) -> Option<(Timestamp, u64)> {
    let records = plan.records.iter().rev().filter(|record| {
        job.is_none_or(|job| record.job == *job)
            && plan.config.jobs.iter().any(|job| job.id == record.job)
    });
    records
        .filter_map(|record| match record.result {
            RunResult::Done { skipped, .. } => Some((record.finished, skipped)),
            _ => None,
        })
        .next()
}

/// The time of a run that is ahead, or `now` if it is due.
fn when_due(time: Timestamp, plan: &Plan<'_>) -> String {
    if time <= plan.now {
        "now".into()
    } else {
        when(time, plan.now, plan.zone)
    }
}

/// A time the way people say it, such as `yesterday at 20:03`.
pub fn when(time: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let local = |time: Timestamp| time.to_zoned_datetime(zone.clone());
    let (time, today) = (local(time), local(now).date());
    let is = |day: Result<Date, jiff::Error>| day.is_ok_and(|day| day == time.date());
    let day = if time.date() == today {
        "today".into()
    } else if is(today.yesterday()) {
        "yesterday".into()
    } else if is(today.tomorrow()) {
        "tomorrow".into()
    } else {
        time.strftime("%-d %b").to_string()
    };
    format!("{day} at {}", time.strftime("%H:%M"))
}

/// Turns an error message into a sentence. Addresses keep their spelling.
pub fn sentence(message: &str) -> String {
    let first = message.split(' ').next().unwrap_or_default();
    let mut text = if first.contains(['@', '.', '\\', '/']) {
        message.to_owned()
    } else {
        let mut chars = message.chars();
        chars.next().map_or(String::new(), |first| {
            first.to_uppercase().chain(chars).collect()
        })
    };
    if !text.ends_with(['.', '!', '?']) {
        text.push('.');
    }
    text
}

fn percent(part: u64, whole: u64) -> Option<u8> {
    let percent = part.saturating_mul(100).checked_div(whole)?;
    Some(u8::try_from(percent).unwrap_or(100).min(100))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::plan::Ending;
    use sysel_core::Config;
    use sysel_core::history::Record;

    fn at(text: &str) -> Timestamp {
        format!("{text}Z").parse().unwrap()
    }

    fn record(started: &str, result: RunResult) -> Record {
        Record {
            job: "apps".parse().unwrap(),
            started: at(started),
            finished: at(started),
            result,
        }
    }

    fn done(skipped: u64) -> RunResult {
        RunResult::Done {
            archive: "a".into(),
            size: 1,
            files: 1,
            databases: 0,
            skipped,
            skipped_files: Vec::new(),
            warnings: Vec::new(),
            cleanup_error: None,
        }
    }

    fn failed() -> RunResult {
        RunResult::Failed {
            reason: "me@example.com could not be reached: no answer".into(),
        }
    }

    fn status(records: &[Record], change: impl FnOnce(&mut Memory)) -> Status {
        let config = Config::from_toml(
            r#"
            version = 1
            [[jobs]]
            id = "apps"
            name = "Server apps"
            destination = "C:/Backups"
            encrypt = false
            source = { kind = "local", folder = "C:/Apps" }
            "#,
        )
        .unwrap();
        let mut memory = Memory::default();
        memory.follow(&config.jobs, at("2026-12-01T10:00:00"));
        change(&mut memory);
        let plan = Plan {
            config: &config,
            records,
            now: at("2026-12-30T10:00:00"),
            zone: &TimeZone::UTC,
        };
        Status::new(&plan, &memory, None, None)
    }

    #[test]
    fn a_quiet_day() {
        let status = status(&[record("2026-12-29T20:00:00", done(5))], |_| {});
        assert_eq!(status.mood, Mood::Asleep);
        assert_eq!(status.title, "Your files are backed up");
        assert_eq!(
            status.detail,
            "Last backup yesterday at 20:00, next one today at 20:00. 5 files could not be read."
        );
    }

    #[test]
    fn nothing_is_called_backed_up_before_every_backup_has_worked() {
        let stopped = record("2026-12-29T20:00:00", RunResult::Stopped);
        for records in [&[][..], &[stopped][..]] {
            let status = status(records, |_| {});
            assert_eq!(status.mood, Mood::Asleep);
            assert_eq!(status.title, "Server apps has no backup yet");
            assert!(
                status.detail.starts_with("The first one starts "),
                "{}",
                status.detail
            );
        }
    }

    #[test]
    fn a_failure_names_the_reason_the_last_good_backup_and_the_next_run() {
        let records = [
            record("2026-12-20T20:00:00", done(0)),
            record("2026-12-29T20:00:00", failed()),
        ];
        let status = status(&records, |_| {});
        assert_eq!(status.mood, Mood::Problem);
        assert_eq!(status.title, "Server apps was not backed up");
        assert_eq!(
            status.detail,
            "me@example.com could not be reached: no answer. The last good backup is from \
             20 Dec at 20:00. The next run is today at 20:00."
        );
    }

    #[test]
    fn a_failure_that_will_be_repeated_says_when() {
        let status = status(&[record("2026-12-30T09:58:00", failed())], |memory| {
            let (id, time) = ("apps".parse().unwrap(), at("2026-12-30T09:58:00"));
            assert!(memory.finished(&id, time, time, Ending::TryAgain));
        });
        assert!(
            status
                .detail
                .ends_with("There is no good backup yet. Sysel tries again today at 10:03."),
            "{}",
            status.detail
        );
    }

    #[test]
    fn a_backup_that_is_not_on_google_drive_is_a_problem_until_it_is() {
        use crate::app::plan::TransferEnd;
        use std::path::Path;
        use sysel_core::crypto::RecoveryKey;

        let mut config = Config::from_toml(&format!(
            "version = 1\npublic_key = \"{}\"\n[[jobs]]\nid = \"apps\"\nname = \"Server apps\"\n\
             destination = \"C:/Backups\"\ngoogle_drive = \"copy\"\n\
             source = {{ kind = \"local\", folder = \"C:/Apps\" }}",
            RecoveryKey::generate().public_key()
        ))
        .unwrap();
        let mut result = done(0);
        if let RunResult::Done { archive, .. } = &mut result {
            *archive = "C:/Backups/a.age".into();
        }
        let records = [record("2026-12-30T09:50:00", result)];
        let mut memory = Memory::default();
        memory.follow(&config.jobs, at("2026-12-01T10:00:00"));
        let status = |config: &Config, memory: &Memory| {
            let plan = Plan {
                config,
                records: &records,
                now: at("2026-12-30T10:00:00"),
                zone: &TimeZone::UTC,
            };
            Status::new(&plan, memory, None, None)
        };
        let waiting = status(&config, &memory);
        assert_eq!(waiting.mood, Mood::Asleep);
        assert_eq!(waiting.transfers[0].state, TransferState::Waiting);

        let (id, archive) = ("apps".parse().unwrap(), Path::new("C:/Backups/a.age"));
        let end = TransferEnd::Failed {
            reason: "Google Drive could not be reached: no answer".into(),
            at: Some(at("2026-12-30T09:58:00")),
        };
        memory.transferred(&id, archive, end);
        let failed = status(&config, &memory);
        assert_eq!(failed.mood, Mood::Problem);
        assert_eq!(failed.title, "Server apps is not on Google Drive");
        assert_eq!(
            failed.detail,
            "Google Drive could not be reached: no answer. The copy in the folder is fine. \
             Sysel tries again today at 10:03."
        );

        let end = TransferEnd::Done {
            cleanup_error: None,
        };
        memory.transferred(&id, archive, end);
        assert_eq!(status(&config, &memory).mood, Mood::Asleep);
        config.jobs[0].google_drive = None;
        assert!(status(&config, &memory).transfers.is_empty());
    }

    #[test]
    fn a_pause_is_visible_even_after_a_failure() {
        let status = status(&[record("2026-12-29T20:00:00", failed())], |memory| {
            memory.paused = true;
        });
        assert_eq!(status.mood, Mood::Paused);
        assert!(status.detail.ends_with("Sysel is paused."));
    }

    #[test]
    fn messages_become_sentences() {
        assert_eq!(sentence("settings: bad"), "Settings: bad.");
        assert_eq!(sentence("me@host refused"), "me@host refused.");
        assert_eq!(sentence(""), ".");
    }
}
