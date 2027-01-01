//! Finished backups on disk.
//!
//! A backup is two files next to each other:
//!
//! - `apps_20261231T190000Z.tar.zst.age`, the archive, and
//! - the same name with `.json` added, its [`Manifest`].
//!
//! The archive needs no Sysel to open. `docs/FORMAT.md` shows how.

mod key;
mod read;
mod write;

use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

pub use key::{key_id, key_name, save_key, unlock};
pub use read::{Restored, export, is_encrypted, restore, verify};
pub(crate) use write::write;

use crate::config::Id;
use crate::files::replace_file;
use crate::report::Report;
use crate::retention::Retention;
use crate::{Error, Result};

/// Version of the manifest that this program writes.
const MANIFEST_VERSION: u32 = 1;

/// Time as it appears in file names. Always UTC, so names sort by age and do not
/// repeat when the clocks change.
const TIME_FORMAT: &str = "%Y%m%dT%H%M%SZ";

const PLAIN_SUFFIX: &str = ".tar.zst";
const ENCRYPTED_SUFFIX: &str = ".tar.zst.age";
const MANIFEST_SUFFIX: &str = ".json";
/// Added to the name of an archive until it is complete and checked.
const PARTIAL_SUFFIX: &str = ".partial";

/// What Sysel knows about an archive without opening it.
///
/// It is stored unencrypted, so it holds numbers but no file names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Format of the manifest.
    pub version: u32,
    /// Size of the archive in bytes.
    pub size: u64,
    /// SHA-256 of the archive, in hexadecimal.
    pub sha256: String,
    /// Size of the contents before compression.
    pub content_size: u64,
    /// Number of files inside.
    pub files: u64,
    /// How many of them are database snapshots.
    pub databases: u64,
    /// Number of files and folders that could not be read.
    pub skipped: u64,
    /// Never delete this backup automatically.
    #[serde(default)]
    pub pinned: bool,
}

/// A finished backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    /// The archive.
    pub path: PathBuf,
    /// When the backup was started.
    pub created: Timestamp,
    /// Whether opening it needs the recovery key.
    pub encrypted: bool,
    /// Its manifest.
    pub manifest: Manifest,
}

/// What is in a destination folder.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// Finished backups, newest first.
    pub backups: Vec<Backup>,
    /// Archives without a readable manifest. Sysel never deletes these.
    pub unknown: Vec<PathBuf>,
}

/// Lists the backups of `job` in `folder`. A folder that does not exist is empty.
///
/// # Errors
///
/// Fails if the folder cannot be read.
pub fn list(folder: &Path, job: &Id) -> Result<Listing> {
    let failed = |e| Error::io("cannot read", folder, e);
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Listing::default()),
        Err(e) => return Err(failed(e)),
    };

    let mut listing = Listing::default();
    for entry in entries {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let Some((created, encrypted)) = name.to_str().and_then(|name| parse_name(name, job))
        else {
            continue;
        };
        let path = entry.path();
        match read_manifest(&path) {
            Some(manifest) => listing.backups.push(Backup {
                path,
                created,
                encrypted,
                manifest,
            }),
            None => listing.unknown.push(path),
        }
    }
    listing
        .backups
        .sort_by_key(|backup| Reverse(backup.created));
    listing.unknown.sort();
    Ok(listing)
}

/// Protects a backup from being deleted automatically, or stops protecting it.
///
/// # Errors
///
/// Fails if `archive` has no manifest or the manifest cannot be changed.
pub fn set_pinned(archive: &Path, pinned: bool) -> Result<()> {
    let Some(mut manifest) = read_manifest(archive) else {
        return Err(Error::io(
            "there is no finished backup called",
            archive,
            std::io::ErrorKind::NotFound.into(),
        ));
    };
    manifest.pinned = pinned;
    write_manifest(archive, &manifest)
}

