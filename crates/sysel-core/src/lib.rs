//! The backup engine of Sysel.
//!
//! It has no interface and starts nothing on its own. A program loads a
//! [`Config`], picks a [`Job`](config::Job) and calls [`Run::backup`]. The same
//! crate lists, checks and restores the results, see [`archive`].
//!
//! `docs/ARCHITECTURE.md` explains how the parts work together, and
//! `docs/SECURITY.md` what they protect against.

pub mod archive;
mod cancel;
pub mod config;
pub mod crypto;
pub mod disk;
mod error;
mod files;
pub mod history;
mod inspect;
pub mod job;
mod progress;
mod report;
mod retention;
mod schedule;
pub mod source;

/// Holds a secret as text and clears it from memory afterwards.
pub use age::secrecy;
pub use cancel::CancelToken;
pub use config::Config;
pub use error::{Error, Result};
pub use files::replace_file;
pub use job::{Outcome, Run};
pub use progress::{OnProgress, Progress};
pub use report::{Note, REPORT_NAME, Report};
pub use retention::Retention;
pub use schedule::Schedule;
