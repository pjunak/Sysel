//! A made-up Google in memory, and the tests that run against it.
//!
//! It knows only what Sysel uses, and can fail on purpose. To try the whole app with
//! it, see `docs/ARCHITECTURE.md`.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use std::{fs, thread};

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sysel_core::archive::{self, Backup};
use sysel_core::config::{GoogleDrive, Job};
use sysel_core::crypto::RecoveryKey;
use sysel_core::secrecy::SecretString;
use sysel_core::{CancelToken, Config, Retention, Run};

use super::account::{Permission, Registration, Vault};
use super::{Addresses, Error, Google, Restoring};
use crate::app::status::Step;

/// What goes wrong next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// The connection breaks after this much of a part has arrived.
    BreakUpload(usize),
    /// The connection breaks after this much of a download.
    BreakDownload(usize),
    /// Every request is answered with this.
    Status(u16),
    /// A file arrives with a wrong byte.
    Damage,
    /// The checksum is not known at first.
    SlowChecksum,
    /// An upload is forgotten.
    ForgetUpload,
    /// There is no space left.
    Full,
}

#[derive(Default)]
struct World {
    files: BTreeMap<String, Stored>,
    uploads: BTreeMap<String, Stored>,
    faults: VecDeque<Fault>,
    challenge: String,
    /// The tokens that are good.
    access: Vec<String>,
    refresh: Vec<String>,
    /// All numbers given out so far.
    number: u32,
    /// Bytes that arrived in all uploads.
    received: usize,
}

#[derive(Clone, Default)]
struct Stored {
    about: Value,
    data: Vec<u8>,
    size: usize,
    hides_checksum: bool,
}

impl Stored {
    fn describe(&mut self, id: &str) -> Value {
        let mut about = self.about.clone();
        about["id"] = id.into();
        about["size"] = self.data.len().to_string().into();
        if !std::mem::take(&mut self.hides_checksum) {
            about["sha256Checksum"] = hex::encode(Sha256::digest(&self.data)).into();
        }
        about
    }
}

#[derive(Clone)]
struct Fake {
    world: Arc<Mutex<World>>,
    base: String,
}

struct Request {
    method: String,
    address: Url,
    headers: BTreeMap<String, String>,
    length: usize,
}

impl Request {
    fn value(&self, name: &str) -> String {
        let mut pairs = self.address.query_pairs();
        pairs
            .find(|(key, _)| key == name)
            .map_or(String::new(), |(_, value)| value.into_owned())
    }

    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }
}

struct Answer {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
    /// Sends only this much and then breaks the connection.
    cut: Option<usize>,
}

impl Answer {
    fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            cut: None,
        }
    }

    fn json(value: &Value) -> Self {
        Self::new(200, value.to_string())
    }

    fn refusal(status: u16, reason: &str) -> Self {
        let error = json!({ "message": reason, "errors": [{ "reason": reason }] });
        Self::new(status, json!({ "error": error }).to_string())
    }

    fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        self.headers.push((name, value.to_string()));
        self
    }
}