/// Deletes the backups of `job` that `retention` does not keep.
///
/// It touches only archives whose name and manifest both show that Sysel made
/// them for this job, and never a pinned one. Returns what was deleted.
///
/// `new` is the backup that was just made. It stays even if the clock was wrong
/// and it looks like the oldest of all.
pub(crate) fn prune(
    folder: &Path,
    job: &Id,
    retention: &Retention,
    zone: &TimeZone,
    new: &Path,
) -> Result<Vec<PathBuf>> {
    let backups = list(folder, job)?.backups;
    let times: Vec<_> = backups.iter().map(|backup| backup.created).collect();
    let kept = retention.keep(&times, zone);

    let mut deleted = Vec::new();
    for backup in backups {
        // Ask again: the user may have pinned it a moment ago.
        let pinned = || read_manifest(&backup.path).is_none_or(|manifest| manifest.pinned);
        if backup.path == new || kept.contains(&backup.created) || pinned() {
            continue;
        }
        remove(&backup.path)?;
        deleted.push(backup.path);
    }
    Ok(deleted)
}

/// Deletes an archive and its manifest, whatever the rules say.
///
/// # Errors
///
/// Fails if one of them cannot be deleted.
pub fn remove(archive: &Path) -> Result<()> {
    // The archive goes first: a manifest on its own is harmless, but an archive on
    // its own would never be cleaned up.
    for path in [archive, &manifest_path(archive)] {
        fs::remove_file(path).map_err(|e| Error::io("cannot delete", path, e))?;
    }
    Ok(())
}

/// File name for a backup of `job` that was started at `created`.
fn file_name(job: &Id, created: Timestamp, encrypted: bool) -> String {
    let time = created.strftime(TIME_FORMAT);
    let suffix = if encrypted {
        ENCRYPTED_SUFFIX
    } else {
        PLAIN_SUFFIX
    };
    format!("{job}_{time}{suffix}")
}

/// What the name of an archive says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    /// The backup that made it.
    pub job: Id,
    /// When it was started.
    pub created: Timestamp,
    /// Whether opening it needs the recovery key.
    pub encrypted: bool,
}

/// Reads the file name of an archive. `None` for any other file.
#[must_use]
pub fn read_name(name: &str) -> Option<Name> {
    let (rest, encrypted) = match name.strip_suffix(ENCRYPTED_SUFFIX) {
        Some(rest) => (rest, true),
        None => (name.strip_suffix(PLAIN_SUFFIX)?, false),
    };
    let (job, time) = rest.rsplit_once('_')?;
    let job: Id = job.parse().ok()?;
    let created = jiff::civil::DateTime::strptime(TIME_FORMAT, time)
        .ok()?
        .to_zoned_datetime(TimeZone::UTC)
        .ok()?
        .timestamp();
    // Reject spellings that Sysel would not have produced.
    (file_name(&job, created, encrypted) == name).then_some(Name {
        job,
        created,
        encrypted,
    })
}

/// Like [`read_name`], but only for archives of `job`.
fn parse_name(name: &str, job: &Id) -> Option<(Timestamp, bool)> {
    read_name(name)
        .filter(|name| name.job == *job)
        .map(|name| (name.created, name.encrypted))
}

/// Adds `suffix` to a file name, after any extension it already has.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Where the description of `archive` is.
#[must_use]
pub fn manifest_path(archive: &Path) -> PathBuf {
    with_suffix(archive, MANIFEST_SUFFIX)
}

/// The description next to `archive`, if it is there and readable.
#[must_use]
pub fn read_manifest(archive: &Path) -> Option<Manifest> {
    let text = fs::read(manifest_path(archive)).ok()?;
    let manifest: Manifest = serde_json::from_slice(&text).ok()?;
    (manifest.version == MANIFEST_VERSION).then_some(manifest)
}

/// Saves the manifest completely or not at all.
fn write_manifest(archive: &Path, manifest: &Manifest) -> Result<()> {
    let path = manifest_path(archive);
    let mut text = serde_json::to_string_pretty(manifest)
        .map_err(|e| Error::io("cannot write", &path, e.into()))?;
    text.push('\n');
    replace_file(&path, text.as_bytes())
}

