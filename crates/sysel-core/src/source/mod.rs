//! Reads the files to back up and turns them into one tar stream.
//!
//! Both kinds of source end the stream with the same [`Report`], so everything
//! after this point is the same for a server and for a local folder.

mod local;
mod server;

use std::io::Write;
use std::path::Path;

pub use server::default_ssh;

use crate::cancel::CancelToken;
use crate::config::{Config, Source};
use crate::progress::OnProgress;
use crate::report::Report;
use crate::{Error, Result};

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
