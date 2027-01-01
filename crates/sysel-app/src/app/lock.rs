//! The password that protects the settings, if the user has set one.
//!
//! It keeps other people at this computer from changing something in the window
//! or the tray. It cannot stop someone who edits the settings file.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sysel_core::crypto::SettingsLock;
use sysel_core::secrecy::SecretString;
use sysel_core::{Config, Error, Result};

use super::worker::Files;

/// Knows whether the user has entered the password. Clones share the same state.
#[derive(Clone)]
pub struct Lock {
    files: Files,
    opened: Arc<AtomicBool>,
}

impl Lock {
    pub fn new(files: Files) -> Self {
        Self {
            files,
            opened: Arc::default(),
        }
    }

    /// Whether `config` must not be changed right now.
    pub fn is_closed(&self, config: &Config) -> bool {
        config.settings_lock.is_some() && !self.opened.load(Ordering::SeqCst)
    }

    /// Fails if the password is needed first.
    pub fn check(&self) -> Result<()> {
        self.check_for(&self.files.load_config()?)
    }

    /// The same for settings that have been read already.
    pub fn check_for(&self, config: &Config) -> Result<()> {
        if self.is_closed(config) {
            return Err(Error::SettingsPassword("please enter it first".into()));
        }
        Ok(())
    }

    /// Allows changes until [`close`](Self::close).
    pub fn open(&self, password: &SecretString) -> Result<()> {
        if let Some(lock) = self.files.load_config()?.settings_lock {
            lock.check(password)?;
            self.opened.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Asks for the password again from now on.
    pub fn close(&self) {
        self.opened.store(false, Ordering::SeqCst);
    }

    /// Sets, replaces or removes the password in `config`. Whoever does that
    /// does not have to enter it right away.
    pub fn replace(&self, config: &mut Config, lock: Option<SettingsLock>) -> Result<()> {
        self.check_for(config)?;
        self.opened.store(lock.is_some(), Ordering::SeqCst);
        config.settings_lock = lock;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_need_the_password_until_it_is_entered_and_after_closing() {
        let password = |text: &str| SecretString::from(text.to_owned());
        let folder = tempfile::tempdir().unwrap();
        let files = Files::in_folder(folder.path().to_owned());
        let lock = Lock::new(files.clone());
        lock.check().unwrap();

        let mut config = Config::default();
        let new = SettingsLock::new(&password("open sesame")).unwrap();
        lock.replace(&mut config, Some(new)).unwrap();
        config.save(&files.config()).unwrap();
        lock.check().unwrap();

        lock.close();
        assert!(lock.check().is_err());
        assert!(lock.replace(&mut config, None).is_err());
        assert!(config.settings_lock.is_some());
        assert!(lock.open(&password("open barley")).is_err());
        assert!(lock.check().is_err());

        lock.open(&password("open sesame")).unwrap();
        lock.replace(&mut config, None).unwrap();
        config.save(&files.config()).unwrap();
        lock.check().unwrap();
    }
}
