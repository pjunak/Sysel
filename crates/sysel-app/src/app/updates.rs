//! Looks for new versions of Sysel and installs them.
//!
//! The installer comes from GitHub. It is started only if it was signed with the
//! key whose public half is in `tauri.conf.json`, for exactly the version that was
//! announced.

use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use std::{io, thread};

use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use sysel_core::config::App;
use tauri::AppHandle;
use tauri::utils::platform::bundle_type;
use tauri_plugin_updater::{Update, UpdaterExt};

use super::status::sentence;
use super::worker::{Files, Worker};
use super::{system, window};

/// Where a version is described. Its number follows.
const RELEASE_PAGE: &str = "https://github.com/pjunak/sysel/releases/tag/v";

/// Time after the start for more important things.
const SETTLE: Duration = Duration::from_secs(120);

/// How often to see whether there is something to do.
const TICK: Duration = Duration::from_secs(600);

/// Longest time to wait for the answer to whether there is a new version.
const PATIENCE: Duration = Duration::from_secs(30);

const LOOK_AGAIN: SignedDuration = SignedDuration::from_hours(24);
const TRY_AGAIN: SignedDuration = SignedDuration::from_hours(1);

type Answer<T> = Result<T, String>;

/// A handle. Clones refer to the same state.
#[derive(Clone)]
pub struct Updates(Arc<Shared>);

struct Shared {
    app: AppHandle,
    files: Files,
    worker: Worker,
    /// A newer version, once one was found.
    found: Mutex<Option<Update>>,
}

/// What the window shows.
#[derive(Serialize)]
pub struct State {
    version: String,
    /// Whether this copy can update itself.
    possible: bool,
    /// The newer version that can be installed.
    found: Option<String>,
}

impl Updates {
    pub fn new(app: AppHandle, files: Files, worker: Worker) -> Self {
        Self(Arc::new(Shared {
            app,
            files,
            worker,
            found: Mutex::new(None),
        }))
    }

    /// Looks for updates once a day, as long as the app runs.
    pub fn start(&self) -> io::Result<()> {
        if !self.is_possible() {
            return Ok(());
        }
        let updates = self.clone();
        thread::Builder::new()
            .name("updates".into())
            .spawn(move || updates.work())
            .map(drop)
    }

    /// What to show. A version that is on the screen needs no message any more.
    pub fn state(&self) -> State {
        let found = self.version_found();
        if let Some(version) = &found {
            self.0.worker.is_news(version);
        }
        State {
            version: self.0.app.package_info().version.to_string(),
            possible: self.is_possible(),
            found,
        }
    }

    /// Asks GitHub whether there is a newer version.
    pub async fn look(&self) -> Answer<()> {
        if !self.is_possible() {
            return Err("This copy of Sysel cannot update itself.".into());
        }
        let updater = self.0.app.updater_builder().timeout(PATIENCE);
        let found = async { updater.build()?.check().await }
            .await
            .map_err(|e| failed("Looking for updates failed", &e))?;
        *self.found() = found;
        Ok(())
    }

    /// Installs the version that was found. If that works, it ends the app, and the
    /// installer starts the new one with `option`.
    pub async fn install(&self, option: &str) -> Answer<()> {
        const BUSY: &str = "Sysel is busy right now. Update when it is done.";
        if self.found().is_none() {
            return Err("There is no update to install.".into());
        }
        if self.0.worker.is_busy() {
            return Err(BUSY.into());
        }
        // Asked again, since the version may have been replaced or withdrawn, and
        // because this is where the new app learns how to start.
        let updater = self.0.app.updater_builder().timeout(PATIENCE);
        let failed = |e| failed("Nothing has changed, because the update failed", &e);
        let update = async {
            let updater = updater.installer_arg(option).build()?;
            updater.check().await
        }
        .await
        .map_err(failed)?;
        let Some(mut update) = update else {
            *self.found() = None;
            return Err("This update is no longer offered.".into());
        };
        // Only the short answer has to come quickly.
        update.timeout = None;
        let installer = update.download(|_, _| {}, || {}).await.map_err(failed)?;
        // A backup may have started during the download.
        let _hold = self.0.worker.hold().ok_or(BUSY)?;
        update.install(installer).map_err(failed)
    }

    /// Opens the page that says what is new.
    pub fn show_changes(&self) -> Answer<()> {
        let Some(version) = self.version_found() else {
            return Ok(());
        };
        Command::new("explorer.exe")
            .arg(format!("{RELEASE_PAGE}{version}"))
            .spawn()
            .map(drop)
            .map_err(|e| sentence(&e.to_string()))
    }

    /// Only an installed copy can be replaced by an installer, and only a build with
    /// a public key can tell whether that comes from the right person.
    fn is_possible(&self) -> bool {
        let plugins = &self.0.app.config().plugins.0;
        let key = plugins
            .get("updater")
            .and_then(|updater| updater["pubkey"].as_str());
        bundle_type().is_some() && key.is_some_and(|key| !key.is_empty())
    }

    fn found(&self) -> MutexGuard<'_, Option<Update>> {
        self.0.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn version_found(&self) -> Option<String> {
        self.found().as_ref().map(|update| update.version.clone())
    }

    fn work(&self) {
        thread::sleep(SETTLE);
        let mut next = Timestamp::now();
        loop {
            // Unreadable settings are the worker's business.
            if let Ok(config) = self.0.files.load_config() {
                let now = Timestamp::now();
                if config.app.look_for_updates && now >= next {
                    next = now + self.look_by_itself();
                }
                if let Some(version) = self.version_found()
                    // Whoever has the window open can see it there.
                    && !window::is_open(&self.0.app)
                    && may_disturb(&config.app, system::is_full_screen())
                {
                    if config.app.install_updates {
                        self.install_by_itself();
                    } else if self.0.worker.is_news(&version) {
                        self.announce(&version);
                    }
                }
            }
            thread::sleep(TICK);
        }
    }

    /// Returns how long to wait before the next time.
    fn look_by_itself(&self) -> SignedDuration {
        if let Err(error) = tauri::async_runtime::block_on(self.look()) {
            // Mostly there is just no network. The user need not know.
            eprintln!("Warning: {error}");
            return TRY_AGAIN;
        }
        LOOK_AGAIN
    }

    fn install_by_itself(&self) {
        if self.0.worker.is_busy() {
            return;
        }
        if let Err(error) = tauri::async_runtime::block_on(self.install(system::IN_TRAY)) {
            eprintln!("Warning: {error}");
            // Not again before the next look, or it would go on all day.
            *self.found() = None;
        }
    }

    fn announce(&self, version: &str) {
        let app = self.0.app.clone();
        let shown = system::tell(
            &format!("Sysel {version} is ready"),
            "Install it in the settings when it suits you.",
            move || window::open(&app, "settings"),
        );
        if let Err(error) = shown {
            eprintln!("Warning: {error}");
        }
    }
}

/// Whether an update may show itself now, or restart the app.
fn may_disturb(settings: &App, full_screen: bool) -> bool {
    !(full_screen && settings.updates_wait_for_full_screen)
}

/// Some messages of the updater end with a full stop, and some do not.
fn failed(what: &str, error: &tauri_plugin_updater::Error) -> String {
    format!("{what}: {}.", error.to_string().trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_leave_a_game_alone_unless_the_user_says_otherwise() {
        let mut settings = App::default();
        assert!(may_disturb(&settings, false));
        assert!(!may_disturb(&settings, true));
        settings.updates_wait_for_full_screen = false;
        assert!(may_disturb(&settings, true));
    }
}
