//! Getting to know a server: its identity, a key to sign in with, and a test.
//!
//! `ssh` itself does all of it, so the result also counts for the command line
//! and for every other program that uses `ssh`.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_STANDARD_NO_PAD};
use sha2::{Digest, Sha256};

use super::server;
use crate::cancel::CancelToken;
use crate::config::Server;
use crate::files::printable;
use crate::{Error, Result};

/// Asks for the version of Python. `agent.py` needs 3.7.
const TEST: &str = "import sys\nprint(sys.version_info >= (3, 7))\n";

/// Connects the way a backup does and checks that the server is suitable.
///
/// # Errors
///
/// Fails like a backup would. [`Error::HostKey`] means that the server is not
/// known yet, see [`host_key`].
pub fn check(server: &Server, ssh: &Path, cancel: &CancelToken) -> Result<()> {
    let answer = server::call(server, ssh, TEST, cancel, |stream| {
        let mut answer = String::new();
        stream
            .take(100)
            .read_to_string(&mut answer)
            .map_err(|e| Error::Incomplete(e.to_string()))?;
        Ok(answer)
    })?;
    match answer.trim() {
        "True" => Ok(()),
        "False" => Err(Error::Source(format!(
            "Python on {} is too old. Sysel needs version 3.7 or later",
            server.address
        ))),
        // Some servers greet everyone, which would also spoil every backup.
        _ => Err(Error::Source(format!(
            "{} sends text of its own before the answer. Look for commands that print \
             something in the files that its shell runs at the start, such as .bashrc",
            server.address
        ))),
    }
}

/// The identity that a server claims to have. Only the user can tell whether it
/// is the right one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
    /// The line for the file of known hosts.
    line: String,
    /// Kind of key, such as `ssh-ed25519`.
    pub kind: String,
    /// The fingerprint as `ssh` shows it, such as `SHA256:47DEQ...`.
    pub fingerprint: String,
}

/// Asks an unknown server for its identity. It is neither trusted nor stored.
///
/// The connection ends before signing in, so that an impostor learns nothing,
/// not even which keys the user has.
///
/// # Errors
///
/// Fails if the server does not answer.
pub fn host_key(server: &Server, ssh: &Path, cancel: &CancelToken) -> Result<HostKey> {
    let failed = |e| Error::io("cannot use a temporary folder in", &std::env::temp_dir(), e);
    let folder = tempfile::tempdir().map_err(failed)?;
    let file = folder.path().join("host");
    // Quoted, as `ssh` allows several files here. It takes the first value that
    // it is given for an option, so these come before the usual ones.
    let known_hosts = format!(
        "UserKnownHostsFile=\"{}\"",
        file.display().to_string().replace('\\', "/")
    );
    let mut command = server::command(
        server,
        ssh,
        &[
            &known_hosts,
            "GlobalKnownHostsFile=none",
            "StrictHostKeyChecking=accept-new",
            "HashKnownHosts=no",
            "UpdateHostKeys=no",
            "PreferredAuthentications=none",
        ],
        "true",
    );
    let result = server::run(&mut command, server, ssh, "", cancel, |stream| {
        let mut rest = Vec::new();
        let _ = stream.take(1000).read_to_end(&mut rest);
        Ok(())
    });
    let text = fs::read_to_string(&file).unwrap_or_default();
    match text.lines().find_map(HostKey::from_line) {
        Some(key) => Ok(key),
        // The server refuses to go on without signing in. By then it must have
        // shown its identity, so any error without one is about something else.
        None => Err(result.err().unwrap_or_else(|| Error::Unreachable {
            server: server.address.clone(),
            detail: "it did not say who it is".into(),
        })),
    }
}

impl HostKey {
    fn from_line(line: &str) -> Option<Self> {
        let mut parts = line.split_ascii_whitespace();
        let (_host, kind, key) = (parts.next()?, parts.next()?, parts.next()?);
        let digest = Sha256::digest(BASE64_STANDARD.decode(key).ok()?);
        Some(Self {
            line: line.trim().to_owned(),
            kind: printable(kind),
            fingerprint: format!("SHA256:{}", BASE64_STANDARD_NO_PAD.encode(digest)),
        })
    }

