//! What the window can ask for. Each command is thin: it calls the engine or the
//! worker and turns errors into sentences.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::Timestamp;
use serde::Serialize;
use sysel_core::archive::{self, Restored};
use sysel_core::config::{App, Id, Job, Server, Source};
use sysel_core::crypto::{
    MIN_PASSWORD_CHARS, MIN_SETTINGS_PASSWORD_CHARS, RecoveryKey, SettingsLock,
};
use sysel_core::history::{History, Record};
use sysel_core::secrecy::{ExposeSecret, SecretString};
use sysel_core::source::{self, HostKey, Sizes, default_ssh};
use sysel_core::{
    CancelToken, Config, Error, Note, Report, Result, Retention, Run, Schedule, disk,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use super::google::{self, Google, Restoring, archive_folder};
use super::lock::Lock;
use super::status::{Status, Step, sentence};
use super::system;
use super::updates::{self, Updates};
use super::worker::{Files, Worker};

/// Everything that the commands work with. Clones share the same state.
#[derive(Clone)]
pub struct Backend {
    files: Files,
    worker: Worker,
    lock: Lock,
    /// Held while the settings are changed, so that no change gets lost.
    editing: Arc<Mutex<()>>,
    /// Stops the restore or trial that the user is waiting for.
    task: Arc<Mutex<CancelToken>>,
    /// The identity that the user is comparing right now.
    stranger: Arc<Mutex<Option<HostKey>>>,
}

type Answer<T> = std::result::Result<T, String>;

impl Backend {
    pub fn new(files: Files, worker: Worker, lock: Lock) -> Self {
        Self {
            files,
            worker,
            lock,
            editing: Arc::default(),
            task: Arc::default(),
            stranger: Arc::default(),
        }
    }

    /// Changes the settings, if the user may. They are checked before they are saved.
    fn edit(&self, change: impl FnOnce(&mut Config) -> Result<()>) -> Result<()> {
        let _guard = self.editing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut config = self.files.load_config()?;
        self.lock.check_for(&config)?;
        change(&mut config)?;
        config.save(&self.files.config())?;
        self.worker.refresh();
        Ok(())
    }

    /// Fails if the settings are locked. For everything that changes what Sysel
    /// does without going through [`edit`](Self::edit), and for what would let
    /// someone reach a server with the user's key.
    fn check_lock(&self) -> Answer<()> {
        self.lock.check().map_err(|error| explain(&error))
    }

    /// A token for a new task. The one before it is stopped.
    fn begin_task(&self) -> CancelToken {
        let token = CancelToken::new();
        let mut task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *task, token.clone()).cancel();
        token
    }
}

fn explain(error: &Error) -> String {
    sentence(&error.to_string())
}

/// Runs something slow without blocking the window.
async fn slowly<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Answer<T> {
    at_google(move || work().map_err(google::Error::from)).await
}

/// The same for something that may fail because of Google.
async fn at_google<T: Send + 'static>(
    work: impl FnOnce() -> std::result::Result<T, google::Error> + Send + 'static,
) -> Answer<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| "Sysel made an internal mistake.".to_owned())?
        .map_err(|error| sentence(&error.to_string()))
}

/// The settings, for the window.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    config: Config,
    has_password: bool,
    /// Fewest characters that a password can have.
    min_password: usize,
    has_settings_password: bool,
    min_settings_password: usize,
    /// Whether that password has to be entered before anything can be changed.
    locked: bool,
    starts_with_windows: bool,
    /// Where Sysel's own SSH key is, or will be once it is made.
    ssh_key_file: PathBuf,
    /// Whether this copy can use Google Drive at all.
    google_possible: bool,
    /// The Google account that Sysel is signed in to.
    google_account: Option<String>,
    /// Where backups wait that are kept only on Google Drive.
    waiting_folder: PathBuf,
}

