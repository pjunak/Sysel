//! Backups on the user's Google Drive.
//!
//! - [`account`] signs in and keeps the permission,
//! - [`drive`] stores, lists and fetches single files, and
//! - [`copies`] decides what goes there, what is deleted and how to get it back.
//!
//! Sysel asks Google only for access to files that it has made itself. It cannot
//! see anything else on the user's Drive.

mod account;
mod copies;
mod drive;
#[cfg(test)]
mod fake;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use sysel_core::CancelToken;

use account::{Access, Registration, Vault};
pub use copies::{OnDrive, Restoring, Sent, archive_folder};

/// Where Google answers.
#[derive(Clone, Debug)]
struct Addresses {
    /// The page where the user signs in.
    sign_in: String,
    /// Hands out and takes back permissions.
    accounts: String,
    api: String,
    upload: String,
}

impl Addresses {
    fn real() -> Self {
        Self {
            sign_in: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            accounts: "https://oauth2.googleapis.com".into(),
            api: "https://www.googleapis.com/drive/v3".into(),
            upload: "https://www.googleapis.com/upload/drive/v3".into(),
        }
    }

    /// One made-up Google for everything, for trying the app without the real one.
    #[cfg(any(test, debug_assertions))]
    fn made_up(base: &str) -> Self {
        Self {
            sign_in: format!("{base}/sign-in"),
            accounts: base.to_owned(),
            api: format!("{base}/drive"),
            upload: format!("{base}/upload"),
        }
    }
}

/// What can go wrong between Sysel and Google, in words for the user.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Trying again later may help.
    #[error("Google Drive could not be reached: {0}")]
    Unreachable(String),
    #[error("Sysel is not signed in to Google. Sign in under Settings")]
    SignedOut,
    #[error("Google no longer accepts the sign-in. Sign in again under Settings")]
    Expired,
    #[error("your Google Drive is full. Make space there, or keep fewer copies")]
    Full,
    #[error("Google refused this: {0}")]
    Refused(String),
    #[error("it is not on Google Drive any more")]
    Missing,
    #[error(
        "what arrived at Google Drive differs from the backup, so it was deleted there. Check \
         the backup in the history"
    )]
    Damaged,
    #[error("the download from Google Drive is damaged. Try it again")]
    BadDownload,
    #[error("{0}")]
    SignIn(String),
    #[error(transparent)]
    Engine(#[from] sysel_core::Error),
}

type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// Whether the same may work later without anyone changing anything.
    pub fn is_temporary(&self) -> bool {
        match self {
            // What was damaged on its way may arrive the next time.
            Self::Unreachable(_) | Self::Damaged | Self::BadDownload => true,
            Self::Engine(error) => error.is_temporary(),
            _ => false,
        }
    }

    pub fn is_stop(&self) -> bool {
        matches!(self, Self::Engine(sysel_core::Error::Cancelled))
    }
}

/// The user's Google account, as far as Sysel has to do with it. Clones refer to
/// the same one.
#[derive(Clone)]
pub struct Google(Arc<Shared>);

struct Shared {
    client: Client,
    addresses: Addresses,
    /// Missing in a copy that was built without one.
    registration: Option<Registration>,
    vault: Box<dyn Vault>,
    access: Mutex<Option<Access>>,
    /// Remembers an unfinished upload, so that it can go on after a restart.
    unfinished: PathBuf,
    /// How long to wait before the second try. It doubles with each.
    patience: Duration,
}

impl Google {
    /// `name` is under which Windows keeps the permission, and `unfinished` the file
    /// that remembers an upload.
    pub fn new(name: &str, unfinished: PathBuf) -> std::result::Result<Self, String> {
        Self::at(
            Self::addresses(),
            Registration::built_in(),
            account::credential_manager(name).map_err(|e| e.to_string())?,
            unfinished,
            Duration::from_secs(1),
        )
        .map_err(|e| e.to_string())
    }

    #[cfg(not(debug_assertions))]
    fn addresses() -> Addresses {
        Addresses::real()
    }

    /// Only a copy that a developer has built can be sent elsewhere.
    #[cfg(debug_assertions)]
    fn addresses() -> Addresses {
        std::env::var("SYSEL_MADE_UP_GOOGLE")
            .map_or_else(|_| Addresses::real(), |base| Addresses::made_up(&base))
    }

    fn at(
        addresses: Addresses,
        registration: Option<Registration>,
        vault: Box<dyn Vault>,
        unfinished: PathBuf,
        patience: Duration,
    ) -> reqwest::Result<Self> {
        let client = Client::builder()
            .tls_backend_native()
            .user_agent(concat!("Sysel/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(60))
            // To Google, 308 means that an upload can go on.
            .redirect(Policy::none())
            .build()?;
        Ok(Self(Arc::new(Shared {
            client,
            addresses,
            registration,
            vault,
            access: Mutex::new(None),
            unfinished,
            patience,
        })))
    }

    /// Whether this is a copy that a developer tries out. See `addresses`.
    pub fn is_made_up(&self) -> bool {
        !self.0.addresses.sign_in.starts_with("https:")
    }

    fn access(&self) -> MutexGuard<'_, Option<Access>> {
        self.0.access.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits before try number `failures` + 1, unless the user stops everything.
    fn wait(&self, failures: u32, cancel: &CancelToken) -> Result<()> {
        let end = Instant::now() + self.0.patience * 2_u32.pow(failures.min(6));
        while Instant::now() < end {
            check(cancel)?;
            thread::sleep(self.0.patience.min(Duration::from_millis(100)));
        }
        check(cancel)
    }
}

fn check(cancel: &CancelToken) -> Result<()> {
    if cancel.is_cancelled() {
        Err(sysel_core::Error::Cancelled.into())
    } else {
        Ok(())
    }
}
