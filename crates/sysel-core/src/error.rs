//! The one error type of the engine.
//!
//! Messages are written for the person whose backup failed: they say what
//! happened and, where there is one, what to do about it.

use std::io;
use std::path::{Path, PathBuf};

/// Result of an engine operation.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong in the engine.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Reading or writing on this computer failed.
    #[error("{action}: {source}")]
    Io {
        /// What was being done, for example `cannot write E:\Backups\x`.
        action: String,
        /// The operating system's error.
        source: io::Error,
    },

    /// The settings are wrong or incomplete.
    #[error("settings: {0}")]
    Config(String),

    /// The server did not answer. Trying again later may help.
    #[error("{server} could not be reached: {detail}")]
    Unreachable {
        /// Address of the server.
        server: String,
        /// What `ssh` said.
        detail: String,
    },

    /// The server's identity is unknown or has changed.
    #[error(
        "the identity of {server} is not confirmed, so nothing was sent to it. \
         {}", if *.changed {
            format!(
                "It is not the one that you confirmed before. Find out why first: the server \
                 may have been set up again, or something else may be answering in its place. \
                 `{command}` shows more"
            )
        } else {
            format!(
                "Run `{command}` once and compare the fingerprint before you accept it"
            )
        }
    )]
    HostKey {
        /// Address of the server.
        server: String,
        /// Command that shows the server's fingerprint and asks about it.
        command: String,
        /// Whether the user has confirmed a different identity before.
        changed: bool,
    },

    /// The server refused every key that `ssh` offered.
    #[error("{server} refused the sign-in. Sysel needs an SSH key that works without a password")]
    SignIn {
        /// Address of the server.
        server: String,
    },

    /// The files could not be read where they are.
    #[error("cannot read the files to back up: {0}")]
    Source(String),

    /// The data stopped early or does not add up.
    #[error("the backup is incomplete: {0}")]
    Incomplete(String),

    /// A finished archive differs from what was written.
    #[error("the archive failed its check: {0}")]
    Damaged(String),

    /// The recovery key is missing, malformed or not the right one.
    #[error("recovery key: {0}")]
    Key(String),

    /// The password that protects the settings is missing, wrong or too short.
    #[error("settings password: {0}")]
    SettingsPassword(String),

    /// Files could not be taken out of an archive.
    #[error("cannot restore: {0}")]
    Restore(String),

    /// Another run is already writing to the same folder.
    #[error("another backup is already writing to {}", .0.display())]
    Busy(PathBuf),

    /// The user stopped the run.
    #[error("stopped")]
    Cancelled,
}

impl Error {
    /// Wraps an I/O error together with the action and path it belongs to.
    pub(crate) fn io(action: &str, path: &Path, source: io::Error) -> Self {
        Self::Io {
            action: format!("{action} {}", path.display()),
            source,
        }
    }

    /// Whether the same run may succeed later without anyone changing anything.
    ///
    /// The scheduler retries only these. Retrying a refused sign-in, for
    /// example, could get this computer blocked by the server.
    #[must_use]
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            Self::Unreachable { .. } | Self::Incomplete(_) | Self::Busy(_)
        )
    }
}
