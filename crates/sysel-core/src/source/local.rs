//! Reads a folder on this computer.
//!
//! Files that cannot be read, for example because another program has locked
//! them, are left out and listed in the report. Links are not followed.

use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use jiff::Timestamp;

use crate::cancel::CancelToken;
use crate::files::comparable;
use crate::progress::{OnProgress, Progress};
use crate::report::{REPORT_NAME, REPORT_VERSION, Report};
use crate::source::{FolderSize, Sizes};
use crate::{Error, Result};

/// How much of a file is read before the archive announces it.
///
/// On Windows, a file that another program has locked can often be opened, and
/// only reading it fails. By then it is too late to leave the file out.
const TRIAL_BYTES: u64 = 64 * 1024;

/// Writes everything in `root` except `exclude` to `output` as a tar archive.
pub(super) fn write_tar(
    root: &Path,
    exclude: &[String],
    output: &mut dyn Write,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Report> {
    let root = open_root(root)?;
    progress(Progress::Starting);
    let mut walk = Walk {
        root,
        exclude: exclusions(exclude),
        tar: tar::Builder::new(Counter {
            output,
            progress,
            bytes: 0,
            folder: String::new(),
        }),
        cancel,
        report: Report {
            version: REPORT_VERSION,
            ..Report::default()
        },
    };
    walk.add_folder(Path::new(""))?;
    walk.finish()
}

/// Adds up the sizes of everything in `root` except `exclude`.
pub(super) fn measure(root: &Path, exclude: &[String], cancel: &CancelToken) -> Result<Sizes> {
    let root = open_root(root)?;
    let exclude = exclusions(exclude);
    let mut sizes = Sizes::default();
    // Folders still to look at, each with its place in `sizes.folders`.
    let mut waiting = vec![(PathBuf::new(), None)];
    while let Some((relative, top)) = waiting.pop() {
        cancel.check()?;
        let Ok(entries) = fs::read_dir(root.join(&relative)) else {
            sizes.unreadable += 1;
            continue;
        };
        for entry in entries.flatten() {
            let path = relative.join(entry.file_name());
            let Ok(metadata) = entry.metadata() else {
                continue; // Removed a moment ago.
            };
            if metadata.is_symlink() || exclude.contains(&comparable(&path)) {
                continue;
            }
            if metadata.is_dir() {
                let top = top.unwrap_or_else(|| {
                    sizes.folders.push(FolderSize {
                        name: slashed(&path),
                        ..FolderSize::default()
                    });
                    sizes.folders.len() - 1
                });
                waiting.push((path, Some(top)));
            } else if metadata.is_file() {
                sizes.bytes += metadata.len();
                sizes.files += 1;
                if let Some(folder) = top.and_then(|top| sizes.folders.get_mut(top)) {
                    folder.bytes += metadata.len();
                    folder.files += 1;
                }
            }
        }
    }
    Ok(sizes)
}

/// Checks that the folder is there and can be read.
fn open_root(root: &Path) -> Result<PathBuf> {
    let failed = |e| Error::Source(format!("{}: {e}", root.display()));
    // On Windows this also turns the path into the form that has no length limit.
    let root = fs::canonicalize(root).map_err(failed)?;
    fs::read_dir(&root).map_err(failed)?;
    Ok(root)
}

fn exclusions(paths: &[String]) -> Vec<PathBuf> {
    paths
        .iter()
        .map(|path| comparable(Path::new(path)))
        .collect()
}

struct Walk<'a> {
    root: PathBuf,
    exclude: Vec<PathBuf>,
    tar: tar::Builder<Counter<'a>>,
    cancel: &'a CancelToken,
    report: Report,
}

