//! How full a disk is.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_does_not_exist_yet_is_on_the_disk_of_its_parent() {
        let folder = tempfile::tempdir().unwrap();
        let space = space(&folder.path().join("not/yet")).unwrap();
        assert!(space.free > 0 && space.free <= space.total);
    }
}
