//! `sysel`, the command line of the backup engine.
//!
//! Its main purpose is recovery: with it, backups can be checked and restored on
//! any computer, without the app or its settings.

mod output;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use jiff::Timestamp;
use sysel_core::archive;
use sysel_core::config::default_folder;
use sysel_core::crypto::{LockedKey, MIN_PASSWORD_CHARS, RecoveryKey};
use sysel_core::disk::{self, size_text as size};
use sysel_core::history::{History, Record, RunResult};
use sysel_core::secrecy::{ExposeSecret, SecretString};
use sysel_core::source::{self, default_ssh};
use sysel_core::{CancelToken, Config, Error, Result, Run};

use output::{ProgressLine, notes};

/// Fetches, encrypts, checks and restores backups.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Settings file. The default is the one that the app uses.
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check the settings file.
    CheckConfig,
    /// Make a backup now.
    Run {
        /// Id of the backup in the settings.
        job: String,
        /// Read everything, but save nothing.
        #[arg(long)]
        rehearse: bool,
    },
    /// Show how large the folders are that would be backed up.
    Sizes {
        /// Id of the backup in the settings.
        job: String,
    },
    /// List finished backups.
    List {
        /// Id of the backup in the settings.
        job: String,
    },
    /// Never delete a backup automatically.
    Pin {
        /// The archive.
        archive: PathBuf,
    },
    /// Let a pinned backup be deleted again when its time comes.
    Unpin {
        /// The archive.
        archive: PathBuf,
    },
    /// Check that an archive is undamaged.
    Verify {
        /// The archive.
        archive: PathBuf,
        /// Also decrypt it and read it to the end.
        #[arg(long)]
        full: bool,
        #[command(flatten)]
        key: KeySource,
    },
    /// Take the files out of an archive.
    Restore {
        /// The archive.
        archive: PathBuf,
        /// New or empty folder for the files.
        target: PathBuf,
        #[command(flatten)]
        key: KeySource,
    },
    /// Save the unencrypted .tar from inside an archive.
    Export {
        /// The archive.
        archive: PathBuf,
        /// New file for the tar.
        target: PathBuf,
        #[command(flatten)]
        key: KeySource,
    },
    /// Create or check a recovery key.
    #[command(subcommand)]
    Key(KeyCommand),
}

#[derive(Subcommand)]
enum KeyCommand {
    /// Choose a password, create a key that it opens, and show the settings for it.
    New,
    /// Show the recovery key itself, to keep on paper in case the password is lost.
    Show,
    /// Check that a password or key opens new backups.
    Check {
        #[command(flatten)]
        key: KeySource,
    },
}

/// Where the recovery key comes from.
///
/// There is no option for the key or the password: other programs can read
/// command lines, and shells remember them.
#[derive(Args)]
struct KeySource {
    /// File with the recovery key, as it is or locked. Without it, Sysel asks for
    /// the password.
    #[arg(long, value_name = "FILE")]
    key_file: Option<PathBuf>,
}

impl KeySource {
    /// The key from the file, if one was given.
    fn read_file(&self) -> Result<Option<RecoveryKey>> {
        let Some(path) = &self.key_file else {
            return Ok(None);
        };
        let text = fs::read_to_string(path)
            .map(SecretString::from)
            .map_err(|e| Error::Key(format!("cannot read {}: {e}", path.display())))?;
        match text.expose_secret().parse::<LockedKey>() {
            Ok(locked) => locked.unlock(&ask("Password: ")?),
            Err(_) => RecoveryKey::parse(text.expose_secret()),
        }
        .map(Some)
    }

    /// Asks only if the archive needs a key.
    fn read_for(&self, archive: &Path, cli: &Cli) -> Result<Option<RecoveryKey>> {
        if !archive::is_encrypted(archive)? {
            return Ok(None);
        }
        if let Some(key) = self.read_file()? {
            return Ok(Some(key));
        }
        // Recovery must work without any settings, so problems there do not matter.
        let locked = config_path(cli)
            .and_then(|path| Config::load(&path))
            .ok()
            .and_then(|config| config.locked_key);
        let secret = ask("Password or recovery key: ")?;
        archive::unlock(archive, &secret, locked.as_ref()).map(Some)
    }
}

