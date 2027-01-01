//! Signing in to Google.
//!
//! The user does that in their own browser. Google then sends the browser to an
//! address on this computer, where Sysel waits for it. So Sysel never sees the
//! password of the account, only a permission that the user can take back.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sysel_core::CancelToken;

use super::{Error, Google, Result, check};

/// Access to the files that Sysel makes, and to no others.
const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

/// How long the user can take to sign in.
const PATIENCE: Duration = Duration::from_secs(600);

/// What the browser shows at the end. It is not part of the window.
const DONE_PAGE: &str =
    "Sysel has access to its backups on your Google Drive. You can close this page.";
const REFUSED_PAGE: &str = "Sysel has no access to your Google Drive. You can close this page.";

/// What Google calls this program. Its "secret" is part of every copy, so Google
/// does not rely on it, and neither does Sysel.
#[derive(Clone, Debug)]
pub struct Registration {
    pub id: String,
    pub secret: String,
}

impl Registration {
    /// The one that this copy was built with. See `docs/RELEASING.md`.
    pub fn built_in() -> Option<Self> {
        let given = |text: Option<&str>| text.filter(|text| !text.is_empty()).map(str::to_owned);
        Some(Self {
            id: given(option_env!("SYSEL_GOOGLE_CLIENT_ID"))?,
            secret: given(option_env!("SYSEL_GOOGLE_CLIENT_SECRET"))?,
        })
    }
}

/// A permission for about an hour.
pub struct Access {
    token: String,
    until: Instant,
}

/// What is kept between two starts of the app.
#[derive(Clone, Serialize, Deserialize)]
pub struct Permission {
    /// The address of the account, to show it.
    account: String,
    /// Gets a new [`Access`] whenever one is needed.
    refresh_token: String,
}

/// Where the permission is kept.
pub trait Vault: Send + Sync {
    fn load(&self) -> keyring_core::Result<Option<Permission>>;
    fn save(&self, permission: &Permission) -> keyring_core::Result<()>;
    fn clear(&self) -> keyring_core::Result<()>;
}

/// The Credential Manager of Windows. It encrypts the permission for this user.
pub fn credential_manager(name: &str) -> keyring_core::Result<Box<dyn Vault>> {
    let options = [("target", name), ("persistence", "Local")].into();
    let store = windows_native_keyring_store::Store::new()?;
    Ok(Box::new(store.build(
        name,
        "Google Drive",
        Some(&options),
    )?))
}

impl Vault for Entry {
    fn load(&self) -> keyring_core::Result<Option<Permission>> {
        match self.get_secret() {
            // Something unreadable is as good as nothing: the user signs in again.
            Ok(secret) => Ok(serde_json::from_slice(&secret).ok()),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn save(&self, permission: &Permission) -> keyring_core::Result<()> {
        self.set_secret(&serde_json::to_vec(permission).unwrap_or_default())
    }

    fn clear(&self) -> keyring_core::Result<()> {
        match self.delete_credential() {
            Err(keyring_core::Error::NoEntry) => Ok(()),
            result => result,
        }
    }
}

impl From<keyring_core::Error> for Error {
    fn from(error: keyring_core::Error) -> Self {
        Self::SignIn(format!(
            "the Credential Manager of Windows does not work: {error}"
        ))
    }
}

/// Google's answer to a code or a permission.
#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    #[serde(default)]
    scope: String,
}

#[derive(Default, Deserialize)]
struct Refusal {
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

impl Google {
    /// Whether this copy of Sysel can use Google Drive at all.
    pub fn is_possible(&self) -> bool {
        self.0.registration.is_some()
    }

    /// The account that Sysel is signed in to. Asks nobody but this computer.
    pub fn account(&self) -> Result<Option<String>> {
        Ok(self.0.vault.load()?.map(|permission| permission.account))
    }

