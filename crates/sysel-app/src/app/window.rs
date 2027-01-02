//! The window. It exists only while it is open, so that a sleeping app needs
//! little memory.

use std::path::PathBuf;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "main";

/// Folder for the browser's data, if it should not be the usual one.
pub struct WebviewFolder(pub Option<PathBuf>);

/// Opens the window, or brings it to the front, and shows `page`.
///
/// Must not be called on the main thread while that thread handles something for
/// another window. The callers are the tray, a notification and a second start.
pub fn open(app: &AppHandle, page: &str) {
    if let Err(error) = try_open(app, page) {
        eprintln!("Warning: the window cannot be opened: {error}");
    }
}

/// Whether the window is open.
pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL).is_some()
}

fn try_open(app: &AppHandle, page: &str) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(LABEL) {
        window.unminimize()?;
        window.show()?;
        window.set_focus()?;
        return window.emit("go", page);
    }
    let url = WebviewUrl::App(format!("index.html#{page}").into());
    let mut window = WebviewWindowBuilder::new(app, LABEL, url)
        .title("Sysel")
        .inner_size(1060.0, 800.0)
        .min_inner_size(420.0, 420.0);
    if let Some(folder) = &app.state::<WebviewFolder>().0 {
        window = window.data_directory(folder.clone());
    }
    window.build().map(drop)
}
