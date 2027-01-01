//! Which backups are on Google Drive, and getting them there and back.
//!
//! They look the same there as in a folder: the archive, its manifest and the locked
//! key. So whoever downloads the whole folder by hand can open them as well.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sysel_core::archive::{self, Backup, Restored};
use sysel_core::config::{GoogleDrive, Id, Job};
use sysel_core::crypto::{LockedKey, RecoveryKey};
use sysel_core::secrecy::SecretString;
use sysel_core::{CancelToken, Config, Retention};

use super::drive::{Hashing, Item, Notes, Upload};
use super::{Error, Google, Result, check};
use crate::app::status::Step;

/// Name of the folder. The user may rename or move it.
const FOLDER: &str = "Sysel";

// Notes on every file, see `Notes`.
const KIND: &str = "kind";
/// Which key opens it. Sysel on another computer with another key leaves it alone.
const KEY: &str = "key";
const PINNED: &str = "pinned";

/// How much is enough to find out whether a key fits.
const START: u64 = 1024 * 1024;

/// A finished backup on Google Drive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OnDrive {
    pub id: String,
    /// The same as it would be in a folder.
    pub name: String,
    pub job: Id,
    pub created: Timestamp,
    pub size: u64,
    pub pinned: bool,
    /// Whether the key of this computer opens it.
    pub own: bool,
}

/// Result of [`Google::send`].
#[derive(Debug, Default)]
pub struct Sent {
    /// Why old copies could not be deleted. The new one is fine regardless.
    pub cleanup_error: Option<Error>,
}

/// What [`Google::restore`] needs to know.
pub struct Restoring<'a> {
    /// The file on Google Drive.
    pub id: &'a str,
    pub password: &'a SecretString,
    /// The key from the settings, if the one on the Drive is missing.
    pub locked: Option<&'a LockedKey>,
    /// A new folder is made in here.
    pub folder: &'a Path,
}

impl Google {
    /// Brings `job` up to date on Google Drive.
    ///
    /// That is its newest backup, or all that still wait if they are kept nowhere
    /// else. Older copies are deleted there by the same rules as in a folder, but
    /// only after the new one has arrived undamaged.
    pub fn send(
        &self,
        config: &Config,
        job: &Job,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(Step),
    ) -> Result<Sent> {
        progress(Step::Starting);
        let (Some(mode), Some(key)) = (job.google_drive, &config.public_key) else {
            return Ok(Sent::default());
        };
        let key_id = archive::key_id(key);
        let mut here = archive::list(&job.destination, &job.id)?.backups;
        // There may be older ones from before encryption was turned on.
        here.retain(|backup| backup.encrypted);
        let pinned: BTreeSet<String> = here
            .iter()
            .filter(|backup| backup.manifest.pinned)
            .map(|backup| name_of(&backup.path))
            .collect();
        if mode == GoogleDrive::Copy {
            here.truncate(1);
        }
        let Some(newest) = here.first().map(|backup| name_of(&backup.path)) else {
            return Ok(Sent::default());
        };

        let mut items = self.items()?;
        let folder = self.folder(&items)?;
        if let Some(locked) = &config.locked_key {
            let (name, text) = (archive::key_name(key), locked.as_str().as_bytes());
            self.send_small(&items, &name, "key", text, &key_id, &folder)?;
        }
        let mut cleanup_error = None;
        for backup in here.iter().rev() {
            let item = self.send_one(backup, &items, &key_id, &folder, cancel, progress)?;
            items.retain(|old| old.id != item.id);
            items.push(item);
            if mode == GoogleDrive::Only {
                // From here on, the one on the Drive is the backup.
                cleanup_error = archive::remove(&backup.path).err().map(Error::from);
            }
        }
        // The new one has arrived, so not even a stop makes this fail any more.
        let retention = config.retention_of(job);
        let there = copies(&items, &key_id);
        let old = outdated(&there, job, retention, &pinned, &newest);
        let deleted = old.iter().try_for_each(|copy| {
            self.delete(&copy.id)?;
            let manifest = manifest_name(&copy.name);
            let mut of_it = items
                .iter()
                .filter(|item| item.name == manifest && item.note(KEY) == key_id);
            of_it.try_for_each(|item| self.delete(&item.id))
        });
        Ok(Sent {
            cleanup_error: deleted.err().or(cleanup_error),
        })
    }

