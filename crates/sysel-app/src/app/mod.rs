//! Puts the parts together: the worker, the tray and the messages.

mod commands;
mod google;
mod lock;
mod plan;
mod status;
mod system;
mod tray;
mod updates;
mod window;
mod worker;

use std::error::Error;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use sysel_core::config::{Job, default_folder};
use sysel_core::{CancelToken, Config};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};

use commands::Backend;
use google::{Google, Sent};
use lock::Lock;
use status::{Status, Step};
use system::Click;
use tray::Tray;
use updates::Updates;
use window::WebviewFolder;
use worker::{Desktop, Files, Notice, Worker};

/// Runs the app until the user quits it.
pub fn start() -> Result<(), Box<dyn Error>> {
    let options = Options::from_args(std::env::args().skip(1))?;
    let webview = options.folder.as_ref().map(|folder| folder.join("webview"));
    let is_usual_folder = options.folder.is_none();
    let folder = options.folder.or_else(default_folder);
    let mut files = Files::in_folder(folder.ok_or("there is no folder for the settings")?);
    let app = tauri::Builder::default()
        // The first plugin, so that a second start ends before it does anything.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::open(app, "overview");
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::archive_state,
            commands::change_password,
            commands::check_password,
            commands::connect,
            commands::create_password,
            commands::history,
            commands::google_drive,
            commands::google_sign_in,
            commands::google_sign_out,
            commands::import_settings,
            commands::install_update,
            commands::lock_settings,
            commands::look_for_update,
            commands::measure,
            commands::pause,
            commands::pick_archive,
            commands::pick_folder,
            commands::pin_on_drive,
            commands::rehearse,
            commands::remove_job,
            commands::remove_server,
            commands::restore,
            commands::restore_from_drive,
            commands::run_now,
            commands::save_general,
            commands::save_job,
            commands::save_server,
            commands::send_now,
            commands::set_pinned,
            commands::set_settings_password,
            commands::settings,
            commands::show_changes,
            commands::show_in_explorer,
            commands::show_settings_file,
            commands::skip_today,
            commands::ssh_key,
            commands::start_with_windows,
            commands::status,
            commands::stop,
            commands::stop_task,
            commands::trust,
            commands::unlock_settings,
            commands::updates,
            commands::usage,
            commands::verify,
        ])
        .on_window_event(|window, event| {
            // Whoever opens the window next has to enter the password again.
            if matches!(event, WindowEvent::Destroyed) {
                window.state::<Lock>().close();
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            // Without a name, notifications still work, if less nicely.
            if let Err(error) = system::register_name() {
                eprintln!("Warning: {error}");
            }
            if is_usual_folder {
                // The usual folder may be copied between computers. This is too large.
                files.waiting = app.path().app_local_data_dir()?.join("waiting");
            }
            let name = format!("{}/google", app.config().identifier);
            let google = Google::new(&name, files.upload())?;
            app.manage(google.clone());
            let desktop = Windows(handle.clone(), google);
            let worker = Worker::new(files.clone(), desktop);
            app.manage(worker.clone());
            let updates = Updates::new(handle.clone(), files.clone(), worker.clone());
            updates.start()?;
            app.manage(updates);
            let lock = Lock::new(files.clone());
            app.manage(lock.clone());
            app.manage(Backend::new(files, worker.clone(), lock));
            app.manage(WebviewFolder(webview));
            app.manage(TraySlot(Mutex::new(None)));
            show_tray(&handle);
            app.manage(Thread(Mutex::new(Some(worker.start()?))));
            if !options.in_tray {
                window::open(&handle, "overview");
            }
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(|app, event| match event {
        // The app stays in the tray when its window is closed.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => finish(app),
        _ => {}
    });
    Ok(())
}

/// The tray, once it is there.
struct TraySlot(Mutex<Option<Tray>>);

impl TraySlot {
    fn lock(&self) -> MutexGuard<'_, Option<Tray>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Puts the icon into the tray. Needs the main thread.
///
/// Right after signing in, the taskbar may not be there yet. Backups must run
/// anyway, so this tries again later.
fn show_tray(app: &AppHandle) {
    const TRY_AGAIN: Duration = Duration::from_secs(10);

    let worker = app.state::<Worker>();
    let tray = Tray::new(app, worker.inner().clone())
        .and_then(|tray| tray.show(&worker.status()).map(|()| tray));
    match tray {
        Ok(tray) => *app.state::<TraySlot>().lock() = Some(tray),
        Err(error) => {
            eprintln!("Warning: there is no tray icon: {error}");
            let app = app.clone();
            thread::spawn(move || {
                thread::sleep(TRY_AGAIN);
                let handle = app.clone();
                // It fails only while the app is closing.
                let _ = app.run_on_main_thread(move || show_tray(&handle));
            });
        }
    }
}

/// Stops a running backup and waits until it has cleaned up.
fn finish(app: &AppHandle) {
    app.state::<Worker>().quit();
    let thread = app.state::<Thread>();
    let thread = thread
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(thread) = thread {
        let _ = thread.join();
    }
}

/// The worker's thread, to wait for at the end.
struct Thread(Mutex<Option<thread::JoinHandle<()>>>);

/// What the app was started with.
struct Options {
    /// Another folder for all data than the usual one.
    folder: Option<PathBuf>,
    in_tray: bool,
}

impl Options {
    fn from_args(mut args: impl Iterator<Item = String>) -> Result<Self, Box<dyn Error>> {
        let mut options = Self {
            folder: None,
            in_tray: false,
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--folder" => options.folder = args.next().map(PathBuf::from),
                system::IN_TRAY => options.in_tray = true,
                system::IN_WINDOW => options.in_tray = false,
                other => return Err(format!("unknown option {other}").into()),
            }
        }
        Ok(options)
    }
}

/// The real desktop.
struct Windows(AppHandle, Google);

impl Desktop for Windows {
    fn is_full_screen(&self) -> bool {
        system::is_full_screen()
    }

    fn show(&self, status: &Status) {
        let (app, status) = (self.0.clone(), status.clone());
        // Not waiting for the main thread matters: at the end, that one waits for
        // the worker.
        let shown = self.0.run_on_main_thread(move || {
            // The window may be closed. It asks for the state when it opens.
            let _ = app.emit("status", &status);
            if let Some(tray) = &*app.state::<TraySlot>().lock()
                && let Err(error) = tray.show(&status)
            {
                eprintln!("Warning: {error}");
            }
        });
        if let Err(error) = shown {
            eprintln!("Warning: {error}");
        }
    }

    fn notify(&self, notice: &Notice) {
        let (app, job) = (self.0.clone(), notice.job.clone());
        let shown = system::notify(notice, move |click| match click {
            Click::TryAgain => app.state::<Worker>().try_again(job.clone()),
            Click::Open => window::open(&app, "history"),
        });
        if let Err(error) = shown {
            eprintln!("Warning: {error}");
        }
    }

    fn send(
        &self,
        config: &Config,
        job: &Job,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(Step),
    ) -> Result<Sent, google::Error> {
        self.1.send(config, job, cancel, progress)
    }
}