    /// Lets the user sign in. `show` gets the address for the browser.
    pub fn sign_in(&self, show: impl FnOnce(&str), cancel: &CancelToken) -> Result<()> {
        let registration = self.registration()?;
        let (verifier, state) = (random_text()?, random_text()?);
        let failed = |e: std::io::Error| Error::SignIn(format!("cannot wait for the browser: {e}"));
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let here = format!("http://127.0.0.1:{port}");
        let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        let page = Url::parse_with_params(
            &self.0.addresses.sign_in,
            [
                ("client_id", registration.id.as_str()),
                ("redirect_uri", &here),
                ("response_type", "code"),
                ("scope", SCOPE),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("state", &state),
                // Otherwise the browser picks the account that was used last.
                ("prompt", "select_account consent"),
            ],
        )
        .map_err(|e| Error::SignIn(e.to_string()))?;
        show(page.as_str());

        let code = wait_for_code(&listener, &state, cancel)?;
        let tokens = self.tokens(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", &here),
        ])?;
        if !tokens.scope.split(' ').any(|scope| scope == SCOPE) {
            return Err(Error::SignIn(
                "without access to its own files, Sysel cannot use Google Drive. Sign in again \
                 and allow it"
                    .into(),
            ));
        }
        let refresh_token = tokens
            .refresh_token
            .clone()
            .ok_or_else(|| Error::SignIn("Google sent no lasting permission".into()))?;
        *self.access() = Some(Access::new(&tokens));
        let account = self.space()?.account;
        self.0.vault.save(&Permission {
            account,
            refresh_token,
        })?;
        Ok(())
    }

    /// Gives the permission back. This computer forgets it in any case.
    pub fn sign_out(&self) -> Result<()> {
        let permission = self.0.vault.load()?;
        self.0.vault.clear()?;
        *self.access() = None;
        let Some(permission) = permission else {
            return Ok(());
        };
        let address = format!("{}/revoke", self.0.addresses.accounts);
        let request = self.0.client.post(address);
        let answer = request
            .form(&[("token", permission.refresh_token)])
            .send()
            .and_then(reqwest::blocking::Response::error_for_status);
        match answer {
            Ok(_) => Ok(()),
            // The user had taken it back already.
            Err(e) if e.status() == Some(StatusCode::BAD_REQUEST) => Ok(()),
            Err(_) => Err(Error::SignIn(
                "this PC has forgotten the sign-in, but Google could not be told. To be sure, \
                 remove Sysel from the connected apps of your Google account"
                    .into(),
            )),
        }
    }

    fn registration(&self) -> Result<&Registration> {
        self.0.registration.as_ref().ok_or_else(|| {
            Error::SignIn("this copy of Sysel was built without Google Drive".into())
        })
    }

    /// A token for the next request. Google is asked only if there is none yet.
    pub(super) fn token(&self) -> Result<String> {
        self.registration()?;
        // Held all the time, so that two requests do not ask for the same.
        let mut access = self.access();
        if let Some(access) = &*access
            && access.until > Instant::now()
        {
            return Ok(access.token.clone());
        }
        let permission = self.0.vault.load()?.ok_or(Error::SignedOut)?;
        let tokens = self.tokens(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &permission.refresh_token),
        ])?;
        let new = access.insert(Access::new(&tokens));
        Ok(new.token.clone())
    }

    /// Makes the next request ask for a new token, if `token` is still in use.
    pub(super) fn forget(&self, token: &str) {
        let mut access = self.access();
        if access.as_ref().is_some_and(|access| access.token == token) {
            *access = None;
        }
    }

    fn tokens(&self, what: &[(&str, &str)]) -> Result<Tokens> {
        let registration = self.registration()?;
        let mut form = what.to_vec();
        form.push(("client_id", &registration.id));
        form.push(("client_secret", &registration.secret));
        let answer = self
            .0
            .client
            .post(format!("{}/token", self.0.addresses.accounts))
            .form(&form)
            .send()
            .map_err(|e| unreachable(&e))?;
        let status = answer.status();
        if status.is_success() {
            return answer.json().map_err(|e| unreachable(&e));
        }
        if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
            return Err(Error::Unreachable(format!("it answered {status}")));
        }
        let Refusal {
            error,
            error_description,
        } = answer.json().unwrap_or_default();
        Err(match error.as_str() {
            "invalid_grant" => Error::Expired,
            "" => Error::Refused(status.to_string()),
            _ => Error::Refused(format!("{error} {error_description}").trim_end().into()),
        })
    }
}