impl Fake {
    fn start(port: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fake = Self {
            world: Arc::default(),
            base,
        };
        let server = fake.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let server = server.clone();
                thread::spawn(move || server.serve(stream.unwrap()));
            }
        });
        fake
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    fn fail(&self, faults: impl IntoIterator<Item = Fault>) {
        self.world().faults.extend(faults);
    }

    /// Names of all files, without the folder.
    fn names(&self) -> Vec<String> {
        let world = self.world();
        let files = world.files.values().filter(|file| file.size > 0);
        let mut names: Vec<_> = files
            .map(|file| file.about["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    fn archives(&self) -> Vec<String> {
        let mut names = self.names();
        names.retain(|name| archive::read_name(name).is_some());
        names
    }

    fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut input = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        input.read_line(&mut line).ok()?;
        let mut words = line.split_whitespace();
        let (method, path) = (words.next()?.to_owned(), words.next()?.to_owned());
        let mut headers = BTreeMap::new();
        loop {
            let mut line = String::new();
            input.read_line(&mut line).ok()?;
            let Some((name, value)) = line.trim().split_once(": ") else {
                break;
            };
            headers.insert(name.to_lowercase(), value.to_owned());
        }
        let length = headers.get("content-length").and_then(|n| n.parse().ok());
        let request = Request {
            method,
            address: Url::parse(&self.base).unwrap().join(&path).ok()?,
            headers,
            length: length.unwrap_or(0),
        };
        let answer = self.answer(&request, &mut input)?;
        let mut output = stream;
        write!(
            output,
            "HTTP/1.1 {} X\r\nConnection: close\r\nContent-Length: {}\r\n",
            answer.status,
            answer.body.len()
        )
        .ok()?;
        for (name, value) in &answer.headers {
            write!(output, "{name}: {value}\r\n").ok()?;
        }
        output.write_all(b"\r\n").ok()?;
        let end = answer.cut.unwrap_or(answer.body.len());
        output.write_all(answer.body.get(..end)?).ok()
    }

    /// `None` breaks the connection.
    fn answer(&self, request: &Request, input: &mut dyn Read) -> Option<Answer> {
        let path = request.address.path().to_owned();
        let parts: Vec<&str> = path.split('/').skip(1).collect();
        // The contents of a file arrive slowly, so they come before the lock.
        if let ("PUT", ["upload", "files", id]) = (request.method.as_str(), &parts[..]) {
            return self.receive(request, id, input);
        }
        let mut body = vec![0; request.length];
        input.read_exact(&mut body).ok()?;

        let mut world = self.world();
        if let Some(Fault::Status(status)) = world.faults.front().copied() {
            world.faults.pop_front();
            return Some(Answer::refusal(status, "made up"));
        }
        match (request.method.as_str(), &parts[..]) {
            ("GET", ["sign-in"]) => {
                world.challenge = request.value("code_challenge");
                let mut back = Url::parse(&request.value("redirect_uri")).unwrap();
                back.query_pairs_mut()
                    .append_pair("state", &request.value("state"))
                    .append_pair("code", "4/good");
                return Some(Answer::new(302, "").with("Location", back));
            }
            ("POST", ["token"]) => return Some(world.hand_out(&body)),
            ("POST", ["revoke"]) => {
                world.refresh.clear();
                world.access.clear();
                return Some(Answer::new(200, "{}"));
            }
            _ => {}
        }
        let token = request.header("authorization").strip_prefix("Bearer ");
        if !token.is_some_and(|token| world.access.iter().any(|good| good == token)) {
            return Some(Answer::refusal(401, "authError"));
        }
        let about = || serde_json::from_slice::<Value>(&body).unwrap();
        Some(match (request.method.as_str(), &parts[..]) {
            ("GET", ["drive", "about"]) => Answer::json(&json!({
                "user": { "emailAddress": "me@example.com" },
                "storageQuota": { "limit": "15000000000", "usage": "4200000000" },
            })),
            ("GET", ["drive", "files"]) => world.list(&request.value("pageToken")),
            ("POST", ["drive", "files"]) => {
                let id = world.next("folder");
                let mut folder = Stored {
                    about: about(),
                    ..Stored::default()
                };
                let answer = Answer::json(&folder.describe(&id));
                world.files.insert(id, folder);
                answer
            }
            ("POST", ["upload", "files"]) => {
                if world.faults.front() == Some(&Fault::Full) {
                    world.faults.pop_front();
                    return Some(Answer::refusal(403, "storageQuotaExceeded"));
                }
                let id = world.next("upload");
                let upload = Stored {
                    about: about(),
                    size: request.header("x-upload-content-length").parse().unwrap(),
                    ..Stored::default()
                };
                world.uploads.insert(id.clone(), upload);
                let address = format!("{}/upload/files/{id}", self.base);
                Answer::new(200, "").with("Location", address)
            }
            (method, ["drive", "files", id]) => world.one(method, id, request, &about),
            _ => Answer::refusal(404, "notFound"),
        })
    }

    /// Takes a part of a file.
    fn receive(&self, request: &Request, id: &str, input: &mut dyn Read) -> Option<Answer> {
        // Faults are about backups, not about the small files next to them.
        let is_archive = self.world().uploads.get(id)?.about["appProperties"]["kind"] == "archive";
        let fault = if is_archive && request.length > 0 {
            self.world().faults.pop_front()
        } else {
            None
        };
        let length = match fault {
            Some(Fault::BreakUpload(bytes)) => bytes.min(request.length),
            _ => request.length,
        };
        let mut data = vec![0; length];
        input.read_exact(&mut data).ok()?;

        let mut world = self.world();
        if fault == Some(Fault::ForgetUpload) {
            world.uploads.remove(id);
        }
        world.received += length;
        let Some(upload) = world.uploads.get_mut(id) else {
            return Some(Answer::refusal(404, "notFound"));
        };
        if request.length > 0 {
            let range = request.header("content-range").strip_prefix("bytes ")?;
            let from: usize = range.split('-').next()?.parse().ok()?;
            assert_eq!(from, upload.data.len(), "a part is missing or came twice");
        }
        upload.data.extend(data);
        match fault {
            Some(Fault::BreakUpload(_)) => return None,
            Some(Fault::Damage) => upload.data[0] ^= 1,
            _ => {}
        }
        if upload.data.len() < upload.size {
            let answer = Answer::new(308, "");
            return Some(match upload.data.len() {
                0 => answer,
                bytes => answer.with("Range", format!("bytes=0-{}", bytes - 1)),
            });
        }
        let mut file = world.uploads.get(id)?.clone();
        file.hides_checksum = fault == Some(Fault::SlowChecksum);
        let answer = Answer::json(&file.describe(id));
        file.hides_checksum = fault == Some(Fault::SlowChecksum);
        world.files.insert(id.to_owned(), file);
        Some(answer)
    }
}

