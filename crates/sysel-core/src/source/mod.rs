//! Reads the files to back up and turns them into one tar stream.
//!
//! Both kinds of source end the stream with the same [`Report`], so everything
//! after this point is the same for a server and for a local folder.

mod connect;
mod local;
mod server;

use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub use connect::{HostKey, check, create_key, host_key, known_hosts};
pub use server::default_ssh;

use crate::cancel::CancelToken;
use crate::config::{Config, Source};
use crate::progress::OnProgress;
use crate::report::Report;
use crate::{Error, Result};

/// Sizes of the files in a folder, without what is left out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sizes {
    /// All files together, in bytes.
    pub bytes: u64,
    /// Number of all files.
    pub files: u64,
    /// Folders that could not be looked into. The sizes are then too low.
    pub unreadable: u64,
    /// The folders at the top, by name.
    pub folders: Vec<FolderSize>,
}

/// Size of one folder with everything in it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSize {
    /// Its name.
    pub name: String,
    /// Size of its files in bytes.
    pub bytes: u64,
    /// Number of its files.
    pub files: u64,
}

/// Adds up the sizes of the files that a backup of `source` would contain.
///
/// It reads no files and does not run the `before` command. A file that cannot be
/// read still counts, as its size is known.
///
/// # Errors
///
/// Fails if the folder or the server cannot be reached.
pub fn measure(
    config: &Config,
    source: &Source,
    ssh: &Path,
    cancel: &CancelToken,
) -> Result<Sizes> {
    let mut sizes = match source {
        Source::Local { folder, exclude } => local::measure(folder, exclude, cancel)?,
        Source::Server {
            server,
            folder,
            exclude,
            ..
        } => {
            let request = server::Request {
                version: crate::report::REPORT_VERSION,
                action: server::Action::Measure,
                folder,
                exclude,
                sqlite_snapshots: false,
                before: None,
            };
            server::measure(config.server(server)?, ssh, &request, cancel)?
        }
    };
    sizes.folders.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(sizes)
}

/// Writes the files of `source` to `output` as a tar archive.
pub(crate) fn write_tar(
    config: &Config,
    source: &Source,
    ssh: &Path,
    output: &mut dyn Write,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Report> {
    let report = match source {
        Source::Local { folder, exclude } => {
            local::write_tar(folder, exclude, output, cancel, progress)?
        }
        Source::Server {
            server,
            folder,
            exclude,
            sqlite_snapshots,
            before,
        } => {
            let request = server::Request {
                version: crate::report::REPORT_VERSION,
                action: server::Action::Backup,
                folder,
                exclude,
                sqlite_snapshots: *sqlite_snapshots,
                before: before.as_deref(),
            };
            server::write_tar(
                config.server(server)?,
                ssh,
                &request,
                output,
                cancel,
                progress,
            )?
        }
    };
    // A folder that is suddenly empty means a drive or volume that is not there.
    // Keeping such "backups" would slowly push out the real ones.
    if report.files == 0 {
        return Err(Error::Source(
            "there are no files in the folder, or none that can be read".into(),
        ));
    }
    Ok(report)
}