#[tauri::command]
pub fn settings(backend: State<'_, Backend>, google: State<'_, Google>) -> Answer<Settings> {
    let mut config = backend.files.load_config().map_err(|e| explain(&e))?;
    Ok(Settings {
        // The window has no use for the key itself.
        has_password: config.locked_key.take().is_some(),
        min_password: MIN_PASSWORD_CHARS,
        locked: backend.lock.is_closed(&config),
        has_settings_password: config.settings_lock.take().is_some(),
        min_settings_password: MIN_SETTINGS_PASSWORD_CHARS,
        config,
        starts_with_windows: system::starts_with_windows(),
        ssh_key_file: backend.files.ssh_key(),
        google_possible: google.is_possible(),
        google_account: google.account().unwrap_or_else(|error| {
            eprintln!("Warning: {error}");
            None
        }),
        waiting_folder: backend.files.waiting.clone(),
    })
}

#[tauri::command]
pub fn status(backend: State<'_, Backend>) -> Status {
    backend.worker.status()
}

#[tauri::command]
pub fn run_now(backend: State<'_, Backend>, job: Option<Id>) -> Answer<()> {
    match job {
        Some(job) => {
            backend.worker.run_now([job]);
            Ok(())
        }
        None => backend.worker.run_all().map_err(|e| explain(&e)),
    }
}

#[tauri::command]
pub fn stop(backend: State<'_, Backend>) {
    backend.worker.stop();
}

#[tauri::command]
pub fn pause(backend: State<'_, Backend>, paused: bool) -> Answer<()> {
    backend.check_lock()?;
    backend.worker.pause(paused);
    Ok(())
}

#[tauri::command]
pub fn skip_today(backend: State<'_, Backend>, skip: bool) -> Answer<()> {
    backend.check_lock()?;
    backend.worker.skip_today(skip).map_err(|e| explain(&e))
}

#[tauri::command]
pub fn save_general(
    backend: State<'_, Backend>,
    schedule: Schedule,
    retention: Retention,
    app: App,
) -> Answer<()> {
    backend
        .edit(|config| {
            config.schedule = schedule;
            config.retention = retention;
            config.app = app;
            Ok(())
        })
        .map_err(|e| explain(&e))
}

#[tauri::command]
pub fn start_with_windows(backend: State<'_, Backend>, start: bool) -> Answer<()> {
    backend.check_lock()?;
    let program = std::env::current_exe().map_err(|e| sentence(&e.to_string()))?;
    system::start_with_windows(start, &program).map_err(|e| sentence(&e.to_string()))
}

/// Adds a server, or changes the one with the same id.
#[tauri::command]
pub fn save_server(backend: State<'_, Backend>, server: Server) -> Answer<()> {
    backend
        .edit(|config| {
            match config
                .servers
                .iter_mut()
                .find(|other| other.id == server.id)
            {
                Some(other) => *other = server,
                None => config.servers.push(server),
            }
            Ok(())
        })
        .map_err(|e| explain(&e))
}

/// Removes a server that no backup uses.
#[tauri::command]
pub fn remove_server(backend: State<'_, Backend>, id: Id) -> Answer<()> {
    backend
        .edit(|config| {
            // Saving fails if a backup still refers to it.
            config.servers.retain(|server| server.id != id);
            Ok(())
        })
        .map_err(|e| explain(&e))
}

/// How a first attempt to connect ended, apart from ordinary errors.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Connection {
    /// Backups will work.
    Ready,
    /// The user has to confirm that this is the right server.
    Stranger {
        /// Kind of key, such as `ssh-ed25519`.
        key: String,
        fingerprint: String,
    },
    /// The server does not accept the SSH key.
    Refused,
}

#[tauri::command]
pub async fn connect(backend: State<'_, Backend>, server: Server) -> Answer<Connection> {
    backend.check_lock()?;
    let stranger = Arc::clone(&backend.stranger);
    slowly(move || {
        let (ssh, cancel) = (default_ssh(), CancelToken::new());
        // The settings check this too, but `ssh` must not even start otherwise.
        server.validate()?;
        match source::check(&server, &ssh, &cancel) {
            Ok(()) => Ok(Connection::Ready),
            Err(Error::SignIn { .. }) => Ok(Connection::Refused),
            Err(Error::HostKey { changed: false, .. }) => {
                let key = source::host_key(&server, &ssh, &cancel)?;
                let answer = Connection::Stranger {
                    key: key.kind.clone(),
                    fingerprint: key.fingerprint.clone(),
                };
                *stranger.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
                Ok(answer)
            }
            Err(error) => Err(error),
        }
    })
    .await
}

