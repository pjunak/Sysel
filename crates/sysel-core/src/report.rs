//! What a source says about the files it sent.

use serde::{Deserialize, Serialize};

/// Name of the last entry in every archive.
///
/// The source writes it after all files. If it is missing, the transfer was cut
/// off, even when everything before it looks fine.
pub const REPORT_NAME: &str = ".sysel-report.json";

/// Version of the report. The server's half and this half must agree.
pub(crate) const REPORT_VERSION: u32 = 1;

/// Most paths that a report names. Beyond that, only the totals grow.
pub(crate) const MAX_LISTED: usize = 200;

/// Summary of one archive's contents, stored inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// Format of this report.
    pub version: u32,
    /// Number of files in the archive, without the report itself.
    pub files: u64,
    /// How many of them are database snapshots.
    pub databases: u64,
    /// Number of files and folders that could not be read, or only in part.
    pub skipped_total: u64,
    /// The first of those, with the reason for each.
    pub skipped: Vec<Note>,
    /// Files that were saved, but not as well as they should have been.
    pub warnings: Vec<Note>,
}

/// A remark about one path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Path relative to the folder that is backed up.
    pub path: String,
    /// What happened to it.
    pub reason: String,
}

impl Report {
    /// Records a file or folder that is missing from the archive.
    pub(crate) fn skip(&mut self, path: String, reason: impl Into<String>) {
        self.skipped_total += 1;
        if self.skipped.len() < MAX_LISTED {
            self.skipped.push(Note {
                path,
                reason: reason.into(),
            });
        }
    }

    /// Records a file that was saved, but not exactly as it was.
    pub(crate) fn warn(&mut self, path: String, reason: impl Into<String>) {
        if self.warnings.len() < MAX_LISTED {
            self.warnings.push(Note {
                path,
                reason: reason.into(),
            });
        }
    }
}
