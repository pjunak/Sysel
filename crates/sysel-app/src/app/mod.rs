//! Puts the parts together: the worker, the tray and the messages.

mod plan;
mod status;
mod system;
mod tray;
mod worker;

use std::error::Error;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use sysel_core::config::default_folder;
use tauri::{AppHandle, Manager, RunEvent};

use status::Status;
use system::Click;
use tray::Tray;
use worker::{Desktop, Files, Notice, Worker};

/// Runs the app until the user quits it.
pub fn start() -> Result<(), Box<dyn Error>> {
    let options = Options::from_args(std::env::args().skip(1))?;
    let files = Files::in_folder(options.folder);
    let app = tauri::Builder::default()
        // The first plugin, so that a second start ends before it does anything.
        .plugin(tauri_plugin_single_instance::init(|_, _, _| {}))
        .setup(move |app| {
            let handle = app.handle().clone();
            // Without a name, notifications still work, if less nicely.
            if let Err(error) = system::register_name() {
                eprintln!("Warning: {error}");
            }
            let worker = Worker::new(files, Windows(handle.clone()));
            app.manage(worker.clone());
            app.manage(Tray::new(&handle, worker.clone())?);
            app.manage(Thread(Mutex::new(Some(worker.start()?))));
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(|app, event| match event {
        // The app lives in the tray, without any window.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => finish(app),
        _ => {}
    });
    Ok(())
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
struct Thread(Mutex<Option<std::thread::JoinHandle<()>>>);

/// What the app was started with.
struct Options {
    folder: PathBuf,
}

impl Options {
    fn from_args(mut args: impl Iterator<Item = String>) -> Result<Self, Box<dyn Error>> {
        let mut folder = default_folder();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                // Another folder for the settings and the history.
                "--folder" => folder = args.next().map(PathBuf::from),
                system::IN_TRAY => {}
                other => return Err(format!("unknown option {other}").into()),
            }
        }
        let folder = folder.ok_or("there is no folder for the settings")?;
        Ok(Self { folder })
    }
}

/// The real desktop.
struct Windows(AppHandle);

impl Desktop for Windows {
    fn is_full_screen(&self) -> bool {
        system::is_full_screen()
    }

    fn show(&self, status: &Status) {
        let (app, status) = (self.0.clone(), status.clone());
        // Not waiting for the main thread matters: at the end, that one waits for
        // the worker.
        let shown = self.0.run_on_main_thread(move || {
            if let Err(error) = app.state::<Tray>().show(&status) {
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
            Click::TryAgain => app.state::<Worker>().run_now([job.clone()]),
            Click::Open => {}
        });
        if let Err(error) = shown {
            eprintln!("Warning: {error}");
        }
    }
}
