//! The settings file.
//!
//! It is TOML, so it can be read, copied to another computer and edited by hand.
//! It holds no passwords and no private keys.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::crypto::{LockedKey, PublicKey, SettingsLock};
use crate::files::{comparable, replace_file};
use crate::retention::Retention;
use crate::schedule::Schedule;
use crate::{Error, Result};

/// Version of the settings format that this program reads and writes.
const CONFIG_VERSION: u32 = 1;

/// All settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Format of the file.
    pub version: u32,
    /// Public half of the recovery key. Needed once any job is encrypted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<PublicKey>,
    /// The recovery key, locked with the user's password. Each run also puts a
    /// copy next to the backups. Without it, only the recovery key itself opens
    /// them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked_key: Option<LockedKey>,
    /// Asks for a password before the window changes anything. Backups and the
    /// command line do without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_lock: Option<SettingsLock>,
    /// When jobs run, unless they have their own schedule.
    #[serde(default)]
    pub schedule: Schedule,
    /// What jobs keep, unless they have their own rules.
    #[serde(default)]
    pub retention: Retention,
    /// How the tray app behaves.
    #[serde(default)]
    pub app: App,
    /// Servers that jobs can fetch from.
    #[serde(default)]
    pub servers: Vec<Server>,
    /// What to back up.
    #[serde(default)]
    pub jobs: Vec<Job>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            public_key: None,
            locked_key: None,
            settings_lock: None,
            schedule: Schedule::default(),
            retention: Retention::default(),
            app: App::default(),
            servers: Vec::new(),
            jobs: Vec::new(),
        }
    }
}

/// Settings of the tray app. The command line ignores them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct App {
    /// Do not start a scheduled backup while a full-screen program is running.
    pub wait_for_full_screen: bool,
    /// Show a notification when a backup fails.
    pub notify_failure: bool,
    /// Show a notification when a backup succeeds.
    pub notify_success: bool,
    /// Ask once a day whether there is a new version of Sysel.
    pub look_for_updates: bool,
    /// Do not announce a new version while a full-screen program is running.
    pub updates_wait_for_full_screen: bool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            wait_for_full_screen: true,
            notify_failure: true,
            notify_success: false,
            look_for_updates: true,
            updates_wait_for_full_screen: true,
        }
    }
}

/// A server that is reached over SSH.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    /// Name that jobs refer to.
    pub id: Id,
    /// `user@host`, or a host from the user's SSH configuration.
    pub address: String,
    /// Port, if it is not the usual one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Key file, if `ssh` should not choose one itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<PathBuf>,
}

impl Server {
    /// Checks what can be checked without connecting.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] if the address is not one.
    pub fn validate(&self) -> Result<()> {
        check_address(&self.address)
    }
}

/// One backup: where from, where to and how.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// Short permanent name. It is part of every file name, so changing it
    /// makes Sysel lose track of older backups.
    pub id: Id,
    /// Name shown to the user.
    pub name: String,
    /// Folder that the archives are saved in.
    pub destination: PathBuf,
    /// Whether they also go to the user's Google Drive. Only the app does that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google_drive: Option<GoogleDrive>,
    /// Whether the archives are encrypted.
    #[serde(default = "yes")]
    pub encrypt: bool,
    /// Own schedule instead of the general one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Schedule>,
    /// Own rules for old backups instead of the general ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    /// What is backed up.
    pub source: Source,
}

/// What Google Drive is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoogleDrive {
    /// A second place, in addition to the destination.
    Copy,
    /// The only place. An archive waits in the destination until it has arrived.
    Only,
}

/// Where the files of a job come from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Source {
    /// A folder on this computer.
    Local {
        /// The folder.
        folder: PathBuf,
        /// Paths inside the folder to leave out.
        #[serde(default)]
        exclude: Vec<String>,
    },
    /// A folder on a server.
    Server {
        /// `id` of the server.
        server: Id,
        /// Absolute path on the server.
        folder: String,
        /// Paths inside the folder to leave out.
        #[serde(default)]
        exclude: Vec<String>,
        /// Save a consistent snapshot of each SQLite database, not the live file.
        #[serde(default = "yes")]
        sqlite_snapshots: bool,
        /// Command to run on the server first, such as a database dump.
        ///
        /// It is stored as plain text, so it must not contain a password.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
}

const fn yes() -> bool {
    true
}

/// A short name: lower-case letters, digits and hyphens.
///
/// It is used in file names on every system, so nothing else is allowed.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(String);

impl Id {
    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Id {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if text.is_empty()
            || text.len() > 40
            || !text.chars().all(allowed)
            || text.starts_with('-')
            || text.ends_with('-')
        {
            return Err(Error::Config(format!(
                "\"{text}\" is not a valid id. Use up to 40 lower-case letters, digits and hyphens"
            )));
        }
        Ok(Self(text.to_owned()))
    }
}

