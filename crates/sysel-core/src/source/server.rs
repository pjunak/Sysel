//! Reads a folder on a server over SSH.
//!
//! The system's own `ssh` does the connecting. Sysel therefore never sees a
//! password or a private SSH key, and the user's SSH configuration and known
//! hosts apply. The server needs Python 3 and nothing else: Sysel sends it
//! `agent.py` each time and leaves nothing behind.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Serialize;

use crate::cancel::CancelToken;
use crate::config::Server;
use crate::files::printable;
use crate::inspect::{Ignore, copy_and_check};
use crate::progress::{OnProgress, Progress};
use crate::report::Report;
use crate::source::Sizes;
use crate::{Error, Result};

/// The program that runs on the server.
const AGENT: &str = include_str!("agent.py");

/// Exit code of `ssh` for its own errors, such as a failed connection.
const SSH_FAILED: i32 = 255;
/// The same on Windows if the connection breaks later on.
const SSH_BROKEN: i32 = -1;
/// Exit code of a shell that cannot find a program.
const NOT_FOUND: i32 = 127;
/// Exit code of `agent.py` when trying again may help.
const TEMPORARY: i32 = 75;

/// How often a run checks whether it should stop while no data arrives.
const POLL: Duration = Duration::from_millis(200);

/// What `agent.py` can do.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    /// Send the files.
    Backup,
    /// Only add up their sizes.
    Measure,
}

/// What `agent.py` is asked to do.
#[derive(Serialize)]
pub(super) struct Request<'a> {
    pub(super) version: u32,
    pub(super) action: Action,
    pub(super) folder: &'a str,
    pub(super) exclude: &'a [String],
    pub(super) sqlite_snapshots: bool,
    pub(super) before: Option<&'a str>,
}

impl Request<'_> {
    /// `agent.py` with this request in front of it.
    ///
    /// The request travels inside the program, not on the command line, where
    /// other users of the server could see it. Base64 has no characters that
    /// mean anything to Python, so nothing in it can become code.
    fn to_program(&self) -> Result<String> {
        let json = serde_json::to_vec(self).map_err(|e| Error::Config(e.to_string()))?;
        let request = BASE64_STANDARD.encode(json);
        Ok(format!("REQUEST = \"{request}\"\n{AGENT}"))
    }
}

/// The `ssh` to use: the one that belongs to Windows, or the one on the path.
#[must_use]
pub fn default_ssh() -> PathBuf {
    std::env::var_os("SystemRoot")
        .filter(|_| cfg!(windows))
        .map(|root| PathBuf::from(root).join(r"System32\OpenSSH\ssh.exe"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "ssh".into())
}

/// Fetches the files that `request` asks for and writes them to `output`.
pub(super) fn write_tar(
    server: &Server,
    ssh: &Path,
    request: &Request<'_>,
    output: &mut dyn Write,
    cancel: &CancelToken,
    progress: OnProgress<'_>,
) -> Result<Report> {
    progress(Progress::Starting);
    call(server, ssh, &request.to_program()?, cancel, |stream| {
        copy_and_check(stream, output, &mut Ignore, cancel, progress)
    })
}

/// Asks for the sizes of the folders that `request` names.
pub(super) fn measure(
    server: &Server,
    ssh: &Path,
    request: &Request<'_>,
    cancel: &CancelToken,
) -> Result<Sizes> {
    /// Largest answer that is read into memory.
    const MAX_BYTES: u64 = 16 * 1024 * 1024;

    call(server, ssh, &request.to_program()?, cancel, |stream| {
        let mut text = Vec::new();
        stream
            .take(MAX_BYTES)
            .read_to_end(&mut text)
            .map_err(|e| Error::Incomplete(e.to_string()))?;
        serde_json::from_slice(&text)
            .map_err(|e| Error::Incomplete(format!("the list of sizes is not readable: {e}")))
    })
}

/// Runs a Python program on the server and passes what it sends to `receive`.
pub(super) fn call<T>(
    server: &Server,
    ssh: &Path,
    program: &str,
    cancel: &CancelToken,
    receive: impl FnOnce(&mut ChildStdout) -> Result<T>,
) -> Result<T> {
    // `-I` keeps Python from loading modules from the home folder.
    let mut command = command(server, ssh, &[], "python3 -I -");
    run(&mut command, server, ssh, program, cancel, receive)
}

/// Runs a [`command`] with `input` and passes what it sends to `receive`.
pub(super) fn run<T>(
    command: &mut Command,
    server: &Server,
    ssh: &Path,
    input: &str,
    cancel: &CancelToken,
    receive: impl FnOnce(&mut ChildStdout) -> Result<T>,
) -> Result<T> {
    let mut child = command
        .spawn()
        .map_err(|e| Error::io("cannot start", ssh, e))?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let connection = Connection(Mutex::new(child));
    let (Some(mut stdin), Some(mut stdout), Some(stderr)) = (stdin, stdout, stderr) else {
        return Err(Error::Source("ssh started without its pipes".into()));
    };

    thread::scope(|scope| {
        let messages = scope.spawn(move || last_lines(stderr));
        // No data may arrive for minutes, so stopping needs its own thread.
        // It ends when `running` is dropped.
        let (running, ended) = mpsc::channel::<()>();
        let connection = &connection;
        scope.spawn(move || {
            while ended.recv_timeout(POLL) == Err(RecvTimeoutError::Timeout) {
                if cancel.is_cancelled() {
                    connection.kill();
                }
            }
        });

        // If this fails, ssh has already ended and its exit code says why.
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);

        let result = receive(&mut stdout);
        drop(stdout);
        if matches!(result, Err(Error::Cancelled | Error::Io { .. })) {
            connection.kill(); // The fault is on this side.
        }
        let status = connection.wait();
        drop(running);
        let messages = messages.join().unwrap_or_default();

        match result {
            Err(error @ (Error::Cancelled | Error::Io { .. })) => Err(error),
            result => {
                let status = status?;
                cancel.check()?;
                if status.success() {
                    result
                } else {
                    Err(explain(server, status, &messages))
                }
            }
        }
    })
}

