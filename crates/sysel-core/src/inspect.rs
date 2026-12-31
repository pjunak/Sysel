//! Copies a tar stream and checks it on the way.
//!
//! The bytes are passed on unchanged. At the same time they are read as a tar
//! archive, so a transfer that was cut off or got mixed up with other output is
//! noticed before the backup counts as finished.

use std::cell::RefCell;
use std::io::{self, Read, Write};

use crate::cancel::CancelToken;
use crate::files::printable;
use crate::progress::{OnProgress, Progress};
use crate::report::{REPORT_NAME, REPORT_VERSION, Report};
use crate::{Error, Result};

/// Largest report that is read into memory. The sender is not trusted to be sane.
const MAX_REPORT_BYTES: u64 = 1024 * 1024;

/// Is shown each entry of an archive except the report.
pub(crate) trait Visitor {
    /// Handles one entry. Contents that it does not read are skipped.
    fn visit<R: Read>(&mut self, entry: &mut tar::Entry<'_, R>) -> Result<()>;
}

/// Looks at nothing. For when only the check matters.
pub(crate) struct Ignore;

impl Visitor for Ignore {
    fn visit<R: Read>(&mut self, _entry: &mut tar::Entry<'_, R>) -> Result<()> {
        Ok(())
    }
}

/// Copies `input` to `output` and returns the report found at its end.
///
pub(crate) fn copy_and_check(
    input: &mut dyn Read,
    output: &mut dyn Write,
    visitor: &mut impl Visitor,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Report> {
    let folder = RefCell::new(String::new());
    let mut tee = Tee {
        input,
        output,
        cancel,
        progress,
        folder: &folder,
        copied: 0,
        write_error: None,
    };
    let result = read_archive(&mut tee, &folder, visitor);
    // Being stopped or a full disk also shows up as a read error in the archive
    // reader. Report the real cause.
    if let Some(source) = tee.write_error {
        return Err(Error::Io {
            action: "cannot write the archive".into(),
            source,
        });
    }
    cancel.check()?;
    result
}

fn read_archive(
    tee: &mut Tee<'_>,
    folder: &RefCell<String>,
    visitor: &mut impl Visitor,
) -> Result<Report> {
    let broken = |e: io::Error| Error::Incomplete(e.to_string());

    let mut archive = tar::Archive::new(&mut *tee);
    let mut files = 0;
    let mut report = None;
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        if report.is_some() {
            return Err(Error::Incomplete("there is data after the report".into()));
        }
        if entry.path_bytes().as_ref() == REPORT_NAME.as_bytes() {
            report = Some(read_report(&mut entry)?);
        } else {
            files += u64::from(entry.header().entry_type().is_file());
            enter(&mut folder.borrow_mut(), &entry.path_bytes());
            visitor.visit(&mut entry)?;
        }
    }
    drain_padding(tee)?;

    let report = report.ok_or_else(|| Error::Incomplete("the transfer was cut off".into()))?;
    if report.files != files {
        return Err(Error::Incomplete(format!(
            "{files} files arrived, but {} were sent",
            report.files
        )));
    }
    Ok(report)
}

/// Remembers which of the folders at the top `path` is in.
fn enter(folder: &mut String, path: &[u8]) {
    let mut parts = path.splitn(2, |&byte| byte == b'/');
    let top = match (parts.next(), parts.next()) {
        (Some(top), Some(_)) => top,
        _ => b"",
    };
    if folder.as_bytes() != top {
        *folder = printable(&String::from_utf8_lossy(top));
    }
}

fn read_report(entry: &mut impl Read) -> Result<Report> {
    let mut text = Vec::new();
    entry
        .take(MAX_REPORT_BYTES + 1)
        .read_to_end(&mut text)
        .map_err(|e| Error::Incomplete(e.to_string()))?;
    if text.len() as u64 > MAX_REPORT_BYTES {
        return Err(Error::Incomplete("the report is too long".into()));
    }
    let report: Report = serde_json::from_slice(&text)
        .map_err(|e| Error::Incomplete(format!("the report is not readable: {e}")))?;
    if report.version != REPORT_VERSION {
        return Err(Error::Incomplete(format!(
            "the report has format {}, not {REPORT_VERSION}",
            report.version
        )));
    }
    Ok(report)
}

/// Copies the zero bytes that fill up the last block of a tar archive.
///
/// Anything else there means that some other program wrote into the stream.
fn drain_padding(tee: &mut Tee<'_>) -> Result<()> {
    let mut buffer = [0; 8192];
    loop {
        let read = match tee.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Error::Incomplete(e.to_string())),
        };
        if buffer[..read].iter().any(|&byte| byte != 0) {
            return Err(Error::Incomplete("there is data after the end".into()));
        }
    }
}