impl TryFrom<String> for Id {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<Id> for String {
    fn from(id: Id) -> Self {
        id.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Config {
    /// Reads and checks the settings file.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read, is not valid or does not make sense.
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|e| Error::io("cannot read", path, e))?;
        Self::from_toml(&text)
    }

    /// Reads and checks settings from text.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] with the line that is wrong.
    pub fn from_toml(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text).map_err(|e| Error::Config(e.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    /// Checks and saves the settings. The old file stays intact if this fails.
    ///
    /// # Errors
    ///
    /// Fails if the settings do not make sense or cannot be written.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let text = toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))?;
        replace_file(path, text.as_bytes())
    }

    /// The job with this id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] if there is none.
    pub fn job(&self, id: &str) -> Result<&Job> {
        self.jobs
            .iter()
            .find(|job| job.id.as_str() == id)
            .ok_or_else(|| Error::Config(format!("there is no backup called \"{id}\"")))
    }

    /// The server with this id.
    pub(crate) fn server(&self, id: &Id) -> Result<&Server> {
        self.servers
            .iter()
            .find(|server| server.id == *id)
            .ok_or_else(|| Error::Config(format!("there is no server called \"{id}\"")))
    }

    /// The schedule that applies to `job`.
    #[must_use]
    pub fn schedule_of<'a>(&'a self, job: &'a Job) -> &'a Schedule {
        job.schedule.as_ref().unwrap_or(&self.schedule)
    }

    /// The rules for old backups that apply to `job`.
    #[must_use]
    pub fn retention_of<'a>(&'a self, job: &'a Job) -> &'a Retention {
        job.retention.as_ref().unwrap_or(&self.retention)
    }

    /// Finds mistakes that would otherwise show up only during the night.
    fn validate(&self) -> Result<()> {
        if self.version != CONFIG_VERSION {
            return Err(Error::Config(format!(
                "the file has format {}, but this version of Sysel reads format {CONFIG_VERSION}",
                self.version
            )));
        }
        if self.locked_key.is_some() && self.public_key.is_none() {
            return Err(Error::Config("locked_key needs a public_key".into()));
        }
        all_different("server", self.servers.iter().map(|server| &server.id))?;
        all_different("backup", self.jobs.iter().map(|job| &job.id))?;
        for server in &self.servers {
            server.validate()?;
        }
        for job in &self.jobs {
            self.validate_job(job)
                .map_err(|e| Error::Config(format!("backup \"{}\": {e}", job.id)))?;
        }
        Ok(())
    }

    fn validate_job(&self, job: &Job) -> Result<()> {
        if job.encrypt && self.public_key.is_none() {
            return Err(Error::Config(
                "it is encrypted, but no recovery key has been set up".into(),
            ));
        }
        if job.google_drive.is_some() && !job.encrypt {
            return Err(Error::Config(
                "only encrypted backups can go to Google Drive".into(),
            ));
        }
        if !job.destination.is_absolute() {
            return Err(Error::Config("the destination must be a full path".into()));
        }
        match &job.source {
            Source::Local { folder, exclude } => {
                if !folder.is_absolute() {
                    return Err(Error::Config("the folder must be a full path".into()));
                }
                if comparable(&job.destination).starts_with(comparable(folder)) {
                    return Err(Error::Config(
                        "the destination is inside the folder, so each backup would contain the \
                         ones before it"
                            .into(),
                    ));
                }
                exclude.iter().try_for_each(|path| check_exclusion(path))
            }
            Source::Server {
                server,
                folder,
                exclude,
                ..
            } => {
                self.server(server)?;
                if !folder.starts_with('/') {
                    return Err(Error::Config("the folder must start with /".into()));
                }
                exclude.iter().try_for_each(|path| check_exclusion(path))
            }
        }
    }
}

fn all_different<'a>(what: &str, ids: impl Iterator<Item = &'a Id>) -> Result<()> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(Error::Config(format!(
                "there are two {what}s called \"{id}\""
            )));
        }
    }
    Ok(())
}

/// Accepts `user@host` and host aliases, and nothing that `ssh` could take for
/// an option.
fn check_address(address: &str) -> Result<()> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._-@:[]%".contains(c);
    if address.is_empty() || address.starts_with('-') || !address.chars().all(allowed) {
        return Err(Error::Config(format!(
            "\"{address}\" is not a server address. It should look like user@example.com"
        )));
    }
    Ok(())
}

/// Exclusions are plain paths inside the folder, written with `/`.
fn check_exclusion(path: &str) -> Result<()> {
    let plain = !path.is_empty()
        && !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if plain {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "cannot leave out \"{path}\". Write a path inside the folder, such as cache/images"
        )))
    }
}

