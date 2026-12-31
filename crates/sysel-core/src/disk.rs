//! Sizes and how full a disk is.

use std::path::Path;

use crate::{Error, Result};

/// Space on a disk, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    /// What this user can still write.
    pub free: u64,
    /// Size of the whole disk.
    pub total: u64,
}

/// Space on the disk that holds `folder`, which does not have to exist yet.
///
/// # Errors
///
/// Fails if the disk is not there.
pub fn space(folder: &Path) -> Result<Space> {
    // On Windows, even the top of a missing drive does not exist.
    let existing = folder
        .ancestors()
        .find(|path| path.is_dir())
        .ok_or_else(|| {
            Error::io(
                "cannot find the disk of",
                folder,
                std::io::ErrorKind::NotFound.into(),
            )
        })?;
    let space = fs4::statvfs(existing).map_err(|e| Error::io("cannot look at", existing, e))?;
    Ok(Space {
        free: space.available_space(),
        total: space.total_space(),
    })
}

/// A size for people, such as `1.4 GB`.
#[must_use]
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    // Rounding is fine here: the result has one decimal place.
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.95 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(1_000), "1.0 kB");
        assert_eq!(size_text(999_999), "1.0 MB");
        assert_eq!(size_text(3_141_592_653), "3.1 GB");
    }

    #[test]
    fn a_folder_that_does_not_exist_yet_is_on_the_disk_of_its_parent() {
        let folder = tempfile::tempdir().unwrap();
        let space = space(&folder.path().join("not/yet")).unwrap();
        assert!(space.free > 0 && space.free <= space.total);
    }
}