    /// Adds the server to the known hosts in the file `known_hosts`.
    ///
    /// Only call this after the user has confirmed the fingerprint.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be changed.
    pub fn trust(&self, known_hosts: &Path) -> Result<()> {
        let failed = |e| Error::io("cannot write", known_hosts, e);
        if let Some(folder) = known_hosts.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(known_hosts)
            .map_err(failed)?;
        let mut old = Vec::new();
        file.read_to_end(&mut old).map_err(failed)?;
        // The last line may have been typed by hand and not ended.
        let start = if old.last().is_none_or(|&byte| byte == b'\n') {
            ""
        } else {
            "\n"
        };
        file.write_all(format!("{start}{}\n", self.line).as_bytes())
            .map_err(failed)
    }
}

/// The user's file of known hosts.
///
/// # Errors
///
/// Fails if the system does not say where the user's folder is.
pub fn known_hosts() -> Result<PathBuf> {
    std::env::home_dir()
        .map(|home| home.join(".ssh").join("known_hosts"))
        .ok_or_else(|| Error::Source("the folder of the current user is unknown".into()))
}

/// Creates an SSH key without a password at `path`, or uses the one that is
/// there. Returns the public half: the line that the server needs.
///
/// Whoever can read the file can sign in, just as Sysel does at night. `ssh`
/// refuses to use it if other users could.
///
/// # Errors
///
/// Fails if the key cannot be created or read.
pub fn create_key(path: &Path, ssh: &Path) -> Result<String> {
    let public = path.with_added_extension("pub");
    if !path.try_exists().unwrap_or(true) {
        let failed = |e| Error::io("cannot write", path, e);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        // Next to `ssh`, or found the same way.
        let program = ssh.with_file_name("ssh-keygen");
        let mut command = Command::new(&program);
        command
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "sysel", "-f"])
            .arg(path)
            .stdin(Stdio::null());
        server::hide_console(&mut command);
        let output = command
            .output()
            .map_err(|e| Error::io("cannot start", &program, e))?;
        if !output.status.success() {
            return Err(Error::Source(format!(
                "the SSH key could not be created: {}",
                printable(&String::from_utf8_lossy(&output.stderr))
            )));
        }
    }
    let line = fs::read_to_string(&public).map_err(|e| Error::io("cannot read", &public, e))?;
    Ok(printable(&line))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up key of the right shape.
    const LINE: &str = "example.com ssh-ed25519 \
         AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    #[test]
    fn the_fingerprint_is_the_one_that_ssh_shows() {
        let key = HostKey::from_line(LINE).unwrap();
        assert_eq!(key.kind, "ssh-ed25519");
        let expected = Sha256::digest(
            BASE64_STANDARD
                .decode(LINE.split(' ').next_back().unwrap())
                .unwrap(),
        );
        assert_eq!(
            key.fingerprint,
            format!("SHA256:{}", BASE64_STANDARD_NO_PAD.encode(expected))
        );
        assert!(!key.fingerprint.ends_with('='));
        assert_eq!(HostKey::from_line("example.com ssh-ed25519"), None);
        assert_eq!(HostKey::from_line("a b not-base64!"), None);
    }

    #[test]
    fn trusting_a_server_keeps_the_others() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(".ssh/known_hosts");
        let key = HostKey::from_line(LINE).unwrap();
        key.trust(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{LINE}\n"));

        fs::write(&path, "other ssh-rsa AAAA").unwrap();
        key.trust(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("other ssh-rsa AAAA\n{LINE}\n"));
    }

    #[test]
    fn a_key_is_created_once_and_then_used_again() {
        let ssh = server::default_ssh();
        if Command::new(ssh.with_file_name("ssh-keygen"))
            .arg("-?")
            .output()
            .is_err()
        {
            return; // There is no SSH on this computer.
        }
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("with space/key");
        let first = create_key(&path, &ssh).unwrap();
        assert!(first.starts_with("ssh-ed25519 ") && first.ends_with(" sysel"));
        let private = fs::read(&path).unwrap();
        assert_eq!(create_key(&path, &ssh).unwrap(), first);
        assert_eq!(fs::read(&path).unwrap(), private);
    }
}