impl World {
    fn next(&mut self, what: &str) -> String {
        self.number += 1;
        format!("{what}-{}", self.number)
    }

    fn hand_out(&mut self, body: &[u8]) -> Answer {
        let form = format!("http://form/?{}", String::from_utf8_lossy(body));
        let form: BTreeMap<String, String> = Url::parse(&form)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(form["client_secret"], "not secret");
        let good = match form["grant_type"].as_str() {
            "authorization_code" => {
                let verifier = Sha256::digest(&form["code_verifier"]);
                form["code"] == "4/good"
                    && BASE64_URL_SAFE_NO_PAD.encode(verifier) == self.challenge
            }
            _ => self.refresh.contains(&form["refresh_token"]),
        };
        if !good {
            return Answer::new(400, r#"{"error":"invalid_grant"}"#);
        }
        let (access, refresh) = (self.next("access"), self.next("refresh"));
        self.access.push(access.clone());
        self.refresh.push(refresh.clone());
        Answer::json(&json!({
            "access_token": access,
            "expires_in": 3599,
            "refresh_token": refresh,
            "scope": "https://www.googleapis.com/auth/drive.file",
        }))
    }

    /// Only two files fit on a page.
    fn list(&mut self, from: &str) -> Answer {
        let from: usize = from.parse().unwrap_or(0);
        let page = self.files.iter_mut().skip(from).take(2);
        let files: Vec<Value> = page.map(|(id, file)| file.describe(id)).collect();
        let mut answer = json!({ "files": files });
        if from + 2 < self.files.len() {
            answer["nextPageToken"] = (from + 2).to_string().into();
        }
        Answer::json(&answer)
    }

    fn one(
        &mut self,
        method: &str,
        id: &str,
        request: &Request,
        change: &dyn Fn() -> Value,
    ) -> Answer {
        let Some(file) = self.files.get_mut(id) else {
            return Answer::refusal(404, "notFound");
        };
        match method {
            "GET" if request.value("alt") == "media" => {
                let range = request.header("range").strip_prefix("bytes=").unwrap();
                let (from, to) = range.split_once('-').unwrap();
                let (from, to): (usize, usize) = (from.parse().unwrap(), to.parse().unwrap());
                let mut answer = Answer::new(206, &file.data[from..=to]);
                if let Some(Fault::BreakDownload(bytes)) = self.faults.front() {
                    answer.cut = Some(*bytes.min(&answer.body.len()));
                    self.faults.pop_front();
                }
                answer
            }
            "GET" => Answer::json(&file.describe(id)),
            "PATCH" => {
                for (name, value) in change()["appProperties"].as_object().unwrap() {
                    file.about["appProperties"][name] = value.clone();
                }
                Answer::json(&file.describe(id))
            }
            "DELETE" => {
                self.files.remove(id);
                Answer::new(204, "")
            }
            _ => Answer::refusal(400, "badRequest"),
        }
    }
}

/// Keeps the permission in memory. The real one is never touched by tests.
#[derive(Default)]
struct Pocket(Mutex<Option<Permission>>);

impl Vault for Pocket {
    fn load(&self) -> keyring_core::Result<Option<Permission>> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn save(&self, permission: &Permission) -> keyring_core::Result<()> {
        *self.0.lock().unwrap() = Some(permission.clone());
        Ok(())
    }