    /// Makes sure that `backup` is on the Drive, and undamaged.
    fn send_one(
        &self,
        backup: &Backup,
        items: &[Item],
        key_id: &str,
        folder: &str,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(Step),
    ) -> Result<Item> {
        let (name, manifest) = (name_of(&backup.path), &backup.manifest);
        let same = |item: &&Item| item.name == name && item.note(KEY) == key_id;
        let before: Vec<&Item> = items.iter().filter(same).collect();
        for item in &before {
            let item = self.confirmed(item, cancel)?;
            if item.sha256.as_deref() == Some(&manifest.sha256) {
                return Ok(item);
            }
        }

        let path = archive::manifest_path(&backup.path);
        let text = fs::read(&path).map_err(|source| sysel_core::Error::Io {
            action: format!("cannot read {}", path.display()),
            source,
        })?;
        self.send_small(
            items,
            &manifest_name(&name),
            "manifest",
            &text,
            key_id,
            folder,
        )?;
        let mut notes = notes("archive", key_id);
        if manifest.pinned {
            notes.insert(PINNED.into(), "true".into());
        }
        let total = manifest.size;
        let upload = Upload {
            path: &backup.path,
            name: &name,
            size: total,
            sha256: &manifest.sha256,
            folder,
            notes,
        };
        let item = self.upload(&upload, cancel, &mut |bytes| {
            progress(Step::Uploading { bytes, total });
        })?;
        let item = self.confirmed(&item, cancel)?;
        if item.sha256.as_deref() != Some(&manifest.sha256) {
            self.delete(&item.id)?;
            return Err(Error::Damaged);
        }
        // What had the same name arrived damaged some time ago.
        before.iter().try_for_each(|item| self.delete(&item.id))?;
        Ok(item)
    }

    /// Waits until Google knows the checksum of a file. That may take a moment.
    fn confirmed(&self, item: &Item, cancel: &CancelToken) -> Result<Item> {
        const TRIES: u32 = 6;
        let mut item = item.clone();
        for failures in 0..TRIES {
            if item.sha256.is_some() {
                return Ok(item);
            }
            self.wait(failures, cancel)?;
            item = self.item(&item.id)?;
        }
        Err(Error::Unreachable(
            "it has not confirmed yet that the file is complete".into(),
        ))
    }

    /// Puts a small file on the Drive unless the same one is there already.
    fn send_small(
        &self,
        items: &[Item],
        name: &str,
        kind: &str,
        contents: &[u8],
        key_id: &str,
        folder: &str,
    ) -> Result<()> {
        let sha256 = hex::encode(Sha256::digest(contents));
        let before = || {
            items
                .iter()
                .filter(|item| item.name == name && item.note(KEY) == key_id)
        };
        if before().any(|item| item.sha256.as_ref() == Some(&sha256)) {
            return Ok(());
        }
        let file = tempfile::NamedTempFile::new().and_then(|file| {
            fs::write(file.path(), contents)?;
            Ok(file)
        });
        let file = file.map_err(|source| sysel_core::Error::Io {
            action: "cannot write a temporary file".into(),
            source,
        })?;
        let upload = Upload {
            path: file.path(),
            name,
            size: contents.len() as u64,
            sha256: &sha256,
            folder,
            notes: notes(kind, key_id),
        };
        let new = self.upload(&upload, &CancelToken::new(), &mut |_| {})?;
        // An old key would still open the backups with the old password.
        before()
            .filter(|item| item.id != new.id)
            .try_for_each(|item| self.delete(&item.id))
    }

    /// The folder for the backups. It is made when it is needed first.
    fn folder(&self, items: &[Item]) -> Result<String> {
        if let Some(folder) = items.iter().find(|item| item.note(KIND) == "folder") {
            return Ok(folder.id.clone());
        }
        let notes = [(KIND.to_owned(), "folder".to_owned())].into();
        self.create_folder(FOLDER, &notes).map(|folder| folder.id)
    }

    /// All backups on the Drive, newest first, also those of other computers.
    pub fn copies(&self, config: &Config) -> Result<Vec<OnDrive>> {
        let own = config.public_key.as_ref().map(archive::key_id);
        let mut copies = copies(&self.items()?, own.as_deref().unwrap_or_default());
        copies.sort_by_key(|copy| Reverse(copy.created));
        Ok(copies)
    }

