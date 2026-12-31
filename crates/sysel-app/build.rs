//! Adds the icon and the version to the program and checks Tauri's settings.

fn main() {
    #[cfg(windows)]
    tauri_build::build();
}
