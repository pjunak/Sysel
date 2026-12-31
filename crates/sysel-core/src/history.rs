//! A log of past runs.
//!
//! One JSON object per line. Adding a line cannot damage the ones before it, and
//! a line that was cut off by a power cut is simply ignored.
//!
//! The log names files that could not be read. An encrypted archive hides its own
//! list of those, so without the log nobody could look them up.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::config::Id;
use crate::job::Outcome;
use crate::report::Note;
use crate::{Error, Result};

/// One run of one job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The job.
    pub job: Id,
    /// When it started.
    pub started: Timestamp,
    /// When it ended.
    pub finished: Timestamp,
    /// How it went.
    #[serde(flatten)]
    pub result: RunResult,
}

/// How a run went.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "lowercase")]
pub enum RunResult {
    /// There is a new backup.
    Done {
        /// The archive.
        archive: PathBuf,
        /// Its size in bytes.
        size: u64,
        /// Number of files in it.
        files: u64,
        /// How many of them are database snapshots.
        #[serde(default)]
        databases: u64,
        /// Number of files and folders that could not be read.
        skipped: u64,
        /// The first of those.
        #[serde(default)]
        skipped_files: Vec<Note>,
        /// The first files that were saved, but not as well as they should be.
        #[serde(default)]
        warnings: Vec<Note>,
        /// Why old backups could not be deleted.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cleanup_error: Option<String>,
    },
    /// There is no new backup.
    Failed {
        /// Why, in words for the user.
        reason: String,
    },
    /// The user stopped it.
    Stopped,
}

impl From<&Result<Outcome>> for RunResult {
    fn from(result: &Result<Outcome>) -> Self {
        match result {
            Ok(Outcome {
                backup,
                report,
                cleanup_error,
                ..
            }) => Self::Done {
                archive: backup.path.clone(),
                size: backup.manifest.size,
                files: report.files,
                databases: report.databases,
                skipped: report.skipped_total,
                skipped_files: first(&report.skipped),
                warnings: first(&report.warnings),
                cleanup_error: cleanup_error.as_ref().map(ToString::to_string),
            },
            Err(Error::Cancelled) => Self::Stopped,
            Err(error) => Self::Failed {
                reason: error.to_string(),
            },
        }
    }
}

/// The same files are often unreadable every day, so the log keeps only a few.
fn first(notes: &[Note]) -> Vec<Note> {
    const MAX_NOTES: usize = 20;
    notes.iter().take(MAX_NOTES).cloned().collect()
}

/// The log file.
#[derive(Clone, Debug)]
pub struct History(PathBuf);

impl History {
    /// Uses the log at `path`, which does not have to exist yet.
    #[must_use]
    pub fn at(path: &Path) -> Self {
        Self(path.to_owned())
    }

    /// Adds a run to the log.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be written.
    pub fn add(&self, record: &Record) -> Result<()> {
        let failed = |e| Error::io("cannot write", &self.0, e);
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        let json = serde_json::to_string(record).map_err(|e| failed(e.into()))?;
        // The line break in front ends a line that was cut off earlier.
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0)
            .and_then(|mut file| file.write_all(format!("\n{json}\n").as_bytes()))
            .map_err(failed)
    }

    /// Reads all runs, oldest first.
    ///
    /// # Errors
    ///
    /// Fails if the file exists but cannot be read.
    pub fn read(&self) -> Result<Vec<Record>> {
        match fs::read(&self.0) {
            Ok(text) => Ok(text
                .split(|&byte| byte == b'\n')
                .filter_map(|line| serde_json::from_slice(line).ok())
                .collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(Error::io("cannot read", &self.0, e)),
        }
    }

    /// When `job` last started, for [`Schedule::next_run`](crate::Schedule::next_run).
    ///
    /// # Errors
    ///
    /// Fails if the file exists but cannot be read.
    pub fn last_start(&self, job: &Id) -> Result<Option<Timestamp>> {
        let records = self.read()?;
        Ok(records
            .iter()
            .filter(|record| record.job == *job)
            .map(|record| record.started)
            .max())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(job: &str, started: &str) -> Record {
        Record {
            job: job.parse().unwrap(),
            started: started.parse().unwrap(),
            finished: started.parse().unwrap(),
            result: RunResult::Failed {
                reason: "line\nbreak".into(),
            },
        }
    }

    #[test]
    fn lines_from_before_there_were_details_are_still_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.jsonl");
        let line = r#"{"job":"apps","started":"2026-12-30T19:00:00Z",
            "finished":"2026-12-30T19:03:00Z","result":"done","archive":"a.tar.zst",
            "size":1,"files":2,"skipped":3}"#;
        fs::write(&path, line.replace('\n', "")).unwrap();
        let records = History::at(&path).read().unwrap();
        assert!(matches!(
            records[0].result,
            RunResult::Done {
                skipped: 3,
                databases: 0,
                ..
            }
        ));
    }

    #[test]
    fn runs_are_read_back_even_after_a_cut_off_line() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new/history.jsonl");
        let history = History::at(&path);
        assert!(history.read().unwrap().is_empty());

        let first = record("apps", "2026-12-30T19:00:00Z");
        let second = record("docs", "2026-12-31T19:00:00Z");
        history.add(&first).unwrap();
        let mut text = fs::read(&path).unwrap();
        text.extend(b"{\"job\":\"apps\",\"star");
        fs::write(&path, text).unwrap();
        history.add(&second).unwrap();

        assert_eq!(history.read().unwrap(), [first.clone(), second]);
        assert_eq!(history.last_start(&first.job).unwrap(), Some(first.started));
    }
}