impl Walk<'_> {
    /// Adds the contents of a folder. `relative` is empty for the top folder.
    fn add_folder(&mut self, relative: &Path) -> Result<()> {
        let listing = fs::read_dir(self.root.join(relative)).and_then(Iterator::collect);
        let mut entries: Vec<fs::DirEntry> = match listing {
            Ok(entries) => entries,
            Err(error) => {
                self.skip(relative, &error);
                return Ok(());
            }
        };
        entries.sort_by_key(fs::DirEntry::file_name);

        for entry in entries {
            self.cancel.check()?;
            let path = relative.join(entry.file_name());
            if !self.exclude.contains(&comparable(&path)) {
                self.add_entry(&entry, &path)?;
            }
        }
        Ok(())
    }

    fn add_entry(&mut self, entry: &fs::DirEntry, path: &Path) -> Result<()> {
        // The report has to be able to name every file exactly.
        if path.to_str().is_none() {
            self.report
                .skip(path.display().to_string(), "its name is not valid text");
            return Ok(());
        }
        // This describes a link itself, not what it points to.
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                self.skip(path, &error);
                return Ok(());
            }
        };
        if metadata.is_symlink() {
            self.report.skip(slashed(path), "links are not followed");
            Ok(())
        } else if metadata.is_dir() {
            if path.components().nth(1).is_none() {
                self.tar.get_mut().folder = slashed(path);
            }
            self.append(path, &metadata, io::empty())?;
            self.add_folder(path)
        } else if metadata.is_file() {
            if path.components().nth(1).is_none() {
                self.tar.get_mut().folder.clear();
            }
            self.add_file(path)
        } else {
            Ok(()) // Sockets, pipes and devices have no contents to save.
        }
    }

    fn add_file(&mut self, path: &Path) -> Result<()> {
        if path == Path::new(REPORT_NAME) {
            self.report
                .skip(slashed(path), "Sysel uses this name itself");
            return Ok(());
        }
        let opened = File::open(self.root.join(path)).and_then(|mut file| {
            let metadata = file.metadata()?;
            let mut start = Vec::new();
            if metadata.is_file() {
                (&mut file).take(TRIAL_BYTES).read_to_end(&mut start)?;
            }
            Ok((io::Cursor::new(start).chain(file), metadata))
        });
        match opened {
            Ok((contents, metadata)) if metadata.is_file() => {
                let mut contents = ExactReader::new(contents, metadata.len(), self.cancel);
                self.append(path, &metadata, &mut contents)?;
                self.report.files += 1;
                if let Some(problem) = contents.problem {
                    self.report
                        .skip(slashed(path), format!("saved only in part: {problem}"));
                }
            }
            Ok(_) => {} // Replaced by something else a moment ago.
            Err(error) => self.skip(path, &error),
        }
        Ok(())
    }

    fn append(&mut self, path: &Path, metadata: &Metadata, data: impl Read) -> Result<()> {
        let mut header = tar::Header::new_gnu();
        // The other mode cannot handle dates before 1970 on Windows.
        header.set_metadata_in_mode(
            metadata,
            if cfg!(windows) {
                tar::HeaderMode::Deterministic
            } else {
                tar::HeaderMode::Complete
            },
        );
        header.set_mtime(self.seconds_since_1970(path, metadata));
        if metadata.is_dir() {
            header.set_size(0);
        }
        let result = self.tar.append_data(&mut header, path, data);
        // Being stopped also shows up as a read error. Report the real cause.
        self.cancel.check()?;
        result.map_err(|error| match error.downcast::<BecameShorter>() {
            Ok(problem) => Error::Incomplete(format!("{}: {problem}", slashed(path))),
            Err(source) => cannot_write(source),
        })
    }

    /// The date of a file as `tar` stores it, which has no dates before 1970.
    fn seconds_since_1970(&mut self, path: &Path, metadata: &Metadata) -> u64 {
        let Ok(modified) = metadata.modified() else {
            return 0;
        };
        modified.duration_since(UNIX_EPOCH).map_or_else(
            |_| {
                self.report.warn(
                    slashed(path),
                    "saved without its date, which is before 1970",
                );
                0
            },
            |since| since.as_secs(),
        )
    }

    /// Records something that could not be read. What vanished is not missed.
    fn skip(&mut self, path: &Path, error: &io::Error) {
        if error.kind() != io::ErrorKind::NotFound {
            let path = if path == Path::new("") {
                ".".to_owned()
            } else {
                slashed(path)
            };
            self.report.skip(path, error.to_string());
        }
    }

    fn finish(mut self) -> Result<Report> {
        let data = serde_json::to_vec(&self.report)
            .map_err(|e| Error::Source(format!("cannot write the report: {e}")))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o600);
        header.set_mtime(Timestamp::now().as_second().try_into().unwrap_or(0));
        self.tar
            .append_data(&mut header, REPORT_NAME, data.as_slice())
            .and_then(|()| self.tar.finish())
            .map_err(cannot_write)?;
        Ok(self.report)
    }
}

fn cannot_write(source: io::Error) -> Error {
    Error::Io {
        action: "cannot write the archive".into(),
        source,
    }
}

/// The path as it is stored in the archive, on every system.
fn slashed(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Marks an error as coming from the file, not from the archive.
#[derive(Debug, thiserror::Error)]
#[error("it became shorter while it was read")]
struct BecameShorter;

/// Reads as many bytes as the archive was told to expect.
///
/// A file that grows is cut at the size it had. One that shrinks would corrupt
/// the archive, so it is an error. If the disk fails, zeros take the place of the
/// rest, since trying again would not help and the other files still matter.
struct ExactReader<'a, R> {
    file: R,
    remaining: u64,
    cancel: &'a CancelToken,
    /// Why the rest of the file could not be read.
    problem: Option<String>,
}

