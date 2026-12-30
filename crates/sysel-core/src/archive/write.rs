//! Creates archives.
//!
//! Data flows through tar, zstd, age and SHA-256 straight into the file. Nothing
//! is written unencrypted first. The archive gets its real name only after it
//! has been read back and compared, so a file with that name is always complete.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use sha2::{Digest, Sha256};

use super::{
    Backup, Manifest, PARTIAL_SUFFIX, file_name, manifest_path, parse_name, with_suffix,
    write_manifest,
};
use crate::cancel::CancelToken;
use crate::config::Id;
use crate::crypto::PublicKey;
use crate::files::create_private;
use crate::progress::{OnProgress, Progress};
use crate::report::Report;
use crate::{Error, Result};

/// Balanced speed and size. Higher levels cost much time and gain little.
const COMPRESSION_LEVEL: i32 = 3;

/// Prevents two runs from writing to the same folder.
const LOCK_NAME: &str = ".sysel.lock";

/// Writes the tar stream into the writer that it is given.
pub(crate) type Fill<'a> = &'a mut dyn FnMut(&mut dyn Write, OnProgress<'_>) -> Result<Report>;

/// Creates a backup of `job` in `folder` from the stream that `fill` writes.
///
/// If anything fails, no archive is left behind and older ones are untouched.
pub(crate) fn write(
    folder: &Path,
    job: &Id,
    started: Timestamp,
    key: Option<&PublicKey>,
    fill: Fill<'_>,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<(Backup, Report)> {
    fs::create_dir_all(folder).map_err(|e| Error::io("cannot create", folder, e))?;
    let _lock = lock(folder)?;
    remove_leftovers(folder, job)?;

    // Names have whole seconds. Use the same time everywhere.
    let created = Timestamp::from_second(started.as_second()).unwrap_or(started);
    let path = folder.join(file_name(job, created, key.is_some()));
    if path.exists() {
        return Err(Error::Busy(folder.to_owned()));
    }

    let partial = Partial(with_suffix(&path, PARTIAL_SUFFIX));
    let (contents, report) = fill_file(&partial.0, key, fill, progress)?;
    compare(&partial.0, &contents, cancel, progress)?;
    cancel.check()?;

    let manifest = Manifest::new(
        &report,
        contents.content_size,
        contents.size,
        contents.sha256,
    );
    write_manifest(&path, &manifest)?;
    if let Err(e) = fs::rename(&partial.0, &path) {
        let _ = fs::remove_file(manifest_path(&path));
        return Err(Error::io("cannot finish", &path, e));
    }
    let backup = Backup {
        path,
        created,
        encrypted: key.is_some(),
        manifest,
    };
    Ok((backup, report))
}

/// Takes the folder's lock, which lasts until the returned file is closed.
///
/// The system releases it even if Sysel crashes. The empty file stays: deleting
/// it would let two runs lock two different files.
fn lock(folder: &Path) -> Result<File> {
    let path = folder.join(LOCK_NAME);
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| Error::io("cannot write", &path, e))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(Error::Busy(folder.to_owned())),
        Err(fs::TryLockError::Error(e)) => Err(Error::io("cannot lock", &path, e)),
    }
}

/// Deletes unfinished archives of `job` that a crash or power cut left behind.
///
/// Only called with the lock held, so none of them is still being written.
fn remove_leftovers(folder: &Path, job: &Id) -> Result<()> {
    let failed = |e| Error::io("cannot read", folder, e);
    for entry in fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let is_leftover = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(PARTIAL_SUFFIX))
            .is_some_and(|name| parse_name(name, job).is_some());
        if is_leftover {
            let path = entry.path();
            fs::remove_file(&path).map_err(|e| Error::io("cannot delete", &path, e))?;
        }
    }
    Ok(())
}

/// An unfinished archive. It is deleted unless it has been renamed by then.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// What was written.
struct Contents {
    size: u64,
    sha256: String,
    content_size: u64,
}

fn fill_file(
    path: &Path,
    key: Option<&PublicKey>,
    fill: Fill<'_>,
    progress: OnProgress<'_>,
) -> Result<(Contents, Report)> {
    let failed = |e| Error::io("cannot write", path, e);
    let file = Hashing::new(create_private(path).map_err(failed)?);

    let (file, content_size, report) = match key {
        Some(key) => {
            let (encrypted, content_size, report) =
                compress(key.encrypt(file)?, path, fill, progress)?;
            (encrypted.finish().map_err(failed)?, content_size, report)
        }
        None => compress(file, path, fill, progress)?,
    };

    file.inner.sync_all().map_err(failed)?;
    let contents = Contents {
        size: file.bytes,
        sha256: hex::encode(file.hasher.finalize()),
        content_size,
    };
    Ok((contents, report))
}