/// Remembers the server whose fingerprint the user has just confirmed.
#[tauri::command]
pub fn trust(backend: State<'_, Backend>, fingerprint: String) -> Answer<()> {
    backend.check_lock()?;
    let key = backend
        .stranger
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    // Exactly what was on the screen, and nothing that arrived since.
    let key = key
        .filter(|key| key.fingerprint == fingerprint)
        .ok_or("The fingerprint has changed. Please connect again.")?;
    source::known_hosts()
        .and_then(|file| key.trust(&file))
        .map_err(|e| explain(&e))
}

/// An SSH key that belongs to Sysel alone.
#[derive(Serialize)]
pub struct SshKey {
    file: PathBuf,
    /// The line for `authorized_keys` on the server.
    line: String,
}

/// Creates the SSH key, or returns the one from before.
#[tauri::command]
pub async fn ssh_key(backend: State<'_, Backend>) -> Answer<SshKey> {
    backend.check_lock()?;
    let file = backend.files.ssh_key();
    slowly(move || {
        let public = source::create_key(&file, &default_ssh())?;
        // Sysel needs no terminal and no forwarding, so nobody else gets them.
        let line = format!("restrict {public}");
        Ok(SshKey { file, line })
    })
    .await
}

/// Creates the recovery key and locks it with the user's first password.
#[tauri::command]
pub async fn create_password(backend: State<'_, Backend>, password: String) -> Answer<()> {
    let (backend, password) = (backend.inner().clone(), SecretString::from(password));
    slowly(move || {
        let key = RecoveryKey::generate();
        let locked = key.lock(&password)?;
        backend.edit(|config| {
            // Replacing the key would shut the user out of all older backups.
            if config.public_key.is_some() {
                return Err(Error::Key("there is one already".into()));
            }
            config.public_key = Some(key.public_key());
            config.locked_key = Some(locked);
            Ok(())
        })
    })
    .await
}

/// Opens the recovery key from the settings.
fn unlock(config: &Config, password: &SecretString) -> Result<RecoveryKey> {
    let locked = config
        .locked_key
        .as_ref()
        .ok_or_else(|| Error::Key("it is not stored on this computer".into()))?;
    let key = locked.unlock(password)?;
    if config.public_key.as_ref() != Some(&key.public_key()) {
        return Err(Error::Key(
            "the password is right, but new backups use another key. Check public_key in the \
             settings file"
                .into(),
        ));
    }
    Ok(key)
}

#[tauri::command]
pub async fn check_password(backend: State<'_, Backend>, password: String) -> Answer<()> {
    let (files, password) = (backend.files.clone(), SecretString::from(password));
    slowly(move || unlock(&files.load_config()?, &password).map(drop)).await
}

/// Locks the same key with another password.
#[tauri::command]
pub async fn change_password(backend: State<'_, Backend>, old: String, new: String) -> Answer<()> {
    let backend = backend.inner().clone();
    let (old, new) = (SecretString::from(old), SecretString::from(new));
    slowly(move || {
        backend.edit(|config| {
            config.locked_key = Some(unlock(config, &old)?.lock(&new)?);
            Ok(())
        })
    })
    .await
}

/// Lets the user change things until the window is closed.
#[tauri::command]
pub async fn unlock_settings(backend: State<'_, Backend>, password: String) -> Answer<()> {
    let (lock, password) = (backend.lock.clone(), SecretString::from(password));
    slowly(move || lock.open(&password)).await
}

#[tauri::command]
pub fn lock_settings(backend: State<'_, Backend>) {
    backend.lock.close();
}

/// Sets or replaces the password that protects the settings, or removes it.
#[tauri::command]
pub async fn set_settings_password(
    backend: State<'_, Backend>,
    password: Option<String>,
) -> Answer<()> {
    let (backend, password) = (backend.inner().clone(), password.map(SecretString::from));
    slowly(move || {
        let new = password.as_ref().map(SettingsLock::new).transpose()?;
        backend.edit(|config| backend.lock.replace(config, new))
    })
    .await
}

