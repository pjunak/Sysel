//! Single files on Google Drive: list, send, fetch, delete.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::{Body, Client, RequestBuilder, Response};
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, LOCATION, RANGE};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sysel_core::{CancelToken, replace_file};

use super::account::unreachable;
use super::{Error, Google, Result, check};

/// Tries in a row without any progress.
const TRIES: u32 = 5;

/// Google takes multiples of 256 KiB. After a broken connection, at most this much
/// is sent again.
const CHUNK: u64 = 8 * 1024 * 1024;

/// So a connection of 30 kB a second is just fast enough.
const CHUNK_PATIENCE: Duration = Duration::from_secs(280);

const FIELDS: &str = "id,name,size,sha256Checksum,appProperties";
const FOLDER: &str = "application/vnd.google-apps.folder";

/// What a file is for. Only Sysel sees these notes on Google Drive.
pub type Notes = BTreeMap<String, String>;

/// A file or folder as Google describes it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    /// Google sends numbers of this size as text.
    size: String,
    /// Missing for a short time after the upload.
    #[serde(rename = "sha256Checksum")]
    pub sha256: Option<String>,
    #[serde(rename = "appProperties")]
    pub notes: Notes,
}

impl Item {
    pub fn size(&self) -> u64 {
        self.size.parse().unwrap_or(0)
    }

    pub fn note(&self, name: &str) -> &str {
        self.notes.get(name).map_or("", String::as_str)
    }
}

/// How much there is and how much is used.
#[derive(Clone, Debug, Serialize)]
pub struct Space {
    pub account: String,
    pub used: u64,
    /// Missing if the account has no limit.
    pub total: Option<u64>,
}

/// A file to send.
pub struct Upload<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    pub size: u64,
    pub sha256: &'a str,
    pub folder: &'a str,
    pub notes: Notes,
}

/// An upload that was interrupted.
#[derive(Serialize, Deserialize)]
struct Unfinished {
    sha256: String,
    folder: String,
    /// Where the rest has to go. Google keeps it for a week.
    address: String,
}

/// Google's answer to a part of a file.
enum Part {
    Complete(Item),
    /// Everything before this has arrived.
    UpTo(u64),
    /// Google has forgotten the upload.
    Gone,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Failure {
    error: FailureDetails,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FailureDetails {
    message: String,
    errors: Vec<Reason>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Reason {
    reason: String,
}

impl Google {
    /// Everything that Sysel has on the Drive, apart from the trash.
    pub(super) fn items(&self) -> Result<Vec<Item>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            files: Vec<Item>,
            next_page_token: Option<String>,
        }
        let address = format!("{}/files", self.0.addresses.api);
        let fields = format!("nextPageToken,files({FIELDS})");
        let mut items = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let page: Page = self.ask(|client| {
                let request = client.get(&address).query(&[
                    ("q", "trashed = false"),
                    ("fields", &fields),
                    ("pageSize", "1000"),
                ]);
                match &next {
                    Some(next) => request.query(&[("pageToken", next)]),
                    None => request,
                }
            })?;
            items.extend(page.files);
            next = page.next_page_token;
            if next.is_none() {
                return Ok(items);
            }
        }
    }

    pub(super) fn item(&self, id: &str) -> Result<Item> {
        let address = self.file(id);
        self.ask(|client| client.get(&address).query(&[("fields", FIELDS)]))
    }

    /// The account and its space.
    pub fn space(&self) -> Result<Space> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct About {
            user: User,
            storage_quota: Quota,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct User {
            email_address: String,
        }
        #[derive(Deserialize)]
        struct Quota {
            limit: Option<String>,
            #[serde(default)]
            usage: String,
        }
        let address = format!("{}/about", self.0.addresses.api);
        let fields = "user(emailAddress),storageQuota(limit,usage)";
        let about: About = self.ask(|client| client.get(&address).query(&[("fields", fields)]))?;
        Ok(Space {
            account: about.user.email_address,
            used: about.storage_quota.usage.parse().unwrap_or(0),
            total: about
                .storage_quota
                .limit
                .and_then(|limit| limit.parse().ok()),
        })
    }

    pub(super) fn create_folder(&self, name: &str, notes: &Notes) -> Result<Item> {
        let address = format!("{}/files", self.0.addresses.api);
        let folder = json!({ "name": name, "mimeType": FOLDER, "appProperties": notes });
        self.ask(|client| {
            let request = client.post(&address).query(&[("fields", FIELDS)]);
            request.json(&folder)
        })
    }

    pub(super) fn set_notes(&self, id: &str, notes: &Notes) -> Result<()> {
        let address = self.file(id);
        let change = json!({ "appProperties": notes });
        self.call(|client| client.patch(&address).json(&change))
            .map(drop)
    }