    fn clear(&self) -> keyring_core::Result<()> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

const PASSWORD: &str = "four random words here";

/// A computer with one backup, signed in to a made-up Google.
struct Fixture {
    folder: tempfile::TempDir,
    fake: Fake,
    google: Google,
    config: Config,
}

fn connect(fake: &Fake, folder: &Path) -> Google {
    let registration = Registration {
        id: "sysel".into(),
        secret: "not secret".into(),
    };
    Google::at(
        Addresses::made_up(&fake.base),
        Some(registration),
        Box::new(Pocket::default()),
        folder.join("upload.json"),
        Duration::from_millis(1),
    )
    .unwrap()
}

/// Does what the user and the browser do.
fn sign_in(google: &Google) -> Result<(), Error> {
    let open = |address: &str| {
        let address = address.to_owned();
        thread::spawn(move || reqwest::blocking::get(address).unwrap().text().unwrap());
    };
    google.sign_in(open, &CancelToken::new())
}

impl Fixture {
    fn new(mode: GoogleDrive) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name).display().to_string();
        fs::create_dir(folder.path().join("files")).unwrap();
        fs::write(folder.path().join("files/a.txt"), "hello").unwrap();
        // Random, so that it stays large: it needs several parts.
        let mut big = vec![0; 20_000_000];
        getrandom::fill(&mut big).unwrap();
        fs::write(folder.path().join("files/big"), big).unwrap();

        let key = RecoveryKey::generate();
        let locked = key.lock(&SecretString::from(PASSWORD.to_owned())).unwrap();
        let text = format!(
            "version = 1\npublic_key = \"{}\"\nlocked_key = '''\n{}'''\n\
             [[jobs]]\nid = \"docs\"\nname = \"Documents\"\ndestination = '{}'\n\
             source = {{ kind = \"local\", folder = '{}' }}\n",
            key.public_key(),
            locked.as_str(),
            path("backups"),
            path("files"),
        );
        let mut config = Config::from_toml(&text).unwrap();
        config.jobs[0].google_drive = Some(mode);

        let fake = Fake::start(0);
        let google = connect(&fake, folder.path());
        sign_in(&google).unwrap();
        Self {
            folder,
            fake,
            google,
            config,
        }
    }

    fn job(&self) -> &Job {
        &self.config.jobs[0]
    }

    fn back_up(&self, time: &str) -> Backup {
        let run = Run {
            config: &self.config,
            job: self.job(),
            ssh: Path::new("ssh"),
            cancel: &CancelToken::new(),
        };
        let started = format!("{time}T19:00:00Z").parse().unwrap();
        run.backup(started, &mut |_| {}).unwrap().backup
    }

    fn send(&self) -> Result<Vec<Step>, Error> {
        let mut steps = Vec::new();
        let cancel = CancelToken::new();
        let sent = self
            .google
            .send(&self.config, self.job(), &cancel, &mut |step| {
                steps.push(step)
            })?;
        assert!(sent.cleanup_error.is_none(), "{sent:?}");
        Ok(steps)
    }

    fn here(&self) -> usize {
        let job = self.job();
        archive::list(&job.destination, &job.id)
            .unwrap()
            .backups
            .len()
    }

    /// Gets the only backup back, on a computer that knows nothing but the password.
    fn restore(&self, password: &str) -> Result<String, Error> {
        let target = tempfile::tempdir().unwrap();
        let copies = self.google.copies(&Config::default()).unwrap();
        let what = Restoring {
            id: &copies[0].id,
            password: &SecretString::from(password.to_owned()),
            locked: None,
            folder: target.path(),
        };
        let result = self
            .google
            .restore(&what, &CancelToken::new(), &mut |_| {})
            .map(|(folder, restored)| {
                assert_eq!(restored.files, 2);
                let same = |name: &str| {
                    let original = fs::read(self.folder.path().join("files").join(name));
                    fs::read(folder.join(name)).unwrap() == original.unwrap()
                };
                assert!(same("a.txt") && same("big"));
                folder.file_name().unwrap().to_string_lossy().into_owned()
            });
        let left = fs::read_dir(target.path()).unwrap().count();
        assert_eq!(left, usize::from(result.is_ok()), "the download is left");
        result
    }
}

