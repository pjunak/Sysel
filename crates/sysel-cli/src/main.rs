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
use sysel_core::crypto::RecoveryKey;
use sysel_core::history::{History, Record, RunResult};
use sysel_core::secrecy::ExposeSecret;
use sysel_core::source::default_ssh;
use sysel_core::{CancelToken, Config, Error, Result, Run};

use output::{ProgressLine, notes, size};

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
    /// List finished backups.
    List {
        /// Id of the backup in the settings.
        job: String,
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
    /// Create a new key and show it once.
    New,
    /// Check that a key is the one that new backups are encrypted for.
    Check {
        #[command(flatten)]
        key: KeySource,
    },
}

/// Where the recovery key comes from.
///
/// There is no option for the key itself: other programs can read command lines,
/// and shells remember them.
#[derive(Args)]
struct KeySource {
    /// File with the recovery key. Without it, Sysel asks for the key.
    #[arg(long, value_name = "FILE")]
    key_file: Option<PathBuf>,
}

impl KeySource {
    fn read(&self) -> Result<RecoveryKey> {
        let text = match &self.key_file {
            Some(path) => fs::read_to_string(path),
            None => rpassword::prompt_password("Recovery key (it is not shown): "),
        }
        .map_err(|e| Error::Key(format!("cannot read it: {e}")))?;
        RecoveryKey::parse(&text)
    }

    /// Asks only if the archive needs a key.
    fn read_for(&self, archive: &Path) -> Result<Option<RecoveryKey>> {
        if archive::is_encrypted(archive)? {
            self.read().map(Some)
        } else {
            Ok(None)
        }
    }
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
        Command::List { job } => list(cli, job),
        Command::Verify { archive, full, key } => {
            let key = if *full { key.read_for(archive)? } else { None };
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
            let key = key.read_for(archive)?;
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
            Ok(())
        }
        Command::Export {
            archive,
            target,
            key,
        } => {
            let key = key.read_for(archive)?;
            let mut line = ProgressLine::new();
            let report = archive::export(archive, key.as_ref(), target, &cancel, &mut |p| {
                line.show(p)
            });
            line.clear();
            println!("Saved {} files in {}.", report?.files, target.display());
            Ok(())
        }
        Command::Key(KeyCommand::New) => {
            new_key();
            Ok(())
        }
        Command::Key(KeyCommand::Check { key }) => {
            let config = Config::load(&config_path(cli)?)?;
            if config.public_key.as_ref() == Some(&key.read()?.public_key()) {
                println!("This is the right key.");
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

fn new_key() {
    let key = RecoveryKey::generate();
    println!(
        "Recovery key. Save it in a password manager and on paper. Sysel does not\n\
         keep it, and without it nobody can open your encrypted backups:\n\n{}\n\n\
         Line for the settings file:\n\npublic_key = \"{}\"",
        key.to_secret_string().expose_secret(),
        key.public_key()
    );
}

fn config_path(cli: &Cli) -> Result<PathBuf> {
    cli.config
        .clone()
        .or_else(|| default_folder().map(|folder| folder.join("config.toml")))
        .ok_or_else(|| Error::Config("no settings file. Name one with --config".into()))
}
