//! What a running operation is doing, for the interface.

/// One step of progress. Sizes are in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Progress<'a> {
    /// Connecting, or waiting for the first data.
    Starting,
    /// Reading the files. The total is not known in advance.
    Copying {
        /// Data read so far, before compression.
        bytes: u64,
        /// Which of the folders at the top it is in. Empty for the files next to
        /// them.
        folder: &'a str,
    },
    /// Reading the finished archive back to compare it with what was written.
    Checking {
        /// Data checked so far.
        bytes: u64,
        /// Size of the archive.
        total: u64,
    },
}

/// Receives progress. It is called often, so it must be quick.
pub type OnProgress<'a> = &'a mut dyn FnMut(Progress<'_>);
