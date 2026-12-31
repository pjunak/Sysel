//! Checks, restores and exports archives.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use super::read_manifest;
use super::write::hash_file;
use crate::cancel::CancelToken;
use crate::crypto::RecoveryKey;
use crate::files::create_private;
use crate::inspect::{Ignore, Visitor, copy_and_check};
use crate::progress::{OnProgress, Progress};
use crate::report::{Note, Report};
use crate::{Error, Result};

/// How every file made by `age` begins.
const AGE_MAGIC: &[u8] = b"age-encryption.org/v1";

/// Result of [`restore`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Number of files written.
    pub files: u64,
    /// Entries that this computer cannot hold, with the reason for each.
    pub skipped: Vec<Note>,
    /// What the archive says about itself, including files that were missing or
    /// incomplete when it was made.
    pub report: Report,
}

/// Checks that an archive is undamaged.
///
/// The checksum needs only the manifest. An encrypted archive can be read through
/// only with the recovery key, so without it the result is `None`.
///
/// # Errors
///
/// Returns [`Error::Damaged`] if the archive has changed or is not readable, and
/// [`Error::Key`] if there is neither a manifest nor a key to check it with.
pub fn verify(
    archive: &Path,
    key: Option<&RecoveryKey>,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Option<Report>> {
    let manifest = read_manifest(archive);
    if let Some(manifest) = &manifest {
        let (size, sha256) = hash_file(archive, manifest.size, cancel, progress)?;
        if size != manifest.size || sha256 != manifest.sha256 {
            return Err(Error::Damaged("it has changed since it was made".into()));
        }
    }
    if key.is_none() && is_encrypted(archive)? {
        return match manifest {
            Some(_) => Ok(None),
            None => Err(Error::Key(
                "there is no .json file with a checksum next to this backup, so checking it \
                 needs the password"
                    .into(),
            )),
        };
    }
    read_through(archive, key, &mut io::sink(), &mut Ignore, cancel, progress).map(Some)
}

/// Writes the contents of an archive into `target`, which must be new or empty.
///
/// Entries that cannot exist on this computer are skipped and listed. If the
/// archive turns out to be damaged, the files before that point stay in `target`.
///
/// # Errors
///
/// Fails if the target is in use, the key is wrong or the archive is damaged.
pub fn restore(
    archive: &Path,
    key: Option<&RecoveryKey>,
    target: &Path,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Restored> {
    let failed = |e| Error::io("cannot write to", target, e);
    fs::create_dir_all(target).map_err(failed)?;
    if fs::read_dir(target).map_err(failed)?.next().is_some() {
        return Err(Error::Restore(format!(
            "{} is not empty. Choose a new folder, so that nothing is overwritten",
            target.display()
        )));
    }
    // On Windows this also lifts the limit on the length of paths.
    let mut unpack = Unpack {
        target: fs::canonicalize(target).map_err(failed)?,
        links: Vec::new(),
        result: Restored::default(),
    };
    unpack.result.report =
        read_through(archive, key, &mut io::sink(), &mut unpack, cancel, progress)?;
    unpack.create_links()?;
    Ok(unpack.result)
}

/// Saves the plain `tar` from inside an archive.
///
/// It keeps owners, permissions and links, which makes it the right form for
/// putting files back on a server.
///
/// # Errors
///
/// Fails if `target` exists, the key is wrong or the archive is damaged.
pub fn export(
    archive: &Path,
    key: Option<&RecoveryKey>,
    target: &Path,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Report> {
    let failed = |e| Error::io("cannot write", target, e);
    let mut file = create_private(target).map_err(failed)?;
    let result = read_through(archive, key, &mut file, &mut Ignore, cancel, progress)
        .and_then(|report| file.sync_all().map(|()| report).map_err(failed));
    if result.is_err() {
        drop(file);
        let _ = fs::remove_file(target);
    }
    result
}

/// Decrypts, decompresses and checks an archive while copying it to `output`.
fn read_through(
    archive: &Path,
    key: Option<&RecoveryKey>,
    output: &mut dyn Write,
    visitor: &mut impl Visitor,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Report> {
    progress(Progress::Starting);
    let failed = |e| Error::io("cannot read", archive, e);
    let file = BufReader::new(File::open(archive).map_err(failed)?);
    let compressed: Box<dyn Read> = match (is_encrypted(archive)?, key) {
        (true, Some(key)) => key.decrypt(file)?,
        (true, None) => {
            return Err(Error::Key("it is needed to open this backup".into()));
        }
        (false, _) => Box::new(file),
    };
    let mut tar = zstd::Decoder::new(compressed).map_err(failed)?;
    copy_and_check(&mut tar, output, visitor, cancel, progress).map_err(|error| match error {
        // The transfer was complete when the archive was made.
        Error::Incomplete(detail) => Error::Damaged(detail),
        other => other,
    })
}

/// Whether opening an archive needs the recovery key.
///
/// Goes by the contents, since anyone can rename a file.
///
/// # Errors
///
/// Fails if the file cannot be read.
pub fn is_encrypted(archive: &Path) -> Result<bool> {
    let failed = |e| Error::io("cannot read", archive, e);
    let mut file = BufReader::new(File::open(archive).map_err(failed)?);
    Ok(file.fill_buf().map_err(failed)?.starts_with(AGE_MAGIC))
}

/// Writes entries to disk.
///
/// The archive is not trusted: it may have been changed by someone, or come from
/// a server that was. No entry can end up outside `target` or replace a file.
struct Unpack {
    target: PathBuf,
    /// Links are created last, so that no file can be written through one.
    links: Vec<(String, PathBuf, PathBuf)>,
    result: Restored,
}

impl Visitor for Unpack {
    fn visit<R: Read>(&mut self, entry: &mut tar::Entry<'_, R>) -> Result<()> {
        let name = entry.path_bytes().into_owned();
        let Ok(name) = String::from_utf8(name) else {
            let shown = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            self.skip(shown, "its name is not valid text");
            return Ok(());
        };
        let relative = match safe_path(&name, cfg!(windows))? {
            Ok(relative) => relative,
            Err(reason) => {
                self.skip(name, reason);
                return Ok(());
            }
        };
        let path = self.target.join(relative);
        let kind = entry.header().entry_type();

        let result = if kind.is_dir() {
            fs::create_dir_all(&path)
        } else if kind.is_file() {
            unpack_file(entry, &path).map(|()| self.result.files += 1)
        } else if kind.is_symlink() {
            if let Ok(Some(target)) = entry.link_name() {
                self.links
                    .push((name.clone(), path.clone(), target.into_owned()));
            }
            Ok(())
        } else {
            self.skip(name, "it is a special file");
            return Ok(());
        };
        match result {
            Ok(()) => Ok(()),
            Err(e) if is_name_clash(&e) => {
                self.skip(name, "another entry already has this name on this computer");
                Ok(())
            }
            Err(e) => Err(Error::io("cannot restore", &path, e)),
        }
    }
}

impl Unpack {
    fn skip(&mut self, path: String, reason: &str) {
        self.result.skipped.push(Note {
            path,
            reason: reason.into(),
        });
    }

    #[cfg(unix)]
    fn create_links(&mut self) -> Result<()> {
        for (name, path, target) in std::mem::take(&mut self.links) {
            match std::os::unix::fs::symlink(target, &path) {
                Ok(()) => {}
                Err(e) if is_name_clash(&e) => {
                    self.skip(name, "another entry already has this name on this computer");
                }
                Err(e) => return Err(Error::io("cannot restore", &path, e)),
            }
        }
        Ok(())
    }

    /// Windows lets only administrators create links, and a link from a Linux
    /// server would rarely lead anywhere.
    #[cfg(not(unix))]
    fn create_links(&mut self) -> Result<()> {
        for (name, _, target) in std::mem::take(&mut self.links) {
            self.skip(name, &format!("it is a link to {}", target.display()));
        }
        Ok(())
    }
}

/// Whether the name is taken, for example by a file whose name differs only in
/// upper and lower case.
fn is_name_clash(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory
    )
}

fn unpack_file<R: Read>(entry: &mut tar::Entry<'_, R>, path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = create_private(path)?;
    io::copy(entry, &mut file)?;
    if let Ok(seconds) = entry.header().mtime()
        && let Some(time) = UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
    {
        file.set_modified(time)?;
    }
    #[cfg(unix)]
    if let Ok(mode) = entry.header().mode() {
        use std::os::unix::fs::PermissionsExt;
        // Not the bits above, which let a program run as its owner.
        file.set_permissions(fs::Permissions::from_mode(mode & 0o777))?;
    }
    Ok(())
}

/// Turns the name of an entry into a path inside the target folder.
///
/// The outer error is for names that try to leave the folder. Sysel never writes
/// those, so the archive is not to be trusted. The inner one is for names that
/// are fine on Linux but impossible on Windows.
fn safe_path(name: &str, windows: bool) -> Result<Result<PathBuf, &'static str>> {
    let mut path = PathBuf::new();
    let mut possible = true;
    for part in name.strip_suffix('/').unwrap_or(name).split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains('\0') {
            return Err(Error::Restore(format!(
                "the archive contains an unsafe path: {name:?}"
            )));
        }
        possible &= !windows || is_possible_on_windows(part);
        path.push(part);
    }
    if possible {
        Ok(Ok(path))
    } else {
        Ok(Err("Windows does not allow this name"))
    }
}

/// Whether Windows can have a file with this name, and would not treat it as
/// something else, such as a device or a hidden stream of another file.
fn is_possible_on_windows(name: &str) -> bool {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

    let forbidden = |c: char| c.is_control() || "<>:\"/\\|?*".contains(c);
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_uppercase();
    let is_port = ["COM", "LPT"].iter().any(|port| {
        stem.strip_prefix(port).is_some_and(|number| {
            matches!(
                number,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    !name.contains(forbidden)
        && !name.ends_with(['.', ' '])
        && !is_port
        && !DEVICES.contains(&stem.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{REPORT_NAME, REPORT_VERSION};

    /// Makes a plain archive from `(name, kind, contents or link target)`.
    fn archive(folder: &Path, entries: &[(&str, tar::EntryType, &str)]) -> PathBuf {
        let mut builder = tar::Builder::new(Vec::new());
        let mut files = 0;
        for &(name, kind, data) in entries {
            let mut header = tar::Header::new_gnu();
            // Set the name directly, as the library would refuse a bad one.
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(kind);
            header.set_mode(0o4755);
            header.set_mtime(1_000_000_000);
            if kind.is_symlink() {
                header.set_link_name(data).unwrap();
                header.set_size(0);
                header.set_cksum();
                builder.append(&header, io::empty()).unwrap();
            } else {
                files += u64::from(kind.is_file());
                header.set_size(data.len() as u64);
                header.set_cksum();
                builder.append(&header, data.as_bytes()).unwrap();
            }
        }
        let report = serde_json::to_vec(&Report {
            version: REPORT_VERSION,
            files,
            ..Report::default()
        })
        .unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_size(report.len() as u64);
        builder
            .append_data(&mut header, REPORT_NAME, report.as_slice())
            .unwrap();
        let path = folder.join("archive.tar.zst");
        let tar = builder.into_inner().unwrap();
        fs::write(&path, zstd::encode_all(tar.as_slice(), 1).unwrap()).unwrap();
        path
    }

    fn try_restore(archive: &Path, target: &Path) -> Result<Restored> {
        restore(archive, None, target, &CancelToken::new(), &mut |_| {})
    }

    const FILE: tar::EntryType = tar::EntryType::Regular;
    const LINK: tar::EntryType = tar::EntryType::Symlink;

    #[test]
    fn an_archive_that_nothing_can_check_is_not_called_undamaged() {
        let folder = tempfile::tempdir().unwrap();
        let archive = folder.path().join("lost.tar.zst.age");
        fs::write(&archive, [AGE_MAGIC, b"\nanything"].concat()).unwrap();
        let result = verify(&archive, None, &CancelToken::new(), &mut |_| {});
        assert!(matches!(result, Err(Error::Key(_))), "{result:?}");
    }

    #[test]
    fn files_get_their_contents_and_time_back() {
        let folder = tempfile::tempdir().unwrap();
        let archive = archive(folder.path(), &[("a/b.txt", FILE, "hello")]);
        let target = folder.path().join("new/target");
        let restored = try_restore(&archive, &target).unwrap();
        assert_eq!(restored.files, 1);
        let file = target.join("a/b.txt");
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello");
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(modified, UNIX_EPOCH + Duration::from_secs(1_000_000_000));
    }

    #[test]
    fn a_folder_with_files_in_it_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let archive = archive(folder.path(), &[("a", FILE, "")]);
        let result = try_restore(&archive, folder.path());
        assert!(matches!(result, Err(Error::Restore(_))));
    }

    #[test]
    fn entries_cannot_leave_the_folder() {
        for name in ["../evil", "/evil", "a/../../evil", "./evil", "a//evil"] {
            let folder = tempfile::tempdir().unwrap();
            let archive = archive(folder.path(), &[(name, FILE, "x")]);
            let result = try_restore(&archive, &folder.path().join("target"));
            assert!(matches!(result, Err(Error::Restore(_))), "{name}");
            assert!(!folder.path().join("evil").exists(), "{name}");
        }
    }

    #[test]
    fn a_file_cannot_be_written_through_a_link() {
        let folder = tempfile::tempdir().unwrap();
        let outside = folder.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let archive = archive(
            folder.path(),
            &[
                ("door", LINK, outside.to_str().unwrap()),
                ("door/evil", FILE, "x"),
            ],
        );
        let restored = try_restore(&archive, &folder.path().join("target")).unwrap();
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        assert_eq!(restored.skipped[0].path, "door");
    }

    #[test]
    fn a_second_entry_does_not_replace_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let archive = archive(folder.path(), &[("a", FILE, "1"), ("a", FILE, "2")]);
        let target = folder.path().join("target");
        let restored = try_restore(&archive, &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("a")).unwrap(), "1");
        assert_eq!(restored.skipped.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn restored_programs_do_not_run_as_their_owner() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let archive = archive(folder.path(), &[("tool", FILE, "x")]);
        let target = folder.path().join("target");
        try_restore(&archive, &target).unwrap();
        let mode = fs::metadata(target.join("tool"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o755);
    }

    #[test]
    fn names_that_windows_treats_specially_are_skipped_there() {
        for name in [
            "a:b", "nul", "NUL.txt", "com1", "LPT9.log", "dot.", "space ", "a\\b", "a?", "con .x",
        ] {
            assert!(!is_possible_on_windows(name), "{name}");
            assert!(safe_path(name, true).unwrap().is_err(), "{name}");
            assert!(safe_path(name, false).unwrap().is_ok(), "{name}");
        }
        for name in ["common", "null", ".env", "a.b.c", "com", "com10", "kůň"] {
            assert!(is_possible_on_windows(name), "{name}");
        }
    }

    #[test]
    fn a_damaged_archive_is_noticed_and_a_failed_export_removed() {
        let folder = tempfile::tempdir().unwrap();
        let archive = archive(folder.path(), &[("a", FILE, "hello")]);
        let bytes = fs::read(&archive).unwrap();
        fs::write(&archive, &bytes[..bytes.len() / 2]).unwrap();
        let cancel = CancelToken::new();
        assert!(matches!(
            verify(&archive, None, &cancel, &mut |_| {}),
            Err(Error::Damaged(_))
        ));
        let target = folder.path().join("plain.tar");
        assert!(export(&archive, None, &target, &cancel, &mut |_| {}).is_err());
        assert!(!target.exists());
    }
}