#[test]
fn signing_in_and_out() {
    let fake = Fake::start(0);
    let folder = tempfile::tempdir().unwrap();
    let google = connect(&fake, folder.path());
    assert_eq!(google.account().unwrap(), None);
    assert!(matches!(google.space(), Err(Error::SignedOut)));

    sign_in(&google).unwrap();
    assert_eq!(google.account().unwrap().unwrap(), "me@example.com");
    assert_eq!(google.space().unwrap().total, Some(15_000_000_000));

    // A token that has ended is replaced without anyone noticing.
    fake.world().access.clear();
    google.space().unwrap();
    // A permission that was taken back is not.
    fake.world().access.clear();
    fake.world().refresh.clear();
    assert!(matches!(google.space(), Err(Error::Expired)));

    google.sign_out().unwrap();
    assert!(matches!(google.space(), Err(Error::SignedOut)));
}

#[test]
fn a_backup_gets_there_and_back() {
    let fixture = Fixture::new(GoogleDrive::Copy);
    let backup = fixture.back_up("2026-12-29");
    let steps = fixture.send().unwrap();
    let total = backup.manifest.size;
    let last = Step::Uploading {
        bytes: total,
        total,
    };
    assert_eq!(steps.last(), Some(&last));
    let names = fixture.fake.names();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names[2].starts_with("sysel-key-"), "{names:?}");
    assert_eq!(fixture.here(), 1);

    // It is not sent twice.
    let received = fixture.fake.world().received;
    assert!(received as u64 > total);
    fixture.send().unwrap();
    assert_eq!(fixture.fake.world().received, received);

    assert!(fixture.restore("a wrong password").is_err());
    assert_eq!(fixture.restore(PASSWORD).unwrap(), "docs_20261229T190000Z");
}

#[test]
fn an_interrupted_transfer_goes_on_where_it_stopped() {
    let fixture = Fixture::new(GoogleDrive::Copy);
    let backup = fixture.back_up("2026-12-29");
    fixture.send().unwrap();
    let small = fixture.fake.world().received as u64 - backup.manifest.size;
    fixture.fake.world().files.clear();
    fixture.fake.world().received = 0;
    fixture
        .fake
        .fail([Fault::BreakUpload(3_000_000), Fault::BreakUpload(1_000_000)]);
    fixture.send().unwrap();
    let received = fixture.fake.world().received as u64;
    assert_eq!(received, small + backup.manifest.size);

    fixture.fake.fail([
        Fault::BreakDownload(10),
        Fault::BreakDownload(500_000),
        Fault::BreakDownload(2_000_000),
    ]);
    fixture.restore(PASSWORD).unwrap();
}