/// Starts with a settings file from another computer. Returns whether the user
/// chose one.
#[tauri::command]
pub async fn import_settings(app: AppHandle, backend: State<'_, Backend>) -> Answer<bool> {
    let backend = backend.inner().clone();
    slowly(move || {
        let chosen = app
            .dialog()
            .file()
            .set_title("Choose a saved settings file")
            .add_filter("Sysel settings", &["toml"])
            .blocking_pick_file()
            .and_then(|file| file.into_path().ok());
        let Some(file) = chosen else {
            return Ok(false);
        };
        let new = Config::load(&file)?;
        backend.edit(|config| replace_settings(config, new))?;
        Ok(true)
    })
    .await
}

fn replace_settings(config: &mut Config, new: Config) -> Result<()> {
    if !config.jobs.is_empty() {
        return Err(Error::Config("there are backups set up already".into()));
    }
    // Backups may exist that only the present key opens.
    if config.public_key.is_some() && config.public_key != new.public_key {
        return Err(Error::Config(
            "this PC has its own password already, and the file belongs to another one".into(),
        ));
    }
    *config = new;
    Ok(())
}

/// Adds a backup, or changes the one with the same id.
#[tauri::command]
pub fn save_job(backend: State<'_, Backend>, job: Job, is_new: bool) -> Answer<()> {
    backend
        .edit(|config| put_job(config, job, is_new))
        .map_err(|e| explain(&e))
}

fn put_job(config: &mut Config, job: Job, is_new: bool) -> Result<()> {
    match config.jobs.iter_mut().find(|other| other.id == job.id) {
        Some(_) if is_new => Err(Error::Config(format!(
            "there is already a backup called \"{}\"",
            job.id
        ))),
        Some(other) => {
            *other = job;
            Ok(())
        }
        None => {
            config.jobs.push(job);
            Ok(())
        }
    }
}

/// Removes a backup from the settings. The archives stay where they are.
#[tauri::command]
pub fn remove_job(backend: State<'_, Backend>, id: Id) -> Answer<()> {
    backend
        .edit(|config| {
            config.jobs.retain(|job| job.id != id);
            Ok(())
        })
        .map_err(|e| explain(&e))
}

#[tauri::command]
pub async fn measure(backend: State<'_, Backend>, source: Source) -> Answer<Sizes> {
    backend.check_lock()?;
    let files = backend.files.clone();
    slowly(move || {
        let config = files.load_config()?;
        source::measure(&config, &source, &default_ssh(), &CancelToken::new())
    })
    .await
}

/// Reads everything that `job` would save, without saving it.
#[tauri::command]
pub async fn rehearse(
    backend: State<'_, Backend>,
    job: Job,
    on_step: Channel<Step>,
) -> Answer<Report> {
    backend.check_lock()?;
    let (files, cancel) = (backend.files.clone(), backend.begin_task());
    let task = backend.worker.begin_task();
    slowly(move || {
        let _task = task;
        let config = files.load_config()?;
        let run = Run {
            config: &config,
            job: &job,
            ssh: &default_ssh(),
            cancel: &cancel,
        };
        run.rehearse(&mut Step::sender(move |step| {
            // It fails only if the window has been closed.
            let _ = on_step.send(step);
        }))
    })
    .await
}

/// Stops [`rehearse`], [`verify`] or [`restore`].
#[tauri::command]
pub fn stop_task(backend: State<'_, Backend>) {
    backend.begin_task();
}

/// Past runs, newest first.
#[tauri::command]
pub async fn history(backend: State<'_, Backend>) -> Answer<Vec<Record>> {
    const MOST: usize = 500;
    let path = backend.files.history();
    slowly(move || {
        let mut records = History::at(&path).read()?;
        records.reverse();
        records.truncate(MOST);
        Ok(records)
    })
    .await
}

/// The archives of one backup and the disk that they are on.
#[derive(Serialize)]
pub struct Usage {
    job: Id,
    /// Newest first.
    copies: Vec<Kept>,
    /// Missing if the disk is.
    disk: Option<Disk>,
}

/// An archive that is still there.
#[derive(Serialize)]
pub struct Kept {
    path: PathBuf,
    created: Timestamp,
    size: u64,
    pinned: bool,
    encrypted: bool,
}

#[derive(Serialize)]
pub struct Disk {
    free: u64,
    total: u64,
}