/// The `ssh` command line that runs `remote` on the server.
///
/// `ssh` uses the first value that it finds for an option, so `options` win over
/// the ones below.
pub(super) fn command(server: &Server, ssh: &Path, options: &[&str], remote: &str) -> Command {
    let mut command = Command::new(ssh);
    for option in options {
        command.args(["-o", option]);
    }
    command
        .arg("-T") // No terminal.
        // Fail instead of waiting for a password that nobody will type.
        .args(["-o", "BatchMode=yes"])
        // Never trust an unknown or changed server on the user's behalf.
        .args(["-o", "StrictHostKeyChecking=yes"])
        // Notice a dead connection within about a minute.
        .args(["-o", "ConnectTimeout=20"])
        .args(["-o", "ServerAliveInterval=15"])
        .args(["-o", "ServerAliveCountMax=4"])
        // Ignore conveniences from the user's configuration that a backup does
        // not need, or that would get in its way.
        .args(["-o", "ClearAllForwardings=yes"])
        .args(["-o", "ControlMaster=no"])
        .args(["-o", "ForwardAgent=no"])
        .args(["-o", "ForwardX11=no"])
        .args(["-o", "PermitLocalCommand=no"])
        .args(["-o", "RemoteCommand=none"])
        .args(["-o", "LogLevel=ERROR"]);
    if let Some(port) = server.port {
        command.arg("-p").arg(port.to_string());
    }
    if let Some(key_file) = &server.key_file {
        command.arg("-i").arg(key_file);
        command.args(["-o", "IdentitiesOnly=yes"]);
    }
    // After `--`, the address cannot be taken for an option.
    command
        .args(["--", &server.address, remote])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console(&mut command);
    command
}

/// Keeps a console window from flashing up on Windows.
pub(super) fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// A running `ssh`. It never outlives this value.
struct Connection(Mutex<Child>);

impl Connection {
    fn kill(&self) {
        // This fails only if ssh has already ended.
        let _ = self.0.lock().unwrap_or_else(PoisonError::into_inner).kill();
    }