/// Compresses what `fill` writes. Returns the output and the size before.
fn compress<W: Write>(
    output: W,
    path: &Path,
    fill: Fill<'_>,
    progress: OnProgress<'_>,
) -> Result<(W, u64, Report)> {
    let failed = |e| Error::io("cannot write", path, e);
    let mut encoder = zstd::Encoder::new(output, COMPRESSION_LEVEL).map_err(failed)?;
    encoder.include_checksum(true).map_err(failed)?;
    let mut counted = Counting {
        inner: encoder,
        bytes: 0,
    };
    let report = fill(&mut counted, progress)?;
    let output = counted.inner.finish().map_err(failed)?;
    Ok((output, counted.bytes, report))
}

/// Reads the file back and compares it with what was meant to be written.
fn compare(
    path: &Path,
    expected: &Contents,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<()> {
    let (size, sha256) = hash_file(path, expected.size, cancel, progress)?;
    if size == expected.size && sha256 == expected.sha256 {
        Ok(())
    } else {
        Err(Error::Damaged(
            "what was read back differs from what was written. The disk may be failing".into(),
        ))
    }
}

/// Size and SHA-256 of a file. `total` is only used to show progress.
pub(super) fn hash_file(
    path: &Path,
    total: u64,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<(u64, String)> {
    let failed = |e| Error::io("cannot read", path, e);
    let mut file = File::open(path).map_err(failed)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    let mut bytes = 0;
    loop {
        cancel.check()?;
        let read = match file.read(&mut buffer) {
            Ok(0) => return Ok((bytes, hex::encode(hasher.finalize()))),
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(failed(e)),
        };
        hasher.update(&buffer[..read]);
        bytes += read as u64;
        progress(Progress::Checking { bytes, total });
    }
}

/// Calculates the SHA-256 of everything that is written.
struct Hashing {
    inner: File,
    hasher: Sha256,
    bytes: u64,
}

impl Hashing {
    fn new(inner: File) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            bytes: 0,
        }
    }
}

impl Write for Hashing {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(data)?;
        self.hasher.update(&data[..written]);
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Counts the bytes that are written.
struct Counting<W> {
    inner: W,
    bytes: u64,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(data)?;
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> Id {
        "apps".parse().unwrap()
    }

    fn try_write(folder: &Path, fill: Fill<'_>, cancel: &CancelToken) -> Result<(Backup, Report)> {
        let started = "2026-12-31T19:00:00.5Z".parse().unwrap();
        write(folder, &id(), started, None, fill, cancel, &mut |_| {})
    }

    /// Everything in `folder` except the lock.
    fn files(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != LOCK_NAME)
            .collect()
    }

    #[test]
    fn a_failed_backup_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let result = try_write(
            folder.path(),
            &mut |output, _| {
                output.write_all(&[1; 500_000]).unwrap();
                Err(Error::Incomplete("cut off".into()))
            },
            &CancelToken::new(),
        );
        assert!(matches!(result, Err(Error::Incomplete(_))));
        assert_eq!(files(folder.path()), [""; 0]);
    }

    #[test]
    fn stopping_during_the_check_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let cancel = CancelToken::new();
        let result = try_write(
            folder.path(),
            &mut |_, _| {
                cancel.cancel();
                Ok(Report::default())
            },
            &cancel,
        );
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(files(folder.path()), [""; 0]);
    }

    #[test]
    fn leftovers_of_a_crash_are_removed_but_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let leftover = "apps_20261230T190000Z.tar.zst.age.partial";
        let foreign = "holiday.partial";
        fs::write(folder.path().join(leftover), "").unwrap();
        fs::write(folder.path().join(foreign), "").unwrap();
        try_write(
            folder.path(),
            &mut |_, _| Ok(Report::default()),
            &CancelToken::new(),
        )
        .unwrap();
        let files = files(folder.path());
        assert!(!files.iter().any(|name| name == leftover));
        assert!(files.iter().any(|name| name == foreign));
        assert_eq!(files.len(), 3, "{files:?}");
    }

    #[test]
    fn a_second_run_in_the_same_folder_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let _held = lock(folder.path()).unwrap();
        let result = try_write(
            folder.path(),
            &mut |_, _| Ok(Report::default()),
            &CancelToken::new(),
        );
        assert!(matches!(result, Err(Error::Busy(_))));
    }

    #[test]
    fn a_changed_file_fails_the_comparison() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        let (contents, _) = fill_file(
            &path,
            None,
            &mut |output, _| {
                output.write_all(b"data").unwrap();
                Ok(Report::default())
            },
            &mut |_| {},
        )
        .unwrap();
        compare(&path, &contents, &CancelToken::new(), &mut |_| {}).unwrap();

        let mut bytes = fs::read(&path).unwrap();
        bytes[10] ^= 1;
        fs::write(&path, bytes).unwrap();
        let result = compare(&path, &contents, &CancelToken::new(), &mut |_| {});
        assert!(matches!(result, Err(Error::Damaged(_))));
    }
}