#[tauri::command]
pub async fn usage(backend: State<'_, Backend>) -> Answer<Vec<Usage>> {
    let files = backend.files.clone();
    slowly(move || {
        let config = files.load_config()?;
        let usage = config.jobs.into_iter().map(|job| {
            let found = archive::list(&job.destination, &job.id).map(|found| found.backups);
            let copies = found.unwrap_or_default().into_iter().map(|backup| Kept {
                path: backup.path,
                created: backup.created,
                size: backup.manifest.size,
                pinned: backup.manifest.pinned,
                encrypted: backup.encrypted,
            });
            Usage {
                job: job.id,
                copies: copies.collect(),
                disk: disk::space(&job.destination).ok().map(|space| Disk {
                    free: space.free,
                    total: space.total,
                }),
            }
        });
        Ok(usage.collect())
    })
    .await
}

/// What can be done with an archive.
#[derive(Serialize)]
pub struct ArchiveState {
    /// It may have been deleted since, or its disk is not connected.
    exists: bool,
    pinned: bool,
    encrypted: bool,
}

#[tauri::command]
pub async fn archive_state(archive: PathBuf) -> Answer<ArchiveState> {
    slowly(move || {
        let manifest = archive::read_manifest(&archive);
        Ok(match archive::is_encrypted(&archive) {
            Ok(encrypted) => ArchiveState {
                exists: true,
                pinned: manifest.is_some_and(|manifest| manifest.pinned),
                encrypted,
            },
            Err(_) => ArchiveState {
                exists: false,
                pinned: false,
                encrypted: false,
            },
        })
    })
    .await
}

#[tauri::command]
pub async fn set_pinned(backend: State<'_, Backend>, archive: PathBuf, pinned: bool) -> Answer<()> {
    backend.check_lock()?;
    slowly(move || archive::set_pinned(&archive, pinned)).await
}

/// Lets the user choose an archive, for example one from another computer.
#[tauri::command]
pub async fn pick_archive(app: AppHandle) -> Answer<Option<PathBuf>> {
    slowly(move || {
        let chosen = app
            .dialog()
            .file()
            .set_title("Choose a backup file")
            .add_filter("Sysel backups", &["age", "zst"])
            .blocking_pick_file();
        Ok(chosen.and_then(|file| file.into_path().ok()))
    })
    .await
}

/// The key for `archive`, if it needs one.
fn key_for(files: &Files, archive: &Path, password: &SecretString) -> Result<Option<RecoveryKey>> {
    if !archive::is_encrypted(archive)? {
        return Ok(None);
    }
    // Without readable settings, the key next to the archive still works.
    let locked = files
        .load_config()
        .ok()
        .and_then(|config| config.locked_key);
    archive::unlock(archive, password, locked.as_ref()).map(Some)
}

/// Checks that an archive is undamaged. Returns the number of files in it, or
/// `None` if there was no password and so only the checksum could be compared.
#[tauri::command]
pub async fn verify(
    backend: State<'_, Backend>,
    archive: PathBuf,
    password: String,
    on_step: Channel<Step>,
) -> Answer<Option<u64>> {
    let (files, cancel) = (backend.files.clone(), backend.begin_task());
    let password = SecretString::from(password);
    let task = backend.worker.begin_task();
    slowly(move || {
        let _task = task;
        let key = if password.expose_secret().is_empty() {
            None
        } else {
            key_for(&files, &archive, &password)?
        };
        let report = archive::verify(
            &archive,
            key.as_ref(),
            &cancel,
            &mut Step::sender(move |step| {
                let _ = on_step.send(step);
            }),
        )?;
        Ok(report.map(|report| report.files))
    })
    .await
}

/// Where the files went, and what is missing.
#[derive(Serialize)]
pub struct RestoredTo {
    folder: PathBuf,
    files: u64,
    skipped: Vec<Note>,
    missing: Vec<Note>,
    missing_total: u64,
}

impl RestoredTo {
    fn new(folder: PathBuf, restored: Restored) -> Self {
        let Restored {
            files,
            skipped,
            report,
        } = restored;
        Self {
            folder,
            files,
            skipped,
            missing: report.skipped,
            missing_total: report.skipped_total,
        }
    }
}

