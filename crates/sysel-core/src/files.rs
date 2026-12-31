//! Small helpers for files on this computer.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// Creates a new file that only its owner can read. Fails if it already exists.
///
/// On Windows, a file gets the permissions of its folder instead.
pub(crate) fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// The path in a form for comparing. Windows ignores upper and lower case.
pub(crate) fn comparable(path: &Path) -> PathBuf {
    if cfg!(windows) {
        path.to_string_lossy().to_lowercase().into()
    } else {
        path.to_owned()
    }
}

/// Makes text from elsewhere safe to show: one line, no control characters.
///
/// A server's messages could otherwise move the cursor or recolour a terminal.
pub(crate) fn printable(text: &str) -> String {
    text.split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