#[test]
fn an_upload_goes_on_after_a_restart_of_the_app() {
    let fixture = Fixture::new(GoogleDrive::Copy);
    let backup = fixture.back_up("2026-12-29");
    let cancel = CancelToken::new();
    let result = fixture
        .google
        .send(&fixture.config, fixture.job(), &cancel, &mut |step| {
            if matches!(step, Step::Uploading { bytes, .. } if bytes > 0) {
                cancel.cancel();
            }
        });
    assert!(result.unwrap_err().is_stop());
    assert_eq!(fixture.fake.archives().len(), 0);
    let before = fixture.fake.world().received as u64;
    assert!(before > 8_000_000);

    let restarted = connect(&fixture.fake, fixture.folder.path());
    sign_in(&restarted).unwrap();
    restarted
        .send(
            &fixture.config,
            fixture.job(),
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(fixture.fake.archives().len(), 1);
    let received = fixture.fake.world().received as u64;
    assert!(received < backup.manifest.size + 10_000, "{received}");
}

#[test]
fn trouble_at_google_is_survived() {
    let fixture = Fixture::new(GoogleDrive::Copy);
    fixture.back_up("2026-12-29");
    fixture.fake.fail([
        Fault::Status(503),
        Fault::Status(429),
        Fault::ForgetUpload,
        Fault::SlowChecksum,
    ]);
    fixture.send().unwrap();
    assert_eq!(fixture.fake.archives().len(), 1);
    assert!(fixture.fake.world().faults.is_empty());
}

#[test]
fn a_damaged_upload_is_deleted_and_older_copies_stay() {
    let fixture = Fixture::new(GoogleDrive::Only);
    fixture.back_up("2026-12-28");
    fixture.send().unwrap();
    let before = fixture.fake.archives();
    fixture.back_up("2026-12-29");
    fixture.fake.fail([Fault::Damage]);
    let error = fixture.send().unwrap_err();
    assert!(matches!(error, Error::Damaged) && error.is_temporary());
    assert_eq!(fixture.fake.archives(), before);
    assert_eq!(fixture.here(), 1, "the only good copy stays in the folder");
    fixture.send().unwrap();
    assert_eq!(fixture.fake.archives().len(), 2);
}

#[test]
fn a_full_drive_is_explained_and_nothing_is_deleted() {
    let mut fixture = Fixture::new(GoogleDrive::Copy);
    fixture.config.retention = Retention {
        daily: 1,
        weekly: 0,
        monthly: 0,
    };
    fixture.back_up("2026-12-28");
    fixture.send().unwrap();
    fixture.back_up("2026-12-29");
    fixture.fake.fail([Fault::Full]);
    let error = fixture.send().unwrap_err();
    assert!(matches!(error, Error::Full) && !error.is_temporary());
    assert_eq!(
        fixture.fake.archives(),
        ["docs_20261228T190000Z.tar.zst.age"]
    );
}

#[test]
fn old_copies_go_by_the_rules_but_not_pinned_or_foreign_ones() {
    let mut fixture = Fixture::new(GoogleDrive::Only);
    fixture.config.retention = Retention {
        daily: 2,
        weekly: 0,
        monthly: 0,
    };
    let foreign = "docs_20200101T000000Z.tar.zst.age";
    fixture.fake.world().files.insert(
        "foreign".into(),
        Stored {
            about: json!({ "name": foreign, "appProperties": { "kind": "archive", "key": "x" } }),
            data: vec![1],
            size: 1,
            hides_checksum: false,
        },
    );
    fixture.back_up("2026-12-26");
    fixture.send().unwrap();
    assert_eq!(fixture.here(), 0, "it is kept nowhere but on the Drive");
    let copies = fixture.google.copies(&fixture.config).unwrap();
    assert!(copies[0].own && !copies[1].own, "{copies:?}");
    fixture.google.set_pinned(&copies[0].id, true).unwrap();

    // Two days without a connection: both wait, and both get there.
    fixture.back_up("2026-12-27");
    fixture.back_up("2026-12-28");
    fixture.send().unwrap();
    fixture.back_up("2026-12-29");
    fixture.send().unwrap();
    let day = |day: u32| format!("docs_202612{day}T190000Z.tar.zst.age");
    assert_eq!(
        fixture.fake.archives(),
        [foreign.to_owned(), day(26), day(28), day(29)]
    );
    // A manifest for each, the key and the foreign one.
    assert_eq!(fixture.fake.names().len(), 8);
}

#[test]
fn a_new_password_replaces_the_key_on_the_drive() {
    let mut fixture = Fixture::new(GoogleDrive::Copy);
    fixture.back_up("2026-12-29");
    fixture.send().unwrap();
    let old = SecretString::from(PASSWORD.to_owned());
    let key = fixture.config.locked_key.as_ref().unwrap();
    let key = key.unlock(&old).unwrap();
    let new = "another four random words";
    fixture.config.locked_key = Some(key.lock(&SecretString::from(new.to_owned())).unwrap());
    fixture.send().unwrap();
    assert_eq!(fixture.fake.names().len(), 3);
    assert!(fixture.restore(PASSWORD).is_err());
    fixture.restore(new).unwrap();
}

/// Not a test: it serves until it is stopped, to try the app with it.
#[test]
#[ignore = "runs for ever"]
fn serve() {
    let fake = Fake::start(8123);
    eprintln!("Set SYSEL_MADE_UP_GOOGLE to {}", fake.base);
    loop {
        thread::park();
    }
}