    /// Deletes a file for good, without the trash, where it would still take space.
    pub(super) fn delete(&self, id: &str) -> Result<()> {
        let address = self.file(id);
        match self.call(|client| client.delete(&address)) {
            Ok(_) | Err(Error::Missing) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn file(&self, id: &str) -> String {
        format!("{}/files/{id}", self.0.addresses.api)
    }

    /// Sends a file. If that was interrupted before, it goes on from there.
    ///
    /// The result is what Google says about the file. Comparing it is up to the
    /// caller.
    pub(super) fn upload(
        &self,
        upload: &Upload<'_>,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(u64),
    ) -> Result<Item> {
        let mut address = self.unfinished(upload);
        // Nobody knows yet how much of it has arrived.
        let mut arrived = None;
        let mut most = 0;
        let (mut failures, mut restarts) = (0, 0);
        loop {
            check(cancel)?;
            let to = match &address {
                Some(address) => address,
                None => {
                    arrived = Some(0);
                    address.insert(self.begin(upload)?)
                }
            };
            let answer = match arrived {
                Some(from) if from < upload.size => self.send_part(to, upload, from, cancel),
                _ => self.ask_for_part(to, upload.size),
            };
            // Stopping breaks the connection, which looks like any other failure.
            check(cancel)?;
            match answer {
                Ok(Part::Complete(item)) => {
                    progress(upload.size);
                    let _ = std::fs::remove_file(&self.0.unfinished);
                    return Ok(item);
                }
                Ok(Part::UpTo(bytes)) => {
                    if bytes > most {
                        (most, failures) = (bytes, 0);
                    } else if arrived.is_some() {
                        failures += 1;
                    }
                    if failures > TRIES {
                        return Err(Error::Unreachable("it accepts no more data".into()));
                    }
                    arrived = Some(bytes);
                    progress(bytes);
                }
                Ok(Part::Gone) => {
                    restarts += 1;
                    if restarts > 2 {
                        return Err(Error::Unreachable("it lost the upload".into()));
                    }
                    address = None;
                }
                Err(error @ Error::Unreachable(_)) => {
                    failures += 1;
                    if failures > TRIES {
                        return Err(error);
                    }
                    self.wait(failures - 1, cancel)?;
                    arrived = None;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Where an interrupted upload of the same file to the same place can go on.
    fn unfinished(&self, upload: &Upload<'_>) -> Option<String> {
        let text = std::fs::read(&self.0.unfinished).ok()?;
        let old: Unfinished = serde_json::from_slice(&text).ok()?;
        let same = old.sha256 == upload.sha256 && old.folder == upload.folder;
        // Nothing but Google gets a backup, whatever the file says.
        let trusted = old.address.starts_with(&self.0.addresses.upload);
        (same && trusted).then_some(old.address)
    }

    /// Announces a file. Returns the address for its contents.
    fn begin(&self, upload: &Upload<'_>) -> Result<String> {
        let address = format!("{}/files", self.0.addresses.upload);
        let about = json!({
            "name": upload.name,
            "parents": [upload.folder],
            "appProperties": upload.notes,
        });
        let answer = self.call(|client| {
            client
                .post(&address)
                .query(&[("uploadType", "resumable"), ("fields", FIELDS)])
                .header("X-Upload-Content-Type", "application/octet-stream")
                .header("X-Upload-Content-Length", upload.size)
                .json(&about)
        })?;
        let address = answer
            .headers()
            .get(LOCATION)
            .and_then(|address| address.to_str().ok())
            .ok_or_else(|| Error::Unreachable("it did not say where to send the file".into()))?
            .to_owned();
        let note = Unfinished {
            sha256: upload.sha256.into(),
            folder: upload.folder.into(),
            address,
        };
        let text = serde_json::to_vec(&note).unwrap_or_default();
        replace_file(&self.0.unfinished, &text)?;
        Ok(note.address)
    }

    fn send_part(
        &self,
        address: &str,
        upload: &Upload<'_>,
        from: u64,
        cancel: &CancelToken,
    ) -> Result<Part> {
        let failed = |source: io::Error| sysel_core::Error::Io {
            action: format!("cannot read {}", upload.path.display()),
            source,
        };
        let mut file = File::open(upload.path).map_err(failed)?;
        file.seek(SeekFrom::Start(from)).map_err(failed)?;
        let length = CHUNK.min(upload.size.saturating_sub(from));
        let part = Stoppable {
            inner: file.take(length),
            cancel: cancel.clone(),
        };
        let range = format!("bytes {from}-{}/{}", from + length - 1, upload.size);
        let request = self.0.client.put(address).timeout(CHUNK_PATIENCE);
        let answer = request
            .header(CONTENT_RANGE, range)
            .body(Body::sized(part, length))
            .send();
        read_part(answer)
    }

    /// Asks how much of a file has arrived.
    fn ask_for_part(&self, address: &str, size: u64) -> Result<Part> {
        let answer = self
            .0
            .client
            .put(address)
            .header(CONTENT_LENGTH, 0)
            .header(CONTENT_RANGE, format!("bytes */{size}"))
            .send();
        read_part(answer)
    }

    /// Fetches the bytes from `from` up to `until`, or to the end, and writes them
    /// to `output`. Goes on by itself after a broken connection.
    pub(super) fn download(
        &self,
        item: &Item,
        from: u64,
        until: Option<u64>,
        output: &mut dyn Write,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        let end = until.unwrap_or(u64::MAX).min(item.size());
        let mut at = from;
        let mut failures = 0;
        while at < end {
            let before = at;
            let result = self.fetch(&item.id, &mut at, end, output, cancel, progress);
            check(cancel)?;
            match result {
                Err(error @ Error::Unreachable(_)) => {
                    failures = if at > before { 0 } else { failures + 1 };
                    if failures > TRIES {
                        return Err(error);
                    }
                    self.wait(failures, cancel)?;
                }
                result => result?,
            }
        }
        Ok(())
    }

    /// Fetches what it can with one request. `at` moves with what has arrived.
    fn fetch(
        &self,
        id: &str,
        at: &mut u64,
        end: u64,
        output: &mut dyn Write,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        let (address, range) = (self.file(id), format!("bytes={at}-{}", end - 1));
        let mut answer = self.call(|client| {
            let request = client.get(&address).query(&[("alt", "media")]);
            request.header(RANGE, &range)
        })?;
        if answer.status() != StatusCode::PARTIAL_CONTENT && *at > 0 {
            return Err(Error::Unreachable("it sent the wrong part".into()));
        }
        let mut buffer = vec![0; 256 * 1024];
        while *at < end {
            check(cancel)?;
            let read = match answer.read(&mut buffer) {
                Ok(0) => return Err(Error::Unreachable("the connection broke".into())),
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Error::Unreachable("the connection broke".into())),
            };
            // Without a range, more may come than what was asked for.
            let wanted = read.min(usize::try_from(end - *at).unwrap_or(read));
            output
                .write_all(&buffer[..wanted])
                .map_err(|source| sysel_core::Error::Io {
                    action: "cannot save the download".into(),
                    source,
                })?;
            *at += wanted as u64;
            progress(*at);
        }
        Ok(())
    }

    /// Sends a request and reads the answer.
    fn ask<T: for<'de> Deserialize<'de>>(
        &self,
        request: impl Fn(&Client) -> RequestBuilder,
    ) -> Result<T> {
        self.call(request)?.json().map_err(|e| unreachable(&e))
    }

    /// Sends a request, several times if that may help.
    fn call(&self, request: impl Fn(&Client) -> RequestBuilder) -> Result<Response> {
        const QUICK_TRIES: u32 = 3;
        let mut failures = 0;
        let mut renewed = false;
        loop {
            let token = self.token()?;
            let answer = request(&self.0.client).bearer_auth(&token).send();
            let error = match answer {
                Ok(answer) if answer.status().is_success() => return Ok(answer),
                Ok(answer) if answer.status() == StatusCode::UNAUTHORIZED => {
                    self.forget(&token);
                    if renewed {
                        return Err(Error::Expired);
                    }
                    renewed = true;
                    continue;
                }
                Ok(answer) => explain(answer),
                Err(error) => unreachable(&error),
            };
            failures += 1;
            if !matches!(error, Error::Unreachable(_)) || failures > QUICK_TRIES {
                return Err(error);
            }
            self.wait(failures - 1, &CancelToken::new())?;
        }
    }
}

/// What Google says after a part of a file, or after none.
fn read_part(answer: reqwest::Result<Response>) -> Result<Part> {
    let answer = answer.map_err(|e| unreachable(&e))?;
    let status = answer.status();
    if status.is_success() {
        return answer
            .json()
            .map(Part::Complete)
            .map_err(|e| unreachable(&e));
    }
    if status == StatusCode::PERMANENT_REDIRECT {
        let last = answer
            .headers()
            .get(RANGE)
            .and_then(|range| range.to_str().ok()?.rsplit('-').next()?.parse::<u64>().ok());
        return Ok(Part::UpTo(last.map_or(0, |last| last + 1)));
    }
    match explain(answer) {
        // Google's advice for all other refusals is to start again.
        Error::Refused(_) | Error::Missing => Ok(Part::Gone),
        error => Err(error),
    }
}

/// Turns a refusal into an error.
fn explain(answer: Response) -> Error {
    let status = answer.status();
    let Failure { error } = answer.json().unwrap_or_default();
    let reason = error.errors.first().map_or("", |first| &first.reason);
    let busy = status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS;
    match reason {
        "storageQuotaExceeded" => Error::Full,
        "rateLimitExceeded" | "userRateLimitExceeded" => {
            Error::Unreachable("it is too busy".into())
        }
        _ if busy => Error::Unreachable(format!("it answered {status}")),
        _ if status == StatusCode::NOT_FOUND || status == StatusCode::GONE => Error::Missing,
        _ if error.message.is_empty() => Error::Refused(status.to_string()),
        _ => Error::Refused(error.message),
    }
}

/// A file that ends early when the user stops the upload.
struct Stoppable<R> {
    inner: R,
    cancel: CancelToken,
}

impl<R: Read> Read for Stoppable<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("stopped"));
        }
        self.inner.read(buffer)
    }
}

/// Passes everything on and calculates the SHA-256.
pub struct Hashing<W> {
    pub inner: W,
    hasher: Sha256,
}

impl<W> Hashing<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
        }
    }

    pub fn finish(self) -> String {
        hex::encode(self.hasher.finalize())
    }
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(data)?;
        self.hasher.update(&data[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