/// Unpacks an archive into a new folder inside `folder`.
#[tauri::command]
pub async fn restore(
    backend: State<'_, Backend>,
    archive: PathBuf,
    password: String,
    folder: PathBuf,
    on_step: Channel<Step>,
) -> Answer<RestoredTo> {
    let (files, cancel) = (backend.files.clone(), backend.begin_task());
    let password = SecretString::from(password);
    let task = backend.worker.begin_task();
    slowly(move || {
        let _task = task;
        let key = key_for(&files, &archive, &password)?;
        let name = archive.file_name().unwrap_or_default().to_string_lossy();
        let folder = folder.join(archive_folder(&name));
        let restored = archive::restore(
            &archive,
            key.as_ref(),
            &folder,
            &cancel,
            &mut Step::sender(move |step| {
                let _ = on_step.send(step);
            }),
        )?;
        Ok(RestoredTo::new(folder, restored))
    })
    .await
}

/// Lets the user sign in to Google in their browser. `on_address` gets the address,
/// in case that does not open.
#[tauri::command]
pub async fn google_sign_in(
    backend: State<'_, Backend>,
    google: State<'_, Google>,
    on_address: Channel<String>,
) -> Answer<()> {
    backend.check_lock()?;
    let (google, cancel) = (google.inner().clone(), backend.begin_task());
    let worker = backend.worker.clone();
    at_google(move || {
        let open = |address: &str| {
            let _ = on_address.send(address.to_owned());
            // The user can still open the address by hand.
            if !google.is_made_up()
                && let Err(error) = system::open_page(address)
            {
                eprintln!("Warning: {error}");
            }
        };
        google.sign_in(open, &cancel)?;
        worker.signed_in();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn google_sign_out(backend: State<'_, Backend>, google: State<'_, Google>) -> Answer<()> {
    backend.check_lock()?;
    let google = google.inner().clone();
    at_google(move || google.sign_out()).await
}

/// What is on the user's Google Drive.
#[derive(Serialize)]
pub struct DriveState {
    used: u64,
    /// Missing if there is no limit.
    total: Option<u64>,
    /// Newest first, also those of other computers.
    copies: Vec<google::OnDrive>,
}

#[tauri::command]
pub async fn google_drive(
    backend: State<'_, Backend>,
    google: State<'_, Google>,
) -> Answer<DriveState> {
    let (files, google) = (backend.files.clone(), google.inner().clone());
    at_google(move || {
        let config = files.load_config()?;
        let space = google.space()?;
        Ok(DriveState {
            used: space.used,
            total: space.total,
            copies: google.copies(&config)?,
        })
    })
    .await
}

/// Uploads the newest backup again after a failure or a stop.
#[tauri::command]
pub fn send_now(backend: State<'_, Backend>, job: Id) {
    backend.worker.send_now(job);
}

#[tauri::command]
pub async fn pin_on_drive(
    backend: State<'_, Backend>,
    google: State<'_, Google>,
    id: String,
    pinned: bool,
) -> Answer<()> {
    backend.check_lock()?;
    let google = google.inner().clone();
    at_google(move || google.set_pinned(&id, pinned)).await
}

/// Downloads a backup from Google Drive and unpacks it into a new folder inside
/// `folder`.
#[tauri::command]
pub async fn restore_from_drive(
    backend: State<'_, Backend>,
    google: State<'_, Google>,
    id: String,
    password: String,
    folder: PathBuf,
    on_step: Channel<Step>,
) -> Answer<RestoredTo> {
    let (files, cancel) = (backend.files.clone(), backend.begin_task());
    let (google, password) = (google.inner().clone(), SecretString::from(password));
    let task = backend.worker.begin_task();
    at_google(move || {
        let _task = task;
        // The key on the Drive is enough, so the settings need not be readable.
        let locked = files
            .load_config()
            .ok()
            .and_then(|config| config.locked_key);
        let what = Restoring {
            id: &id,
            password: &password,
            locked: locked.as_ref(),
            folder: &folder,
        };
        let mut report = Step::sometimes(move |step| {
            let _ = on_step.send(step);
        });
        let (folder, restored) = google.restore(&what, &cancel, &mut report)?;
        Ok(RestoredTo::new(folder, restored))
    })
    .await
}

/// Lets the user choose a folder. `None` if they changed their mind.
#[tauri::command]
pub async fn pick_folder(app: AppHandle, title: String) -> Answer<Option<PathBuf>> {
    slowly(move || {
        let chosen = app.dialog().file().set_title(title).blocking_pick_folder();
        Ok(chosen.and_then(|folder| folder.into_path().ok()))
    })
    .await
}

/// Shows a file or folder in Explorer.
#[tauri::command]
pub fn show_in_explorer(path: PathBuf) -> Answer<()> {
    if !path.exists() {
        return Err(format!("{} is not there.", path.display()));
    }
    Command::new("explorer.exe")
        // Explorer has its own rules for quotes, and a path cannot contain any.
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(drop)
        .map_err(|e| sentence(&e.to_string()))
}

/// Shows the settings file, for repairing it by hand.
#[tauri::command]
pub fn show_settings_file(backend: State<'_, Backend>) -> Answer<()> {
    show_in_explorer(backend.files.config())
}

#[tauri::command]
pub fn updates(updates: State<'_, Updates>) -> updates::State {
    updates.state()
}

#[tauri::command]
pub async fn look_for_update(updates: State<'_, Updates>) -> Answer<updates::State> {
    updates.look().await?;
    Ok(updates.state())
}

/// Installs the update. It answers only if that fails.
#[tauri::command]
pub async fn install_update(updates: State<'_, Updates>) -> Answer<()> {
    updates.install().await
}

#[tauri::command]
pub fn show_changes(updates: State<'_, Updates>) -> Answer<()> {
    updates.show_changes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, name: &str) -> Job {
        Job {
            id: id.parse().unwrap(),
            name: name.into(),
            destination: "C:/Backups".into(),
            google_drive: None,
            encrypt: false,
            schedule: None,
            retention: None,
            source: Source::Local {
                folder: "C:/Files".into(),
                exclude: Vec::new(),
            },
        }
    }

    #[test]
    fn a_new_backup_never_replaces_another_one() {
        let mut config = Config::default();
        put_job(&mut config, job("docs", "Documents"), true).unwrap();
        assert!(put_job(&mut config, job("docs", "Other"), true).is_err());
        put_job(&mut config, job("docs", "Renamed"), false).unwrap();
        assert_eq!(config.jobs, [job("docs", "Renamed")]);
    }

    #[test]
    fn imported_settings_never_replace_a_key_or_backups() {
        let with_key = |key: &RecoveryKey| Config {
            public_key: Some(key.public_key()),
            ..Config::default()
        };
        let (mine, other) = (RecoveryKey::generate(), RecoveryKey::generate());

        let mut config = Config::default();
        replace_settings(&mut config, with_key(&mine)).unwrap();
        assert_eq!(config, with_key(&mine));
        replace_settings(&mut config, with_key(&mine)).unwrap();
        assert!(replace_settings(&mut config, with_key(&other)).is_err());
        assert!(replace_settings(&mut config, Config::default()).is_err());
        assert_eq!(config, with_key(&mine));

        config.jobs.push(job("docs", "Documents"));
        assert!(replace_settings(&mut config, with_key(&mine)).is_err());
    }

    #[test]
    fn only_the_right_password_for_the_present_key_is_accepted() {
        let password = |text: &str| SecretString::from(text.to_owned());
        let (key, other) = (RecoveryKey::generate(), RecoveryKey::generate());
        let mut config = Config {
            public_key: Some(key.public_key()),
            ..Config::default()
        };
        assert!(unlock(&config, &password("four random words here")).is_err());
        config.locked_key = Some(key.lock(&password("four random words here")).unwrap());
        assert!(unlock(&config, &password("four random words here")).is_ok());
        assert!(unlock(&config, &password("four other words here")).is_err());
        config.public_key = Some(other.public_key());
        assert!(unlock(&config, &password("four random words here")).is_err());
    }

    #[test]
    fn files_are_restored_into_a_folder_named_after_the_archive() {
        let name = archive_folder("apps_20261231T190000Z.tar.zst.age");
        assert_eq!(name, "apps_20261231T190000Z");
    }
}
