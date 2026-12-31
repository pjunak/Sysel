//! Locked recovery keys next to the backups.
//!
//! A disk with backups should be all that is needed to open them on another
//! computer, apart from the password. So each folder with encrypted backups also
//! holds the locked key, for example `sysel-key-1f0c9a7be254.age`.

use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use age::secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};

use crate::crypto::{LockedKey, PublicKey, RecoveryKey};
use crate::{Error, Result};

const PREFIX: &str = "sysel-key-";
const SUFFIX: &str = ".age";

/// Longest file that is taken for a locked key.
const MAX_BYTES: u64 = 64 * 1024;

/// Puts `locked` into `folder`, or updates it after a change of the password.
///
/// The name depends on the key. A new key therefore never replaces the one that
/// older backups need.
///
/// # Errors
///
/// Fails if the file cannot be written.
pub fn save_key(folder: &Path, key: &PublicKey, locked: &LockedKey) -> Result<()> {
    let digest = hex::encode(Sha256::digest(key.to_string()));
    let path = folder.join(format!("{PREFIX}{}{SUFFIX}", &digest[..12]));
    if read(&path).as_ref() == Some(locked) {
        return Ok(());
    }
    let failed = |e| Error::io("cannot write", &path, e);
    fs::create_dir_all(folder).map_err(failed)?;
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(failed)?;
    file.write_all(locked.as_str().as_bytes()).map_err(failed)?;
    file.as_file().sync_all().map_err(failed)?;
    file.persist(&path).map_err(|e| failed(e.error))?;
    Ok(())
}

/// Turns what the user typed into the key that opens `archive`.
///
/// That is either the password or the recovery key itself. The password is tried
/// on every locked key next to the archive, and on `also`, the one from the
/// settings.
///
/// # Errors
///
/// Returns [`Error::Key`] if it does not open the archive.
pub fn unlock(
    archive: &Path,
    secret: &SecretString,
    also: Option<&LockedKey>,
) -> Result<RecoveryKey> {
    if RecoveryKey::looks_like_one(secret.expose_secret()) {
        return RecoveryKey::parse(secret.expose_secret());
    }
    let mut candidates = locked_keys(archive.parent().unwrap_or_else(|| Path::new(".")));
    if let Some(also) = also
        && !candidates.contains(also)
    {
        candidates.push(also.clone());
    }
    let mut result = Err(Error::Key(
        "there is no key file next to this backup, so a password cannot open it. Enter the \
         recovery key itself"
            .into(),
    ));
    for candidate in candidates {
        match candidate.unlock(secret) {
            Ok(key) if opens(&key, archive)? => return Ok(key),
            Ok(_) => {
                result = Err(Error::Key(
                    "the password is right, but it belongs to the key of other backups".into(),
                ));
            }
            Err(error) => result = Err(error),
        }
    }
    result
}

/// Whether `key` fits. Only the start of the archive is read.
fn opens(key: &RecoveryKey, archive: &Path) -> Result<bool> {
    let file = File::open(archive).map_err(|e| Error::io("cannot read", archive, e))?;
    match key.decrypt(BufReader::new(file)) {
        Ok(_) => Ok(true),
        Err(Error::Key(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

fn locked_keys(folder: &Path) -> Vec<LockedKey> {
    let mut paths: Vec<PathBuf> = fs::read_dir(if folder == Path::new("") {
        Path::new(".")
    } else {
        folder
    })
    .into_iter()
    .flatten()
    .filter_map(|entry| Some(entry.ok()?.path()))
    .filter(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(PREFIX) && name.ends_with(SUFFIX))
    })
    .collect();
    paths.sort();
    paths.iter().filter_map(|path| read(path)).collect()
}

fn read(path: &Path) -> Option<LockedKey> {
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password(text: &str) -> SecretString {
        text.to_owned().into()
    }

    /// Something that only `key` opens.
    fn sealed(folder: &Path, key: &RecoveryKey) -> PathBuf {
        let path = folder.join("apps_20261231T190000Z.tar.zst.age");
        let mut writer = key.public_key().encrypt(Vec::new()).unwrap();
        writer.write_all(b"contents").unwrap();
        fs::write(&path, writer.finish().unwrap()).unwrap();
        path
    }

    #[test]
    fn a_folder_opens_with_the_password_alone() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let (old, new) = (RecoveryKey::generate(), RecoveryKey::generate());
        let archive = sealed(folder, &old);

        let typed = password("the first password");
        let error = unlock(&archive, &typed, None).unwrap_err();
        assert!(error.to_string().contains("no key file"), "{error}");

        save_key(folder, &old.public_key(), &old.lock(&typed).unwrap()).unwrap();
        // A second key does not replace the one that the archive needs.
        let other = password("the second password");
        save_key(folder, &new.public_key(), &new.lock(&other).unwrap()).unwrap();
        let key = unlock(&archive, &typed, None).unwrap();
        assert_eq!(key.public_key(), old.public_key());
        assert!(unlock(&archive, &other, None).is_err());

        // A changed password does replace the old one.
        let changed = password("the changed password");
        save_key(folder, &old.public_key(), &old.lock(&changed).unwrap()).unwrap();
        assert!(unlock(&archive, &typed, None).is_err());
        assert!(unlock(&archive, &changed, None).is_ok());
    }

    #[test]
    fn the_recovery_key_itself_works_without_any_file() {
        let folder = tempfile::tempdir().unwrap();
        let key = RecoveryKey::generate();
        let archive = sealed(folder.path(), &key);
        assert!(unlock(&archive, &key.to_secret_string(), None).is_ok());
    }
}
