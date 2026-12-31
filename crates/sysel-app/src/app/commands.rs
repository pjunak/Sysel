//! What the window can ask for. Each command is thin: it calls the engine or the
//! worker and turns errors into sentences.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use sysel_core::archive::{self, Restored};
use sysel_core::config::{App, Id, Job, Source};
use sysel_core::history::{History, Record};
use sysel_core::secrecy::SecretString;
use sysel_core::source::{self, Sizes, default_ssh};
use sysel_core::{
    CancelToken, Config, Error, Note, Report, Result, Retention, Run, Schedule, disk,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use super::status::{Status, Step, sentence};
use super::system;
use super::worker::{Files, Worker};

/// Everything that the commands work with. Clones share the same state.
#[derive(Clone)]
pub struct Backend {
    files: Files,
    worker: Worker,
    /// Held while the settings are changed, so that no change gets lost.
    editing: Arc<Mutex<()>>,
    /// Stops the restore or trial that the user is waiting for.
    task: Arc<Mutex<CancelToken>>,
}

type Answer<T> = std::result::Result<T, String>;

impl Backend {
    pub fn new(files: Files, worker: Worker) -> Self {
        Self {
            files,
            worker,
            editing: Arc::default(),
            task: Arc::default(),
        }
    }

    /// Changes the settings. They are checked before they are saved.
    fn edit(&self, change: impl FnOnce(&mut Config) -> Result<()>) -> Result<()> {
        let _guard = self.editing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut config = self.files.load_config()?;
        change(&mut config)?;
        config.save(&self.files.config())?;
        self.worker.refresh();
        Ok(())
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
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| "Sysel made an internal mistake.".to_owned())?
        .map_err(|error| explain(&error))
}

/// The settings, for the window.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    config: Config,
    has_password: bool,
    starts_with_windows: bool,
}

#[tauri::command]
pub fn settings(backend: State<'_, Backend>) -> Answer<Settings> {
    let mut config = backend.files.load_config().map_err(|e| explain(&e))?;
    Ok(Settings {
        // The window has no use for the key itself.
        has_password: config.locked_key.take().is_some(),
        config,
        starts_with_windows: system::starts_with_windows(),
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
pub fn pause(backend: State<'_, Backend>, paused: bool) {
    backend.worker.pause(paused);
}

#[tauri::command]
pub fn skip_today(backend: State<'_, Backend>, skip: bool) -> Answer<()> {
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
pub fn start_with_windows(start: bool) -> Answer<()> {
    let program = std::env::current_exe().map_err(|e| sentence(&e.to_string()))?;
    system::start_with_windows(start, &program).map_err(|e| sentence(&e.to_string()))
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
    let (files, cancel) = (backend.files.clone(), backend.begin_task());
    slowly(move || {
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

/// Stops [`rehearse`] or [`restore`].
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

/// Space that the archives of one backup take up.
#[derive(Serialize)]
pub struct Usage {
    job: Id,
    archives: usize,
    bytes: u64,
    /// Free space on that disk. Missing if the disk is.
    free: Option<u64>,
}

#[tauri::command]
pub async fn usage(backend: State<'_, Backend>) -> Answer<Vec<Usage>> {
    let files = backend.files.clone();
    slowly(move || {
        let config = files.load_config()?;
        let usage = config.jobs.into_iter().map(|job| {
            let found = archive::list(&job.destination, &job.id).map(|found| found.backups);
            let backups = found.unwrap_or_default();
            Usage {
                job: job.id,
                archives: backups.len(),
                bytes: backups.iter().map(|backup| backup.manifest.size).sum(),
                free: disk::space(&job.destination).ok().map(|space| space.free),
            }
        });
        Ok(usage.collect())
    })
    .await
}

/// What can be done with an archive from the history.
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
pub async fn set_pinned(archive: PathBuf, pinned: bool) -> Answer<()> {
    slowly(move || archive::set_pinned(&archive, pinned)).await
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
    slowly(move || {
        let key = if archive::is_encrypted(&archive)? {
            // Without readable settings, the key next to the archive still works.
            let locked = files
                .load_config()
                .ok()
                .and_then(|config| config.locked_key);
            Some(archive::unlock(&archive, &password, locked.as_ref())?)
        } else {
            None
        };
        let folder = folder.join(restored_name(&archive));
        let Restored {
            files,
            skipped,
            report,
        } = archive::restore(
            &archive,
            key.as_ref(),
            &folder,
            &cancel,
            &mut Step::sender(move |step| {
                let _ = on_step.send(step);
            }),
        )?;
        Ok(RestoredTo {
            folder,
            files,
            skipped,
            missing: report.skipped,
            missing_total: report.skipped_total,
        })
    })
    .await
}

/// `apps_20261231T190000Z` for `apps_20261231T190000Z.tar.zst.age`.
fn restored_name(archive: &Path) -> String {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    name.split('.').next().unwrap_or("Sysel").to_owned()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, name: &str) -> Job {
        Job {
            id: id.parse().unwrap(),
            name: name.into(),
            destination: "C:/Backups".into(),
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
    fn files_are_restored_into_a_folder_named_after_the_archive() {
        let name = restored_name(Path::new("E:/Backups/apps_20261231T190000Z.tar.zst.age"));
        assert_eq!(name, "apps_20261231T190000Z");
    }
}