impl<'a, R: Read> ExactReader<'a, R> {
    fn new(file: R, size: u64, cancel: &'a CancelToken) -> Self {
        Self {
            file,
            remaining: size,
            cancel,
            problem: None,
        }
    }
}

impl<R: Read> Read for ExactReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 || buffer.is_empty() {
            return Ok(0);
        }
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("stopped"));
        }
        let wanted = usize::try_from(self.remaining).map_or(buffer.len(), |n| n.min(buffer.len()));
        let buffer = &mut buffer[..wanted];
        let read = if self.problem.is_some() {
            Ok(0)
        } else {
            self.file.read(buffer)
        };
        let read = match read {
            Ok(0) if self.problem.is_none() => return Err(io::Error::other(BecameShorter)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
            Ok(read) if read > 0 => read,
            failed => {
                if let Err(e) = failed {
                    self.problem = Some(e.to_string());
                }
                buffer.fill(0);
                buffer.len()
            }
        };
        self.remaining -= read as u64;
        Ok(read)
    }
}

/// Passes data on and reports how much there has been.
struct Counter<'a> {
    output: &'a mut dyn Write,
    progress: OnProgress<'a>,
    bytes: u64,
    /// The folder at the top that is being read.
    folder: String,
}

impl Write for Counter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let written = self.output.write(data)?;
        self.bytes += written as u64;
        (self.progress)(Progress::Copying {
            bytes: self.bytes,
            folder: &self.folder,
        });
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspect::{Ignore, copy_and_check};

    fn pack(root: &Path, exclude: &[&str]) -> (Vec<u8>, Report) {
        let exclude: Vec<_> = exclude.iter().map(|&path| path.to_owned()).collect();
        let mut tar = Vec::new();
        let report = write_tar(root, &exclude, &mut tar, &CancelToken::new(), &mut |_| {}).unwrap();
        (tar, report)
    }

    fn names(tar: &[u8]) -> Vec<String> {
        tar::Archive::new(tar)
            .entries()
            .unwrap()
            .map(|entry| String::from_utf8(entry.unwrap().path_bytes().into_owned()).unwrap())
            .collect()
    }

    #[test]
    fn everything_but_the_exclusions_is_packed() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("sub/cache")).unwrap();
        fs::write(root.path().join("žluťoučký kůň.txt"), "a").unwrap();
        fs::write(root.path().join("sub/b.txt"), "b").unwrap();
        fs::write(root.path().join("sub/cache/c.txt"), "c").unwrap();

        let (tar, report) = pack(root.path(), &["sub/cache"]);
        assert_eq!(
            names(&tar),
            ["sub", "sub/b.txt", "žluťoučký kůň.txt", REPORT_NAME]
        );
        assert_eq!(report.files, 2);

        // It passes the same check as an archive from a server.
        let checked = copy_and_check(
            &mut tar.as_slice(),
            &mut io::sink(),
            &mut Ignore,
            &CancelToken::new(),
            &mut |_| {},
        );
        assert_eq!(checked.unwrap(), report);
    }

    #[test]
    fn sizes_and_progress_go_by_the_folders_at_the_top() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("music/songs")).unwrap();
        fs::create_dir_all(root.path().join("wiki/deep")).unwrap();
        fs::write(root.path().join("a.txt"), "1").unwrap();
        fs::write(root.path().join("music/songs/x"), "22222").unwrap();
        fs::write(root.path().join("wiki/b"), "333").unwrap();
        fs::write(root.path().join("wiki/deep/c"), "4444").unwrap();

        let exclude = ["music/songs".to_owned()];
        let sizes = measure(root.path(), &exclude, &CancelToken::new()).unwrap();
        assert_eq!((sizes.bytes, sizes.files, sizes.unreadable), (8, 3, 0));
        let folder = |name: &str| {
            let found = sizes.folders.iter().find(|folder| folder.name == name);
            found.map(|folder| (folder.bytes, folder.files))
        };
        assert_eq!(folder("music"), Some((0, 0)));
        assert_eq!(folder("wiki"), Some((7, 2)));

        let mut seen = Vec::new();
        write_tar(
            root.path(),
            &[],
            &mut io::sink(),
            &CancelToken::new(),
            &mut |progress| {
                if let Progress::Copying { folder, .. } = progress
                    && seen.last().is_none_or(|last| last != folder)
                {
                    seen.push(folder.to_owned());
                }
            },
        )
        .unwrap();
        assert_eq!(seen, ["", "music", "wiki"]);
    }

    #[test]
    fn very_long_paths_are_kept() {
        let root = tempfile::tempdir().unwrap();
        let folder = "a-rather-long-folder-name/".repeat(12);
        // As in the program itself, this form has no length limit on Windows.
        let base = fs::canonicalize(root.path()).unwrap();
        let folder: PathBuf = Path::new(&folder).components().collect();
        fs::create_dir_all(base.join(&folder)).unwrap();
        fs::write(base.join(&folder).join("file.txt"), "x").unwrap();
        let (tar, _) = pack(root.path(), &[]);
        assert!(names(&tar).iter().any(|name| name.ends_with("file.txt")));
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let result = write_tar(
            Path::new("/no/such/folder"),
            &[],
            &mut io::sink(),
            &CancelToken::new(),
            &mut |_| {},
        );
        assert!(matches!(result, Err(Error::Source(_))));
    }

    #[test]
    fn a_file_that_shrinks_stops_the_backup() {
        let file = tempfile::tempfile().unwrap();
        let error = ExactReader::new(file, 10, &CancelToken::new())
            .read(&mut [0; 10])
            .unwrap_err();
        assert!(error.downcast::<BecameShorter>().is_ok());
    }

    #[test]
    fn what_a_failing_disk_cannot_read_becomes_zeros() {
        /// Fails after the first bytes, like a disk with a bad spot.
        struct BadSpot(bool);
        impl Read for BadSpot {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if std::mem::replace(&mut self.0, true) {
                    return Err(io::Error::other("bad spot"));
                }
                buffer[..3].fill(b'x');
                Ok(3)
            }
        }
        let cancel = CancelToken::new();
        let mut reader = ExactReader::new(BadSpot(false), 10, &cancel);
        let mut contents = Vec::new();
        reader.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"xxx\0\0\0\0\0\0\0");
        assert_eq!(reader.problem.as_deref(), Some("bad spot"));
    }

    #[test]
    fn stopping_works_in_the_middle_of_a_file() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("large"), vec![1; 4 * 1024 * 1024]).unwrap();
        let cancel = CancelToken::new();
        let mut copied = 0;
        let result = write_tar(
            root.path(),
            &[],
            &mut io::sink(),
            &cancel,
            &mut |progress| {
                if let Progress::Copying { bytes, .. } = progress {
                    copied = bytes;
                    cancel.cancel();
                }
            },
        );
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert!(copied < 1024 * 1024, "{copied} bytes were still copied");
    }

    #[test]
    fn a_file_from_before_1970_is_saved_without_its_date() {
        let root = tempfile::tempdir().unwrap();
        let file = File::create(root.path().join("old")).unwrap();
        file.set_modified(UNIX_EPOCH - std::time::Duration::from_secs(86_400))
            .unwrap();
        let (tar, report) = pack(root.path(), &[]);
        assert_eq!(report.files, 1);
        assert_eq!(report.warnings[0].path, "old");
        let mut archive = tar::Archive::new(tar.as_slice());
        let entry = archive.entries().unwrap().next().unwrap().unwrap();
        assert_eq!(entry.header().mtime().unwrap(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn locked_files_are_reported_and_do_not_stop_the_backup() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = tempfile::tempdir().unwrap();
        for name in ["closed to others", "contents locked", "free"] {
            fs::write(root.path().join(name), "x").unwrap();
        }
        let _closed = File::options()
            .read(true)
            .share_mode(0)
            .open(root.path().join("closed to others"))
            .unwrap();
        let locked = File::options()
            .write(true)
            .open(root.path().join("contents locked"))
            .unwrap();
        locked.lock().unwrap();

        let (_, report) = pack(root.path(), &[]);
        assert_eq!((report.files, report.skipped_total), (1, 2), "{report:?}");
    }

    #[cfg(windows)]
    #[test]
    fn junctions_are_reported_and_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        fs::write(root.path().join("real"), "x").unwrap();
        fs::write(target.path().join("elsewhere"), "x").unwrap();
        // Unlike other links, these need no administrator.
        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(root.path().join("junction"))
            .arg(target.path())
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let (_, report) = pack(root.path(), &[]);
        assert_eq!(report.files, 1);
        assert_eq!(report.skipped[0].path, "junction");
    }

    #[cfg(windows)]
    #[test]
    fn exclusions_ignore_case_as_windows_does() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("Cache")).unwrap();
        fs::write(root.path().join("Cache/c.txt"), "c").unwrap();
        fs::write(root.path().join("a.txt"), "a").unwrap();
        let (tar, _) = pack(root.path(), &["cache"]);
        assert_eq!(names(&tar), ["a.txt", REPORT_NAME]);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_reported_and_not_followed() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("real"), "x").unwrap();
        std::os::unix::fs::symlink("/", root.path().join("link")).unwrap();
        let (_, report) = pack(root.path(), &[]);
        assert_eq!(report.files, 1);
        assert_eq!(report.skipped[0].path, "link");
    }
}
