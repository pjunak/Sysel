//! What only Windows can answer or do.

use std::io;
use std::path::Path;
use std::process::Command;

use tauri_winrt_notification::Toast;
use windows_registry::CURRENT_USER;

use super::worker::Notice;

/// Name under which Windows knows the app. The same as in `tauri.conf.json`.
const APP_ID: &str = "io.github.pjunak.sysel";

/// Name of the entry that starts the app with Windows.
const START_ENTRY: &str = "Sysel";
const START_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Starts the app without its window.
pub const IN_TRAY: &str = "--tray";

/// Starts the app with its window, also after [`IN_TRAY`].
pub const IN_WINDOW: &str = "--window";

type Result<T> = windows_registry::Result<T>;

/// Whether a game, a film or a presentation fills the screen.
#[allow(unsafe_code)]
pub fn is_full_screen() -> bool {
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    let mut state = 0;
    // SAFETY: The function only writes the state to the address that it is given,
    // which is a local variable of the right type.
    let result = unsafe { SHQueryUserNotificationState(&raw mut state) };
    result == 0
        && matches!(
            state,
            QUNS_BUSY | QUNS_PRESENTATION_MODE | QUNS_RUNNING_D3D_FULL_SCREEN
        )
}

/// Whether the taskbar is light, so that the icon has to be dark.
pub fn has_light_taskbar() -> bool {
    CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_u32("SystemUsesLightTheme"))
        .is_ok_and(|light| light == 1)
}

/// Whether the app starts with Windows.
pub fn starts_with_windows() -> bool {
    CURRENT_USER
        .open(START_KEY)
        .and_then(|key| key.get_string(START_ENTRY))
        .is_ok()
}

/// Makes the app start with Windows, or not.
pub fn start_with_windows(start: bool, program: &Path) -> Result<()> {
    let key = CURRENT_USER.create(START_KEY)?;
    if start {
        key.set_string(START_ENTRY, format!("\"{}\" {IN_TRAY}", program.display()))
    } else if starts_with_windows() {
        key.remove_value(START_ENTRY)
    } else {
        Ok(())
    }
}

/// Tells Windows the name to show above notifications.
pub fn register_name() -> Result<()> {
    CURRENT_USER
        .create(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))?
        .set_string("DisplayName", "Sysel")
}

/// Opens a page in the user's own browser.
pub fn open_page(address: &str) -> io::Result<()> {
    // Explorer and the command line both have their own ideas about `&` and `,`.
    Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", address])
        .spawn()
        .map(drop)
}

/// Shows a message that is not about a backup.
pub fn tell(
    title: &str,
    text: &str,
    clicked: impl Fn() + Send + 'static,
) -> tauri_winrt_notification::Result<()> {
    Toast::new(APP_ID)
        .title(title)
        .text1(text)
        .on_activated(move |_| {
            clicked();
            Ok(())
        })
        .show()
}

/// What the user clicked on a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    TryAgain,
    Open,
}

/// Shows a notification.
pub fn notify(
    notice: &Notice,
    clicked: impl Fn(Click) + Send + 'static,
) -> tauri_winrt_notification::Result<()> {
    const TRY_AGAIN: &str = "again";
    let mut toast = Toast::new(APP_ID).title(&notice.title).text1(&notice.text);
    if notice.failed {
        toast = toast
            .add_button("Try again", TRY_AGAIN)
            .add_button("Details", "open");
    }
    toast
        .on_activated(move |action| {
            clicked(if action.as_deref() == Some(TRY_AGAIN) {
                Click::TryAgain
            } else {
                Click::Open
            });
            Ok(())
        })
        .show()
}
