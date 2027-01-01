//! The icon in the tray and its menu.

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry, include_image};

use super::lock::Lock;
use super::status::{Mood, Status};
use super::worker::Worker;
use super::{system, window};

/// The icon and those parts of its menu that change.
pub struct Tray {
    icon: TrayIcon,
    title: MenuItem<Wry>,
    detail: MenuItem<Wry>,
    run: MenuItem<Wry>,
    skip: MenuItem<Wry>,
    pause: MenuItem<Wry>,
}

impl Tray {
    /// Puts the icon into the tray.
    pub fn new(app: &AppHandle, worker: Worker) -> tauri::Result<Self> {
        let item = |id, text, enabled| MenuItem::with_id(app, id, text, enabled, None::<&str>);
        let title = item("title", "Sysel", false)?;
        let detail = item("detail", "", false)?;
        let run = item("run", "", false)?;
        let skip = item("skip", "", false)?;
        let pause = item("pause", "", false)?;
        let open = item("open", "Open Sysel", true)?;
        let quit = item("quit", "Quit", true)?;
        let line = PredefinedMenuItem::separator(app)?;
        let menu = Menu::with_items(
            app,
            &[&title, &detail, &line, &run, &skip, &pause, &open, &quit],
        )?;
        let icon = TrayIconBuilder::with_id("sysel")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_tray_icon_event(|icon, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    window::open(icon.app_handle(), "overview");
                }
            })
            .on_menu_event(move |app, event| {
                let status = worker.status();
                // The window asks for the password.
                let locked = || app.state::<Lock>().check().is_err();
                let result = match event.id().as_ref() {
                    "run" if status.working.is_some() => {
                        worker.stop();
                        Ok(())
                    }
                    "run" => worker.run_all(),
                    "skip" if locked() => {
                        window::open(app, "overview");
                        Ok(())
                    }
                    "pause" if locked() => {
                        window::open(app, "settings");
                        Ok(())
                    }
                    "skip" => worker.skip_today(!status.skipping),
                    "pause" => {
                        worker.pause(!status.paused);
                        Ok(())
                    }
                    "open" => {
                        window::open(app, "overview");
                        Ok(())
                    }
                    "quit" => {
                        app.exit(0);
                        Ok(())
                    }
                    _ => Ok(()),
                };
                // Unreadable settings are the only cause, and shown already.
                if let Err(error) = result {
                    eprintln!("Warning: {error}");
                }
            })
            .build(app)?;
        let tray = Self {
            icon,
            title,
            detail,
            run,
            skip,
            pause,
        };
        tray.show(&Status::default())?;
        Ok(tray)
    }

    /// Shows a new state.
    pub fn show(&self, status: &Status) -> tauri::Result<()> {
        let working = status.working.is_some();
        self.icon.set_icon(Some(picture(status.mood)))?;
        self.icon
            .set_tooltip(Some(shorten(&format!("Sysel: {}", status.title), 120)))?;
        self.title.set_text(menu_text(&status.title))?;
        self.detail
            .set_text(menu_text(&shorten(&status.detail, 80)))?;
        self.run
            .set_text(if working { "Stop" } else { "Back up now" })?;
        self.run.set_enabled(status.ready)?;
        self.skip.set_text(if status.skipping {
            "Do not skip today"
        } else {
            "Skip today"
        })?;
        self.skip.set_enabled(status.skipping || status.can_skip)?;
        self.pause
            .set_text(if status.paused { "Continue" } else { "Pause" })?;
        self.pause.set_enabled(status.ready)
    }
}

/// The icon for `mood`, in a colour that is visible on the taskbar.
fn picture(mood: Mood) -> Image<'static> {
    let light = system::has_light_taskbar();
    let (image, [r, g, b]) = match (mood, light) {
        (Mood::Asleep, false) => (include_image!("icons/tray-asleep.png"), [244, 246, 247]),
        (Mood::Asleep, true) => (include_image!("icons/tray-asleep.png"), [27, 42, 51]),
        (Mood::Working, false) => (include_image!("icons/tray-working.png"), [143, 203, 238]),
        (Mood::Working, true) => (include_image!("icons/tray-working.png"), [28, 86, 125]),
        (Mood::Paused, false) => (include_image!("icons/tray-paused.png"), [180, 194, 202]),
        (Mood::Paused, true) => (include_image!("icons/tray-paused.png"), [75, 93, 103]),
        (Mood::Problem, false) => (include_image!("icons/tray-problem.png"), [255, 181, 158]),
        (Mood::Problem, true) => (include_image!("icons/tray-problem.png"), [155, 44, 31]),
    };
    let mut pixels = image.rgba().to_vec();
    for [red, green, blue, _] in pixels.as_chunks_mut::<4>().0 {
        [*red, *green, *blue] = [r, g, b];
    }
    Image::new_owned(pixels, image.width(), image.height())
}

/// Windows underlines the letter after a single `&`.
fn menu_text(text: &str) -> String {
    text.replace('&', "&&")
}

fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(limit - 1).collect();
    short.push('…');
    short
}