/// Asks for a secret without showing it.
fn ask(question: &str) -> Result<SecretString> {
    rpassword::prompt_password(question)
        .map(SecretString::from)
        .map_err(|e| Error::Key(format!("cannot read what you typed: {e}")))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match execute(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn execute(cli: &Cli) -> Result<()> {
    // Ctrl+C ends the whole program. The next run removes what is unfinished.
    let cancel = CancelToken::new();
    match &cli.command {
        Command::CheckConfig => {
            let path = config_path(cli)?;
            let config = Config::load(&path)?;
            println!("{} is valid.", path.display());
            for job in &config.jobs {
                println!("  {}: {}", job.id, job.name);
            }
            Ok(())
        }
        Command::Run { job, rehearse } => run(cli, job, *rehearse, &cancel),
        Command::Sizes { job } => sizes(cli, job, &cancel),
        Command::List { job } => list(cli, job),
        Command::Pin { archive } => archive::set_pinned(archive, true),
        Command::Unpin { archive } => archive::set_pinned(archive, false),
        Command::Verify { archive, full, key } => {
            let key = if *full {
                key.read_for(archive, cli)?
            } else {
                None
            };
            let mut line = ProgressLine::new();
            let report = archive::verify(archive, key.as_ref(), &cancel, &mut |p| line.show(p));
            line.clear();
            match report? {
                Some(report) => println!("Undamaged. All {} files can be read.", report.files),
                None => println!("The checksum is right. Add --full to decrypt and read it too."),
            }
            Ok(())
        }
        Command::Restore {
            archive,
            target,
            key,
        } => {
            let key = key.read_for(archive, cli)?;
            let mut line = ProgressLine::new();
            let restored = archive::restore(archive, key.as_ref(), target, &cancel, &mut |p| {
                line.show(p)
            });
            line.clear();
            let restored = restored?;
            println!("Restored {} files to {}.", restored.files, target.display());
            notes(
                "Not restored",
                restored.skipped.len() as u64,
                &restored.skipped,
            );
            notes(
                "Missing or incomplete since the backup was made",
                restored.report.skipped_total,
                &restored.report.skipped,
            );
            Ok(())
        }
        Command::Export {
            archive,
            target,
            key,
        } => {
            let key = key.read_for(archive, cli)?;
            let mut line = ProgressLine::new();
            let report = archive::export(archive, key.as_ref(), target, &cancel, &mut |p| {
                line.show(p)
            });
            line.clear();
            println!("Saved {} files in {}.", report?.files, target.display());
            Ok(())
        }
        Command::Key(KeyCommand::New) => new_key(),
        Command::Key(KeyCommand::Show) => {
            let locked = Config::load(&config_path(cli)?)?.locked_key;
            let locked = locked
                .ok_or_else(|| Error::Key("there is no locked key in the settings".into()))?;
            let key = locked.unlock(&ask("Password: ")?)?;
            println!(
                "Anyone with this key can open your encrypted backups:\n\n{}",
                key.to_secret_string().expose_secret()
            );
            Ok(())
        }
        Command::Key(KeyCommand::Check { key }) => {
            let config = Config::load(&config_path(cli)?)?;
            let key = match (key.read_file()?, &config.locked_key) {
                (Some(key), _) => key,
                (None, Some(locked)) => locked.unlock(&ask("Password: ")?)?,
                (None, None) => RecoveryKey::parse(ask("Recovery key: ")?.expose_secret())?,
            };
            if config.public_key.as_ref() == Some(&key.public_key()) {
                println!("This opens new backups.");
                Ok(())
            } else {
                Err(Error::Key(
                    "it is a valid key, but not the one in the settings".into(),
                ))
            }
        }
    }
}

fn run(cli: &Cli, job: &str, rehearse: bool, cancel: &CancelToken) -> Result<()> {
    let config_path = config_path(cli)?;
    let config = Config::load(&config_path)?;
    let job = config.job(job)?;
    let run = Run {
        config: &config,
        job,
        ssh: &default_ssh(),
        cancel,
    };
    let mut line = ProgressLine::new();

    if rehearse {
        let report = run.rehearse(&mut |p| line.show(p));
        line.clear();
        let report = report?;
        println!(
            "{} files can be backed up, {} of them as database snapshots.",
            report.files, report.databases
        );
        notes("Cannot be read", report.skipped_total, &report.skipped);
        notes("Warnings", report.warnings.len() as u64, &report.warnings);
        return Ok(());
    }

    let started = Timestamp::now();
    let result = run.backup(started, &mut |p| line.show(p));
    line.clear();
    let logged = History::at(&config_path.with_file_name("history.jsonl")).add(&Record {
        job: job.id.clone(),
        started,
        finished: Timestamp::now(),
        result: RunResult::from(&result),
    });
    if let Err(error) = logged {
        eprintln!("Warning: the run is missing from the history: {error}");
    }

    let outcome = result?;
    println!(
        "Saved {} files ({}) in {}.",
        outcome.report.files,
        size(outcome.backup.manifest.size),
        outcome.backup.path.display()
    );
    if job.google_drive.is_some() {
        println!("The Windows app uploads it to Google Drive.");
    }
    notes(
        "Not backed up",
        outcome.report.skipped_total,
        &outcome.report.skipped,
    );
    notes(
        "Warnings",
        outcome.report.warnings.len() as u64,
        &outcome.report.warnings,
    );
    if !outcome.deleted.is_empty() {
        println!("Deleted {} old backups.", outcome.deleted.len());
    }
    if let Some(error) = outcome.cleanup_error {
        eprintln!("Warning: old backups could not be deleted: {error}");
    }
    Ok(())
}

fn sizes(cli: &Cli, job: &str, cancel: &CancelToken) -> Result<()> {
    let config = Config::load(&config_path(cli)?)?;
    let job = config.job(job)?;
    let sizes = source::measure(&config, &job.source, &default_ssh(), cancel)?;
    for folder in &sizes.folders {
        println!(
            "{:>9}  {:>7} files  {}",
            size(folder.bytes),
            folder.files,
            folder.name.escape_debug()
        );
    }
    println!(
        "{:>9}  {:>7} files  in total",
        size(sizes.bytes),
        sizes.files
    );
    if sizes.unreadable > 0 {
        println!("{} folders could not be read.", sizes.unreadable);
    }
    let space = disk::space(&job.destination)?;
    println!(
        "{:>9}  free for {}",
        size(space.free),
        job.destination.display()
    );
    Ok(())
}

fn list(cli: &Cli, job: &str) -> Result<()> {
    let config = Config::load(&config_path(cli)?)?;
    let job = config.job(job)?;
    let listing = archive::list(&job.destination, &job.id)?;
    for backup in &listing.backups {
        println!(
            "{}  {:>9}  {:>7} files  {}{}",
            backup
                .created
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M"),
            size(backup.manifest.size),
            backup.manifest.files,
            backup.path.display(),
            if backup.manifest.pinned {
                "  pinned"
            } else {
                ""
            },
        );
    }
    if listing.backups.is_empty() {
        println!("There are no backups in {}.", job.destination.display());
    }
    for path in &listing.unknown {
        println!("No manifest, never deleted: {}", path.display());
    }
    Ok(())
}

fn new_key() -> Result<()> {
    println!(
        "Choose a password of at least {MIN_PASSWORD_CHARS} characters. Four random words are \
         good.\nWithout it, nobody can open your encrypted backups, so keep a copy somewhere safe."
    );
    let password = ask("Password: ")?;
    let key = RecoveryKey::generate();
    let locked = key.lock(&password)?;
    if ask("The same password again: ")?.expose_secret() != password.expose_secret() {
        return Err(Error::Key("the two passwords are different".into()));
    }
    println!(
        "\nPut these lines at the top of the settings file, below the version:\n\n\
         public_key = \"{}\"\nlocked_key = \"\"\"\n{}\"\"\"",
        key.public_key(),
        locked.as_str()
    );
    Ok(())
}

fn config_path(cli: &Cli) -> Result<PathBuf> {
    cli.config
        .clone()
        .or_else(|| default_folder().map(|folder| folder.join("config.toml")))
        .ok_or_else(|| Error::Config("no settings file. Name one with --config".into()))
}
