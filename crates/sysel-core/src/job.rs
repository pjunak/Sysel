//! Runs one job from start to finish.

use std::io;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::archive::{self, Backup};
use crate::cancel::CancelToken;
use crate::config::{Config, Job};
use crate::progress::OnProgress;
use crate::report::Report;
use crate::{Error, Result, source};

/// A job together with everything it needs to run.
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    /// All settings.
    pub config: &'a Config,
    /// The job to run.
    pub job: &'a Job,
    /// The `ssh` program, normally [`default_ssh`](crate::source::default_ssh).
    pub ssh: &'a Path,
    /// Stops the run from another thread.
    pub cancel: &'a CancelToken,
}

/// Result of a successful backup.
#[derive(Debug)]
pub struct Outcome {
    /// The new backup.
    pub backup: Backup,
    /// What the source said about it, including anything it left out.
    pub report: Report,
    /// Old backups that were deleted.
    pub deleted: Vec<PathBuf>,
    /// Why old backups could not be deleted. The new one is fine regardless.
    pub cleanup_error: Option<Error>,
}

impl Run<'_> {
    /// Makes a backup, checks it, and only then deletes old ones.
    ///
    /// # Errors
    ///
    /// Fails if the backup is not complete and correct. Older backups are then
    /// left as they were.
    pub fn backup(&self, started: Timestamp, progress: OnProgress<'_>) -> Result<Outcome> {
        let key = match (&self.config.public_key, self.job.encrypt) {
            (_, false) => None,
            (Some(key), true) => Some(key),
            // Never fall back to an archive that anyone can read.
            (None, true) => return Err(Error::Key("none has been set up yet".into())),
        };
        let (folder, id) = (&self.job.destination, &self.job.id);
        if let (Some(key), Some(locked)) = (key, &self.config.locked_key) {
            archive::save_key(folder, key, locked)?;
        }
        let (backup, report) = archive::write(
            folder,
            id,
            started,
            key,
            &mut |output, progress| self.read_source(output, progress),
            self.cancel,
            progress,
        )?;

        let retention = self.config.retention_of(self.job);
        let (deleted, cleanup_error) =
            match archive::prune(folder, id, retention, &TimeZone::system(), &backup.path) {
                Ok(deleted) => (deleted, None),
                Err(error) => (Vec::new(), Some(error)),
            };
        Ok(Outcome {
            backup,
            report,
            deleted,
            cleanup_error,
        })
    }

    /// Reads everything as a backup would, but saves nothing.
    ///
    /// Shows whether the connection and permissions work, and what is left out.
    /// The job's `before` command does run.
    ///
    /// # Errors
    ///
    /// Fails for the same reasons as reading the files for a backup.
    pub fn rehearse(&self, progress: OnProgress<'_>) -> Result<Report> {
        self.read_source(&mut io::sink(), progress)
    }

    fn read_source(&self, output: &mut dyn io::Write, progress: OnProgress<'_>) -> Result<Report> {
        source::write_tar(
            self.config,
            &self.job.source,
            self.ssh,
            output,
            self.cancel,
            progress,
        )
    }
}
