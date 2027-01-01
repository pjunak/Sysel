//! Backs up a pretend server and restores the result.
//!
//! A small shell script stands in for `ssh` and runs the command on this computer.
//! Everything else is real, including the Python program that Sysel sends. That
//! program is for Linux servers, so these tests do not run on Windows.

#![cfg(unix)]
// Clippy does not count helper functions as tests.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use sysel_core::crypto::RecoveryKey;
use sysel_core::source::{check, host_key, measure};
use sysel_core::{CancelToken, Config, Error, Outcome, Result, Run, archive};
use tempfile::TempDir;

/// Skips the options, then runs the command as the server's shell would.
const WORKING_SSH: &str = r#"while [ "$1" != "--" ]; do shift; done; exec sh -c "$3""#;

struct Fixture {
    folder: TempDir,
    key: RecoveryKey,
    /// Extra lines for the job's source.
    options: String,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            folder: tempfile::tempdir().unwrap(),
            key: RecoveryKey::generate(),
            options: String::new(),
        };
        fs::create_dir(fixture.path("data")).unwrap();
        fs::create_dir(fixture.path("home")).unwrap();
        fs::write(fixture.path("data/hello.txt"), "hello").unwrap();
        fixture.ssh(WORKING_SSH);
        fixture
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// Replaces the pretend `ssh`.
    fn ssh(&self, script: &str) {
        let path = self.path("ssh");
        let home = self.path("home");
        let text = format!("#!/bin/sh\nexport HOME='{}'\n{script}\n", home.display());
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn config(&self) -> Result<Config> {
        Config::from_toml(&format!(
            r#"
            version = 1
            public_key = "{key}"
            [[servers]]
            id = "home"
            address = "me@example.com"
            [[jobs]]
            id = "apps"
            name = "Apps"
            destination = "{base}/backups"
            [jobs.source]
            kind = "server"
            server = "home"
            folder = "{base}/data"
            {options}
            "#,
            key = self.key.public_key(),
            base = self.folder.path().display(),
            options = self.options,
        ))
    }

    fn backup(&self, cancel: &CancelToken) -> Result<Outcome> {
        let config = self.config()?;
        Run {
            config: &config,
            job: config.job("apps")?,
            ssh: &self.path("ssh"),
            cancel,
        }
        .backup("2026-12-31T19:00:00Z".parse().unwrap(), &mut |_| {})
    }

    fn backup_now(&self) -> Result<Outcome> {
        self.backup(&CancelToken::new())
    }

    fn restore(&self, outcome: &Outcome) -> PathBuf {
        let target = self.path("restored");
        archive::restore(
            &outcome.backup.path,
            Some(&self.key),
            &target,
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
        target
    }

    /// Nothing may stay behind in the home folder of the server.
    fn assert_home_is_clean(&self) {
        assert_eq!(fs::read_dir(self.path("home")).unwrap().count(), 0);
    }
}

fn python(code: &str, argument: &Path) -> String {
    let output = Command::new("python3")
        .args(["-c", code])
        .arg(argument)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn files_come_back_as_they_were() {
    let mut fixture = Fixture::new();
    fixture.options = r#"exclude = ["cache"]"#.into();
    let data = fixture.path("data");
    let long = "long-name-".repeat(20);
    fs::create_dir_all(data.join("sub/deep")).unwrap();
    fs::create_dir(data.join("cache")).unwrap();
    fs::write(data.join("cache/junk"), "junk").unwrap();
    fs::write(data.join("sub/příliš žluťoučký.txt"), "ž").unwrap();
    fs::write(data.join("sub/deep").join(&long), vec![7; 1_000_000]).unwrap();
    fs::hard_link(data.join("hello.txt"), data.join("same.txt")).unwrap();
    std::os::unix::fs::symlink("hello.txt", data.join("link")).unwrap();

    let outcome = fixture.backup_now().unwrap();
    assert_eq!(outcome.report.files, 4);
    assert_eq!(outcome.report.skipped, []);
    let bytes = fs::read(&outcome.backup.path).unwrap();
    assert!(bytes.starts_with(b"age-encryption.org/v1"));

    let restored = fixture.restore(&outcome);
    let same = Command::new("diff")
        .args(["-r", "--no-dereference", "--exclude=cache"])
        .args([&data, &restored])
        .output()
        .unwrap();
    assert!(same.status.success(), "{same:?}");
    assert!(!restored.join("cache").exists());
    fixture.assert_home_is_clean();
}

#[test]
fn a_database_in_use_is_saved_with_its_latest_changes() {
    let fixture = Fixture::new();
    let database = fixture.path("data/app.db");
    // Ends without closing, so the row exists only in the `-wal` file.
    python(
        "import os, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute('pragma journal_mode=wal')
db.execute('create table t (x)')
db.execute('insert into t values (42)')
db.commit()
os._exit(0)",
        &database,
    );
    assert!(fixture.path("data/app.db-wal").exists());

    let outcome = fixture.backup_now().unwrap();
    assert_eq!(outcome.report.databases, 1);
    assert_eq!(outcome.report.files, 2);
    assert_eq!(outcome.report.warnings, []);

    let restored = fixture.restore(&outcome);
    assert!(!restored.join("app.db-wal").exists());
    let row = python(
        "import sqlite3, sys
print(sqlite3.connect(sys.argv[1]).execute('select x from t').fetchone()[0])",
        &restored.join("app.db"),
    );
    assert_eq!(row, "42");
    fixture.assert_home_is_clean();
}

#[test]
fn reading_a_database_leaves_nothing_next_to_it() {
    let fixture = Fixture::new();
    // Closed properly, so there is no log. Reading it would create one.
    python(
        "import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute('pragma journal_mode=wal')
db.execute('create table t (x)')
db.execute('insert into t values (42)')
db.commit()
db.close()",
        &fixture.path("data/app.db"),
    );
    let names = || {
        let entries = fs::read_dir(fixture.path("data")).unwrap();
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(names(), ["app.db", "hello.txt"]);

    let outcome = fixture.backup_now().unwrap();
    assert_eq!(outcome.report.databases, 1);
    assert_eq!(outcome.report.warnings, []);
    assert_eq!(names(), ["app.db", "hello.txt"]);
    fixture.assert_home_is_clean();
}

#[test]
fn a_database_that_stays_locked_does_not_stop_the_backup() {
    let fixture = Fixture::new();
    let mut program = Command::new("python3")
        .args([
            "-c",
            "import sqlite3, sys
db = sqlite3.connect(sys.argv[1], isolation_level=None)
db.execute('create table t (x)')
db.execute('insert into t values (42)')
db.execute('begin exclusive')
print('locked', flush=True)
sys.stdin.read()",
        ])
        .arg(fixture.path("data/app.db"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(program.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "locked\n");

    // Without a limit, this would never end. Then the test must not hang either.
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(60));
        stop.cancel();
    });
    let result = fixture.backup(&cancel);
    program.kill().unwrap();
    program.wait().unwrap();

    let outcome = result.unwrap();
    assert_eq!(outcome.report.databases, 1);
    assert_eq!(outcome.report.warnings, []);
    let row = python(
        "import sqlite3, sys
print(sqlite3.connect(sys.argv[1]).execute('select x from t').fetchone()[0])",
        &fixture.restore(&outcome).join("app.db"),
    );
    assert_eq!(row, "42");
    fixture.assert_home_is_clean();
}

#[test]
fn without_snapshots_nothing_is_written_on_the_server() {
    let mut fixture = Fixture::new();
    fixture.options = "sqlite_snapshots = false".into();
    let home = fixture.path("home");
    // Creating anything in it would fail, and so would the backup.
    fs::set_permissions(&home, fs::Permissions::from_mode(0o500)).unwrap();
    fixture.ssh(&format!("export TMPDIR=/nowhere\n{WORKING_SSH}"));
    let outcome = fixture.backup_now().unwrap();
    assert_eq!(outcome.report.files, 1);
    fixture.assert_home_is_clean();
}

#[test]
fn a_damaged_database_is_copied_as_it_is_with_a_warning() {
    let fixture = Fixture::new();
    let contents = [b"SQLite format 3\0".as_slice(), &[0xff; 5000]].concat();
    fs::write(fixture.path("data/bad.db"), &contents).unwrap();

    let outcome = fixture.backup_now().unwrap();
    assert_eq!(outcome.report.warnings[0].path, "bad.db");
    let restored = fixture.restore(&outcome);
    assert_eq!(fs::read(restored.join("bad.db")).unwrap(), contents);
    fixture.assert_home_is_clean();
}

#[test]
fn the_command_to_run_first_cannot_disturb_the_archive() {
    let mut fixture = Fixture::new();
    let dump = fixture.path("data/dump.sql");
    fixture.options = format!("before = \"echo noise; echo data > '{}'\"", dump.display());
    let outcome = fixture.backup_now().unwrap();
    assert_eq!(outcome.report.files, 2);

    fixture.options = "before = \"echo broken >&2; exit 3\"".into();
    fs::remove_dir_all(fixture.path("backups")).unwrap();
    let error = fixture.backup_now().unwrap_err().to_string();
    assert!(
        error.contains("broken") && error.contains("exit code 3"),
        "{error}"
    );
}

#[test]
fn sizes_are_added_up_without_reading_or_running_anything() {
    let mut fixture = Fixture::new();
    fixture.options = "exclude = [\"cache\"]\nbefore = \"exit 3\"".into();
    let data = fixture.path("data");
    fs::create_dir_all(data.join("sub/deep")).unwrap();
    fs::create_dir(data.join("cache")).unwrap();
    fs::write(data.join("sub/deep/file"), [1; 1000]).unwrap();
    fs::write(data.join("cache/junk"), [1; 1000]).unwrap();

    let config = fixture.config().unwrap();
    let source = &config.job("apps").unwrap().source;
    let sizes = measure(&config, source, &fixture.path("ssh"), &CancelToken::new()).unwrap();
    // `hello.txt` has 5 bytes.
    assert_eq!((sizes.bytes, sizes.files, sizes.unreadable), (1005, 2, 0));
    assert_eq!(sizes.folders.len(), 1);
    assert_eq!(sizes.folders[0].name, "sub");
    assert_eq!(sizes.folders[0].bytes, 1000);
    fixture.assert_home_is_clean();
}

#[test]
fn an_empty_or_missing_folder_is_an_error() {
    let fixture = Fixture::new();
    fs::remove_file(fixture.path("data/hello.txt")).unwrap();
    let error = fixture.backup_now().unwrap_err();
    assert!(error.to_string().contains("no files"), "{error}");

    fs::remove_dir(fixture.path("data")).unwrap();
    let error = fixture.backup_now().unwrap_err();
    assert!(error.to_string().contains("there is no folder"), "{error}");
}

#[test]
fn connection_problems_are_told_apart() {
    let fixture = Fixture::new();
    let failing = |message: &str, code: u8| {
        fixture.ssh(&format!("echo '{message}' >&2; exit {code}"));
        fixture.backup_now().unwrap_err()
    };
    let error = failing("Host key verification failed.", 255);
    assert!(matches!(error, Error::HostKey { .. }) && !error.is_temporary());
    let error = failing("me@example.com: Permission denied (publickey).", 255);
    assert!(matches!(error, Error::SignIn { .. }) && !error.is_temporary());
    let error = failing("connect to host example.com port 22: timed out", 255);
    assert!(matches!(error, Error::Unreachable { .. }) && error.is_temporary());
    let error = failing("sh: 1: python3: not found", 127);
    assert!(error.to_string().contains("Python 3 is not installed"));
}

#[test]
fn a_server_is_tested_the_way_a_backup_uses_it() {
    let fixture = Fixture::new();
    let server = fixture.config().unwrap().servers.remove(0);
    let test = || check(&server, &fixture.path("ssh"), &CancelToken::new());
    test().unwrap();

    fixture.ssh(&format!("echo Welcome; {WORKING_SSH}"));
    let error = test().unwrap_err();
    assert!(error.to_string().contains("text of its own"), "{error}");
}

#[test]
fn a_stranger_is_asked_for_its_identity_and_nothing_else() {
    let fixture = Fixture::new();
    let server = fixture.config().unwrap().servers.remove(0);
    let ask = || host_key(&server, &fixture.path("ssh"), &CancelToken::new());
    // Writes down the options, and the identity where `ssh` would put it.
    fixture.ssh(
        r#"echo "$@" > "$HOME/options"
        file=$(echo "$2" | sed 's/.*="\(.*\)"/\1/')
        echo "example.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5" > "$file"
        echo "Permission denied (publickey)." >&2; exit 255"#,
    );
    let key = ask().unwrap();
    assert_eq!(key.kind, "ssh-ed25519");
    assert!(key.fingerprint.starts_with("SHA256:"));
    let options = fs::read_to_string(fixture.path("home/options")).unwrap();
    assert!(options.contains("PreferredAuthentications=none"));
    assert!(!options.contains("python3"));

    fixture.ssh("echo 'Connection refused' >&2; exit 255");
    assert!(matches!(ask(), Err(Error::Unreachable { .. })));
}

#[test]
fn a_connection_that_breaks_leaves_no_backup() {
    let fixture = Fixture::new();
    fs::write(fixture.path("data/big"), vec![1; 3_000_000]).unwrap();
    fixture.ssh(&format!(
        "( {} ) | head -c 1000000; exit 0",
        WORKING_SSH.replace("exec ", "")
    ));
    let error = fixture.backup_now().unwrap_err();
    assert!(matches!(error, Error::Incomplete(_)), "{error:?}");
    let left: Vec<_> = fs::read_dir(fixture.path("backups"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, [".sysel.lock"]);
}

#[test]
fn a_silent_connection_can_be_stopped() {
    let fixture = Fixture::new();
    fixture.ssh("exec sleep 60");
    let cancel = CancelToken::new();
    let started = Instant::now();
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(300));
            cancel.cancel();
        });
        fixture.backup(&cancel)
    });
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
}