impl Access {
    fn new(tokens: &Tokens) -> Self {
        /// A request must not arrive when the token has just ended.
        const MARGIN: u64 = 60;
        let seconds = tokens.expires_in.saturating_sub(MARGIN);
        Self {
            token: tokens.access_token.clone(),
            until: Instant::now() + Duration::from_secs(seconds),
        }
    }
}

/// A network error without its address, which may contain something private.
pub(super) fn unreachable(error: &reqwest::Error) -> Error {
    use std::error::Error as _;
    let mut cause = error.source();
    while let Some(deeper) = cause.and_then(std::error::Error::source) {
        cause = Some(deeper);
    }
    Error::Unreachable(match cause {
        _ if error.is_timeout() => "it took too long".into(),
        Some(cause) => cause.to_string(),
        None => "the connection broke".into(),
    })
}

/// 256 random bits, as letters that can be part of an address.
fn random_text() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::SignIn(e.to_string()))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// Waits until the browser comes back from Google with a code.
fn wait_for_code(listener: &TcpListener, state: &str, cancel: &CancelToken) -> Result<String> {
    let failed = |e: std::io::Error| Error::SignIn(format!("cannot wait for the browser: {e}"));
    listener.set_nonblocking(true).map_err(failed)?;
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        check(cancel)?;
        match listener.accept() {
            // Any program on this computer can connect. Only the right answer counts.
            Ok((browser, _)) => {
                if let Some(result) = answer(browser, state) {
                    return result;
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(failed(e)),
        }
    }
    Err(Error::SignIn(
        "nobody signed in for ten minutes. Try it again".into(),
    ))
}

/// Reads one request and answers it. `None` if it is not the one from Google.
fn answer(mut browser: TcpStream, state: &str) -> Option<Result<String>> {
    const LONGEST: usize = 16 * 1024;
    let limit = Some(Duration::from_secs(5));
    browser.set_nonblocking(false).ok()?;
    browser.set_read_timeout(limit).ok()?;
    browser.set_write_timeout(limit).ok()?;

    let mut request = Vec::new();
    let mut buffer = [0; 2048];
    // Closing the connection before all of it was read could lose the answer.
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = browser.read(&mut buffer).ok()?;
        if read == 0 || request.len() > LONGEST {
            return None;
        }
        request.extend_from_slice(&buffer[..read]);
    }
    let request = String::from_utf8_lossy(&request);
    let result = read_answer(request.lines().next()?, state);
    let (status, text) = match &result {
        Some(Ok(_)) => ("200 OK", DONE_PAGE),
        Some(Err(_)) => ("200 OK", REFUSED_PAGE),
        None => ("404 Not Found", ""),
    };
    // If the browser is gone, the code is still good.
    let _ = write!(
        browser,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{text}",
        text.len()
    );
    result
}

/// Takes the code out of `GET /?state=…&code=… HTTP/1.1`.
fn read_answer(line: &str, state: &str) -> Option<Result<String>> {
    let path = line.strip_prefix("GET ")?.split(' ').next()?;
    let address = Url::parse("http://127.0.0.1").ok()?.join(path).ok()?;
    let value = |name: &str| {
        let mut pairs = address.query_pairs();
        pairs.find(|(key, _)| key == name).map(|(_, value)| value)
    };
    if value("state")? != state {
        return None;
    }
    if let Some(code) = value("code") {
        return Some(Ok(code.into_owned()));
    }
    Some(Err(match value("error")?.as_ref() {
        "access_denied" => Error::SignIn("you did not give Sysel access to Google Drive".into()),
        other => Error::Refused(other.to_owned()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_to_the_own_question_counts() {
        let read = |line| read_answer(line, "mine");
        assert!(read("GET /favicon.ico HTTP/1.1").is_none());
        assert!(read("GET /?state=other&code=abc HTTP/1.1").is_none());
        assert!(read("POST /?state=mine&code=abc HTTP/1.1").is_none());
        assert_eq!(
            read("GET /?state=mine&code=4%2Fabc HTTP/1.1")
                .unwrap()
                .unwrap(),
            "4/abc"
        );
        let refused = read("GET /?error=access_denied&state=mine HTTP/1.1");
        assert!(matches!(refused, Some(Err(Error::SignIn(_)))));
    }
}
