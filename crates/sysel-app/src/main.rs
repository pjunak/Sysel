//! The tray app of Sysel for Windows.
//!
//! It sleeps in the tray, starts the backups when they are due and says so when
//! one fails. All the actual work is done by `sysel-core`.

// Without this, Windows would open a console next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(windows)]
    let result = app::start();
    #[cfg(not(windows))]
    let result: Result<(), &str> = Err("the tray app runs on Windows only, use `sysel` instead");

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            ExitCode::FAILURE
        }
    }
}