    /// Protects a copy from being deleted automatically, or stops protecting it.
    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        let notes = [(PINNED.to_owned(), pinned.to_string())].into();
        self.set_notes(id, &notes)
    }

    /// Downloads a backup and unpacks it. Returns where the files are.
    ///
    /// Whether the password is right turns out before the long download.
    pub fn restore(
        &self,
        what: &Restoring<'_>,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(Step),
    ) -> Result<(PathBuf, Restored)> {
        progress(Step::Starting);
        let items = self.items()?;
        let item = items
            .iter()
            .find(|item| item.id == what.id)
            .ok_or(Error::Missing)?;
        let name = archive::read_name(&item.name).ok_or(Error::Missing)?;
        let failed = |source| sysel_core::Error::Io {
            action: format!("cannot write to {}", what.folder.display()),
            source,
        };
        // On the same disk as the files, as the user has chosen one with space.
        let temporary = tempfile::Builder::new()
            .prefix(".sysel-")
            .tempdir_in(what.folder)
            .map_err(failed)?;
        let path = temporary.path().join(&item.name);
        // The manifest is not needed: Google knows the checksum as well.
        let keys = items
            .iter()
            .filter(|other| other.note(KIND) == "key" && other.note(KEY) == item.note(KEY));
        for (number, key) in keys.enumerate() {
            // A name from elsewhere could lead out of the folder.
            let path = temporary.path().join(format!("sysel-key-{number}.age"));
            let mut file = File::create(path).map_err(failed)?;
            self.download(key, 0, None, &mut file, cancel, &mut |_| {})?;
        }

        let total = item.size();
        let mut file = Hashing::new(File::create_new(&path).map_err(failed)?);
        let mut report = |bytes| progress(Step::Downloading { bytes, total });
        self.download(item, 0, Some(START), &mut file, cancel, &mut report)?;
        let key = key_for(&path, name.encrypted, what)?;
        self.download(item, START.min(total), None, &mut file, cancel, &mut report)?;
        file.inner.sync_all().map_err(failed)?;
        let sha256 = file.finish();
        if item.sha256.as_ref().is_some_and(|right| *right != sha256) {
            return Err(Error::BadDownload);
        }

        check(cancel)?;
        let folder = what.folder.join(archive_folder(&item.name));
        let mut report = Step::sender(progress);
        let restored = archive::restore(&path, key.as_ref(), &folder, cancel, &mut report)?;
        Ok((folder, restored))
    }
}

fn key_for(path: &Path, encrypted: bool, what: &Restoring<'_>) -> Result<Option<RecoveryKey>> {
    if !encrypted {
        return Ok(None);
    }
    Ok(Some(archive::unlock(path, what.password, what.locked)?))
}

/// `apps_20261231T190000Z` for `apps_20261231T190000Z.tar.zst.age`.
pub fn archive_folder(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn manifest_name(archive: &str) -> String {
    archive::manifest_path(Path::new(archive))
        .to_string_lossy()
        .into_owned()
}

fn notes(kind: &str, key_id: &str) -> Notes {
    [(KIND, kind), (KEY, key_id)]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .into()
}

/// The archives among `items`.
fn copies(items: &[Item], own_key: &str) -> Vec<OnDrive> {
    let archives = items.iter().filter(|item| item.note(KIND) == "archive");
    archives
        .filter_map(|item| {
            let name = archive::read_name(&item.name)?;
            Some(OnDrive {
                id: item.id.clone(),
                name: item.name.clone(),
                job: name.job,
                created: name.created,
                size: item.size(),
                pinned: item.note(PINNED) == "true",
                own: item.note(KEY) == own_key,
            })
        })
        .collect()
}

/// The copies of `job` that the rules do not keep. `new` stays in any case, and so
/// does what the user wants to keep, on the Drive or in the folder.
fn outdated<'a>(
    copies: &'a [OnDrive],
    job: &Job,
    retention: &Retention,
    pinned: &BTreeSet<String>,
    new: &str,
) -> Vec<&'a OnDrive> {
    let own = || copies.iter().filter(|copy| copy.own && copy.job == job.id);
    let times: Vec<Timestamp> = own().map(|copy| copy.created).collect();
    let kept = retention.keep(&times, &TimeZone::system());
    own()
        .filter(|copy| {
            !(copy.name == new
                || copy.pinned
                || pinned.contains(&copy.name)
                || kept.contains(&copy.created))
        })
        .collect()
}