/// Folder for Sysel's settings and history, following the system's conventions.
///
/// `%APPDATA%\Sysel` on Windows, `$XDG_CONFIG_HOME/sysel` or `~/.config/sysel`
/// elsewhere. `None` if the system does not say where that is.
#[must_use]
pub fn default_folder() -> Option<PathBuf> {
    let from_env = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(windows) {
        from_env("APPDATA").map(|folder| folder.join("Sysel"))
    } else {
        from_env("XDG_CONFIG_HOME")
            .or_else(|| from_env("HOME").map(|home| home.join(".config")))
            .map(|folder| folder.join("sysel"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::RecoveryKey;

    /// A full path on the system that runs the tests.
    fn full(path: &str) -> String {
        if cfg!(windows) {
            format!("C:/{path}")
        } else {
            format!("/{path}")
        }
    }

    fn sample() -> String {
        format!(
            r#"
            version = 1
            public_key = "{key}"

            [[servers]]
            id = "home"
            address = "me@example.com"

            [[jobs]]
            id = "apps"
            name = "Server apps"
            destination = "{apps}"

            [jobs.source]
            kind = "server"
            server = "home"
            folder = "/opt/stacks"
            exclude = ["music/library"]

            [[jobs]]
            id = "documents"
            name = "Documents"
            destination = "{docs}"
            encrypt = false
            retention = {{ daily = 3 }}

            [jobs.source]
            kind = "local"
            folder = "{folder}"
            "#,
            key = RecoveryKey::generate().public_key(),
            apps = full("backups/apps"),
            docs = full("backups/documents"),
            folder = full("documents"),
        )
    }

    #[track_caller]
    fn rejects(from: &str, to: &str, reason: &str) {
        let text = sample();
        assert!(text.contains(from), "{from:?} is not in the sample");
        let error = Config::from_toml(&text.replace(from, to))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(reason),
            "{error:?} does not mention {reason:?}"
        );
    }

    #[test]
    fn missing_settings_get_safe_defaults() {
        let config = Config::from_toml(&sample()).unwrap();
        let apps = config.job("apps").unwrap();
        assert!(apps.encrypt);
        assert_eq!(config.schedule_of(apps), &Schedule::default());
        assert!(matches!(
            apps.source,
            Source::Server {
                sqlite_snapshots: true,
                ..
            }
        ));
        let documents = config.job("documents").unwrap();
        assert_eq!(config.retention_of(documents).daily, 3);
        assert_eq!(config.retention_of(documents).weekly, 4);
    }

    #[test]
    fn saving_and_loading_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new/config.toml");
        let mut config = Config::from_toml(&sample()).unwrap();
        config.settings_lock = Some(SettingsLock::new(&"a password".to_owned().into()).unwrap());
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
    }

    #[test]
    fn mistakes_are_explained() {
        rejects("version = 1", "version = 2", "format 2");
        rejects("id = \"documents\"", "id = \"apps\"", "two backups");
        rejects("server = \"home\"", "server = \"away\"", "no server called");
        rejects(
            "folder = \"/opt/stacks\"",
            "folder = \"opt\"",
            "start with /",
        );
        rejects("id = \"apps\"", "id = \"../apps\"", "not a valid id");
        rejects("kind = \"local\"", "kind = \"local\"\nfodler = 1", "fodler");
    }

    #[test]
    fn nothing_readable_goes_to_google_drive() {
        rejects(
            "encrypt = false",
            "encrypt = false\ngoogle_drive = \"copy\"",
            "only encrypted",
        );
        let text = sample().replace("encrypt = false", "google_drive = \"only\"");
        let config = Config::from_toml(&text).unwrap();
        let documents = config.job("documents").unwrap();
        assert_eq!(documents.google_drive, Some(GoogleDrive::Only));
        assert_eq!(config.job("apps").unwrap().google_drive, None);
    }

    #[test]
    fn exclusions_cannot_leave_the_folder() {
        for path in ["../other", "/etc", "a/../../b", "", "a\\\\b"] {
            rejects("music/library", path, "cannot leave out");
        }
    }

    #[test]
    fn an_address_cannot_smuggle_in_an_ssh_option() {
        for address in ["-oProxyCommand=evil", "me@host evil", "host;evil", ""] {
            rejects("me@example.com", address, "not a server address");
        }
    }

    #[test]
    fn an_encrypted_job_needs_a_key() {
        let without_key: String = sample()
            .lines()
            .filter(|line| !line.contains("public_key"))
            .map(|line| format!("{line}\n"))
            .collect();
        let error = Config::from_toml(&without_key).unwrap_err();
        assert!(error.to_string().contains("no recovery key"));
    }

    #[test]
    fn a_backup_cannot_be_saved_into_itself() {
        rejects(
            &format!("destination = \"{}\"", full("backups/documents")),
            &format!("destination = \"{}\"", full("documents/backups")),
            "inside the folder",
        );
        if cfg!(windows) {
            rejects(
                &format!("destination = \"{}\"", full("backups/documents")),
                &format!("destination = \"{}\"", full("DOCUMENTS/backups")),
                "inside the folder",
            );
        }
    }
}