impl Manifest {
    fn new(report: &Report, content_size: u64, size: u64, sha256: String) -> Self {
        Self {
            version: MANIFEST_VERSION,
            size,
            sha256,
            content_size,
            files: report.files,
            databases: report.databases,
            skipped: report.skipped_total,
            pinned: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Id {
        text.parse().unwrap()
    }

    /// Creates an archive that looks finished, with its manifest.
    fn fake(folder: &Path, job: &Id, time: &str, pinned: bool) -> PathBuf {
        let path = folder.join(file_name(job, time.parse().unwrap(), false));
        fs::write(&path, "x").unwrap();
        let mut manifest = Manifest::new(&Report::default(), 1, 1, String::new());
        manifest.pinned = pinned;
        write_manifest(&path, &manifest).unwrap();
        path
    }

    #[test]
    fn names_are_read_back_exactly() {
        let job = id("server-apps");
        let created = "2026-12-31T19:00:05Z".parse().unwrap();
        for encrypted in [true, false] {
            let name = file_name(&job, created, encrypted);
            assert_eq!(parse_name(&name, &job), Some((created, encrypted)));
            assert_eq!(parse_name(&name, &id("server")), None);
        }
        for other in [
            "server-apps.tar.zst",
            "server-apps_20261231T190005Z.tar.zst.age.partial",
            "server-apps_20261231T190005Z.tar.zst.json",
            "server-apps_2026-12-31T190005Z.tar.zst",
            "server-apps_20261331T190005Z.tar.zst",
        ] {
            assert_eq!(parse_name(other, &job), None, "{other}");
        }
    }

    #[test]
    fn a_new_backup_stays_even_if_the_clock_was_wrong() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let job = id("apps");
        let older = fake(folder, &job, "2026-12-30T19:00:00Z", false);
        let newer = fake(folder, &job, "2026-12-31T19:00:00Z", false);
        let just_made = fake(folder, &job, "2001-01-01T00:00:00Z", false);
        let newest_only = Retention {
            daily: 1,
            weekly: 0,
            monthly: 0,
        };
        let deleted = prune(folder, &job, &newest_only, &TimeZone::UTC, &just_made).unwrap();
        assert_eq!(deleted, [older]);
        assert!(newer.exists() && just_made.exists());
    }

    #[test]
    fn pruning_touches_only_its_own_old_backups() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let (job, other) = (id("apps"), id("apps-2"));
        let old = fake(folder, &job, "2026-01-01T19:00:00Z", false);
        let pinned = fake(folder, &job, "2026-01-02T19:00:00Z", true);
        let new = fake(folder, &job, "2026-12-31T19:00:00Z", false);
        let foreign = fake(folder, &other, "2026-01-01T19:00:00Z", false);
        let unknown = folder.join("apps_20250101T190000Z.tar.zst");
        fs::write(&unknown, "no manifest").unwrap();

        let newest_only = Retention {
            daily: 1,
            weekly: 0,
            monthly: 0,
        };
        let deleted = prune(folder, &job, &newest_only, &TimeZone::UTC, &new).unwrap();

        assert_eq!(deleted, std::slice::from_ref(&old));
        assert!(!old.exists() && !manifest_path(&old).exists());
        for path in [&pinned, &new, &foreign, &unknown] {
            assert!(path.exists(), "{} is gone", path.display());
        }
        assert_eq!(list(folder, &job).unwrap().unknown, [unknown]);
    }

    #[test]
    fn a_backup_can_be_pinned_and_released() {
        let folder = tempfile::tempdir().unwrap();
        let job = id("apps");
        let path = fake(folder.path(), &job, "2026-01-01T19:00:00Z", false);
        for pinned in [true, false] {
            set_pinned(&path, pinned).unwrap();
            let backups = list(folder.path(), &job).unwrap().backups;
            assert_eq!(backups[0].manifest.pinned, pinned);
        }
        assert!(set_pinned(&folder.path().join("other"), true).is_err());
    }

    #[test]
    fn a_folder_that_does_not_exist_yet_has_no_backups() {
        let listing = list(Path::new("/no/such/folder"), &id("apps")).unwrap();
        assert!(listing.backups.is_empty());
    }
}