/// A reader that also writes everything it reads to `output`.
struct Tee<'a> {
    input: &'a mut dyn Read,
    output: &'a mut dyn Write,
    cancel: &'a CancelToken,
    progress: OnProgress<'a>,
    folder: &'a RefCell<String>,
    copied: u64,
    write_error: Option<io::Error>,
}

impl Read for Tee<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("stopped"));
        }
        let read = self.input.read(buffer)?;
        if let Err(error) = self.output.write_all(&buffer[..read]) {
            self.write_error = Some(error);
            return Err(io::Error::other("the archive could not be written"));
        }
        self.copied += read as u64;
        (self.progress)(Progress::Copying {
            bytes: self.copied,
            folder: &self.folder.borrow(),
        });
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A complete archive with one file.
    fn archive(claimed_files: u64) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        append(&mut builder, "a.txt", &[b'x'; 3000]);
        let report = Report {
            version: REPORT_VERSION,
            files: claimed_files,
            ..Report::default()
        };
        append(
            &mut builder,
            REPORT_NAME,
            &serde_json::to_vec(&report).unwrap(),
        );
        builder.into_inner().unwrap()
    }

    fn append(builder: &mut tar::Builder<Vec<u8>>, name: &str, data: &[u8]) {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o600);
        builder.append_data(&mut header, name, data).unwrap();
    }

    fn copy(mut input: &[u8]) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        copy_and_check(
            &mut input,
            &mut output,
            &mut Ignore,
            &CancelToken::new(),
            &mut |_| {},
        )?;
        Ok(output)
    }

    #[test]
    fn a_complete_archive_is_copied_byte_for_byte() {
        let mut original = archive(1);
        original.extend([0; 10_240]); // Python's tarfile pads generously.
        assert_eq!(copy(&original).unwrap(), original);
    }

    #[test]
    fn the_progress_names_the_folder_at_the_top() {
        let mut folder = String::new();
        for (path, expected) in [
            ("music/", "music"),
            ("music/a/b.txt", "music"),
            ("loose.txt", ""),
            ("wiki/x", "wiki"),
        ] {
            enter(&mut folder, path.as_bytes());
            assert_eq!(folder, expected, "{path}");
        }
    }

    #[test]
    fn an_archive_cut_off_anywhere_is_refused() {
        let original = archive(1);
        // The two empty blocks at the very end carry no information.
        for length in (0..original.len() - 1024).step_by(256) {
            assert!(copy(&original[..length]).is_err(), "cut at {length}");
        }
    }

    #[test]
    fn a_wrong_file_count_is_refused() {
        let error = copy(&archive(2)).unwrap_err().to_string();
        assert!(
            error.contains("1 files arrived, but 2 were sent"),
            "{error}"
        );
    }

    #[test]
    fn stray_output_after_the_archive_is_refused() {
        let mut mixed = archive(1);
        mixed.extend(b"bye\n");
        assert!(copy(&mixed).is_err());
    }

    #[test]
    fn a_full_disk_is_reported_as_such() {
        let mut too_small = [0; 100];
        let error = copy_and_check(
            &mut archive(1).as_slice(),
            &mut too_small.as_mut_slice(),
            &mut Ignore,
            &CancelToken::new(),
            &mut |_| {},
        );
        assert!(matches!(error, Err(Error::Io { .. })), "{error:?}");
    }

    #[test]
    fn a_cancelled_copy_says_so() {
        let cancel = CancelToken::new();
        cancel.cancel();
        let result = copy_and_check(
            &mut archive(1).as_slice(),
            &mut io::sink(),
            &mut Ignore,
            &cancel,
            &mut |_| {},
        );
        assert!(matches!(result, Err(Error::Cancelled)));
    }
}
