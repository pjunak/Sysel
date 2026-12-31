//! What the command line shows.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use sysel_core::{Note, Progress};

/// A status line that is updated in place. Silent if the output is not a terminal.
pub struct ProgressLine {
    enabled: bool,
    last: Option<Instant>,
}

impl ProgressLine {
    pub fn new() -> Self {
        Self {
            enabled: io::stderr().is_terminal(),
            last: None,
        }
    }

    pub fn show(&mut self, progress: Progress<'_>) {
        const INTERVAL: Duration = Duration::from_millis(200);
        if !self.enabled || self.last.is_some_and(|last| last.elapsed() < INTERVAL) {
            return;
        }
        self.last = Some(Instant::now());
        let text = match progress {
            Progress::Copying { bytes, folder } => {
                format!("Reading files: {} {}", size(bytes), folder.escape_debug())
            }
            Progress::Checking { bytes, total } => {
                format!("Checking: {} of {}", size(bytes), size(total))
            }
            _ => "Starting".to_owned(),
        };
        // Cut, as a line that wraps could not be overwritten.
        eprint!("\r{text:<60.60}");
        let _ = io::stderr().flush();
    }

    pub fn clear(&self) {
        if self.enabled {
            eprint!("\r{:<60}\r", "");
        }
    }
}

/// Prints a list of remarks, unless it is empty. `total` may exceed the list.
pub fn notes(title: &str, total: u64, notes: &[Note]) {
    if total == 0 {
        return;
    }
    println!("{title} ({total}):");
    for note in notes {
        // File names come from elsewhere and may contain control characters.
        println!(
            "  {}: {}",
            note.path.escape_debug(),
            note.reason.escape_debug()
        );
    }
    let hidden = total.saturating_sub(notes.len() as u64);
    if hidden > 0 {
        println!("  and {hidden} more");
    }
}

/// A size for people, such as `1.4 GB`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    // Rounding is fine here: the result has one decimal place.
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.95 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1_000), "1.0 kB");
        assert_eq!(size(999_999), "1.0 MB");
        assert_eq!(size(3_141_592_653), "3.1 GB");
    }
}