    /// Waits for the end without holding the lock, so that `kill` stays possible.
    fn wait(&self) -> Result<ExitStatus> {
        loop {
            let status = self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .try_wait()
                .map_err(|e| Error::Source(format!("cannot wait for ssh: {e}")))?;
            if let Some(status) = status {
                return Ok(status);
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.kill();
        let _ = self.wait();
    }
}

/// Reads all messages, so that `ssh` is never blocked, and returns the last few.
fn last_lines(stderr: impl Read) -> String {
    const LINES: usize = 5;
    const LINE_BYTES: u64 = 500;

    let mut lines = VecDeque::new();
    let mut reader = BufReader::new(stderr);
    loop {
        let mut line = Vec::new();
        match reader
            .by_ref()
            .take(LINE_BYTES)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = printable(&String::from_utf8_lossy(&line));
        if !line.is_empty() {
            lines.push_back(line);
            if lines.len() > LINES {
                lines.pop_front();
            }
        }
    }
    Vec::from(lines).join("; ")
}

/// Turns an exit code and the messages before it into an error.
fn explain(server: &Server, status: ExitStatus, messages: &str) -> Error {
    let address = server.address.clone();
    let detail = if messages.is_empty() {
        format!("ssh ended with {status}")
    } else {
        messages.to_owned()
    };
    match status.code() {
        Some(SSH_FAILED | SSH_BROKEN) if messages.contains("Host key verification failed") => {
            let port = server.port.map(|port| format!("-p {port} "));
            Error::HostKey {
                command: format!("ssh {}{address}", port.unwrap_or_default()),
                // `ssh` shows a long warning then. This is from its last lines.
                changed: messages.contains("has changed"),
                server: address,
            }
        }
        Some(SSH_FAILED | SSH_BROKEN) if messages.contains("Permission denied") => {
            Error::SignIn { server: address }
        }
        // The `ssh` of Windows says nothing if the server refuses the connection.
        Some(SSH_FAILED | SSH_BROKEN) => Error::Unreachable {
            server: address,
            detail: if messages.is_empty() {
                "it did not answer, or refused the connection".into()
            } else {
                detail
            },
        },
        Some(NOT_FOUND) => Error::Source(format!("Python 3 is not installed on {address}")),
        Some(TEMPORARY) => Error::Incomplete(detail),
        _ => Error::Source(detail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        Server {
            id: "home".parse().unwrap(),
            address: "me@example.com".into(),
            port: Some(2222),
            key_file: None,
        }
    }

    #[test]
    fn nothing_from_the_settings_can_become_code() {
        let request = Request {
            version: 1,
            action: Action::Backup,
            folder: "/data\"\nimport os  # '''",
            exclude: &[],
            sqlite_snapshots: true,
            before: Some("dump \"$DB\""),
        };
        let program = request.to_program().unwrap();
        let first = program.lines().next().unwrap();
        assert_eq!(program.lines().nth(1), AGENT.lines().next());
        let quoted = first
            .strip_prefix("REQUEST = \"")
            .and_then(|rest| rest.strip_suffix('"'))
            .unwrap();
        assert!(BASE64_STANDARD.decode(quoted).is_ok());
    }

    #[test]
    fn the_command_line_does_not_reveal_the_folder() {
        let command = command(&server(), Path::new("ssh"), &["A=b"], "python3 -I -");
        let arguments: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(
            arguments[arguments.len() - 3..],
            ["--", "me@example.com", "python3 -I -"]
        );
        assert_eq!(arguments[..2], ["-o", "A=b"]);
        assert!(arguments.windows(2).any(|pair| pair == ["-p", "2222"]));
    }

    /// The status of a program that ended with `code`.
    fn exited(code: i32) -> ExitStatus {
        #[cfg(unix)]
        return std::os::unix::process::ExitStatusExt::from_raw((code & 0xff) << 8);
        #[cfg(windows)]
        return std::os::windows::process::ExitStatusExt::from_raw(code.cast_unsigned());
    }

    #[test]
    fn only_trouble_with_the_connection_is_tried_again() {
        for (code, messages, temporary) in [
            (255, "", true),
            (-1, "Connection to example.com closed by remote host.", true),
            (75, "a.txt became shorter while it was read", true),
            (255, "me@example.com: Permission denied (publickey).", false),
            (255, "Host key verification failed.", false),
            (127, "python3: not found", false),
            (1, "there is no folder /data", false),
        ] {
            let error = explain(&server(), exited(code), messages);
            assert_eq!(error.is_temporary(), temporary, "{code}: {error}");
        }
    }

    #[test]
    fn a_changed_identity_is_not_taken_for_a_new_one() {
        let failed = |messages| match explain(&server(), exited(255), messages) {
            Error::HostKey { changed, .. } => changed,
            other => panic!("{other}"),
        };
        assert!(!failed(
            "No ED25519 host key is known for example.com and you have requested strict \
             checking.; Host key verification failed."
        ));
        assert!(failed(
            "Host key for example.com has changed and you have requested strict checking.; \
             Host key verification failed."
        ));
    }

    #[test]
    fn only_the_end_of_long_messages_is_kept_and_it_is_plain_text() {
        let mut text = "noise\n".repeat(10_000);
        text.push_str("\u{1b}[31mthe reason\u{7}\r\n");
        let lines = last_lines(text.as_bytes());
        assert!(lines.ends_with("the reason"), "{lines}");
        assert!(lines.len() < 100 && !lines.contains(char::is_control));
    }

    #[test]
    fn both_halves_agree_on_the_shared_values() {
        for line in [
            format!("VERSION = {}\n", crate::report::REPORT_VERSION),
            format!("REPORT_NAME = \"{}\"\n", crate::report::REPORT_NAME),
            format!("MAX_LISTED = {}\n", crate::report::MAX_LISTED),
            format!("TEMPORARY = {TEMPORARY}\n"),
        ] {
            assert!(AGENT.contains(&line), "agent.py has no {line:?}");
        }
    }
}
