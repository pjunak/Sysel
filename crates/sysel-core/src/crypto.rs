//! Encryption with [age](https://age-encryption.org).
//!
//! Sysel creates its own key pair. The private half is the *recovery key*. It is
//! never stored as it is, only as a [`LockedKey`] that the user's password opens.
//! The public half is kept in the settings and is all that a nightly run needs,
//! so nobody has to type the password for a backup, and nothing on the computer
//! can open old ones without it.
//!
//! The keys are age's hybrid post-quantum type: backups are kept for years, and
//! a copy taken today should not become readable when quantum computers arrive.

use std::fmt;
use std::io::{self, Read, Write};
use std::str::FromStr;

use age::armor::{ArmoredReader, ArmoredWriter, Format};
use age::secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// Shortest password that can lock a recovery key, in characters.
///
/// Whoever has the locked key can try passwords as fast as their computers
/// allow. Length is what helps against that, not a mix of special characters.
pub const MIN_PASSWORD_CHARS: usize = 15;

/// Shortest password that can protect the settings, in characters.
///
/// It is typed often and keeps people away from a window, not from the backups.
pub const MIN_SETTINGS_PASSWORD_CHARS: usize = 8;

/// Work for each try of a password, as a power of two. About a second and 256 MB
/// of memory, the same as the `age` program.
const WORK_FACTOR: u8 = 18;

/// Most work that a locked key may ask for. A forged one could otherwise use up
/// all memory.
const MAX_WORK_FACTOR: u8 = 20;

/// Longest text that is read from inside a locked key.
const MAX_KEY_BYTES: u64 = 16 * 1024;

/// The private key that opens encrypted backups.
///
/// It has no `Display`, and `Debug` hides it, so it cannot end up in a log by
/// accident. Use [`to_secret_string`](Self::to_secret_string) to show it.
#[derive(Clone)]
pub struct RecoveryKey(age::pq::Identity);

impl RecoveryKey {
    /// Creates a new random key.
    #[must_use]
    pub fn generate() -> Self {
        Self(age::pq::Identity::generate())
    }

    /// Reads a key that the user typed, pasted or loaded from a file.
    ///
    /// Lines that start with `#` are ignored, so key files written by the `age`
    /// tools work too.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Key`] if there is not exactly one valid key. The message
    /// never repeats what was entered.
    pub fn parse(text: &str) -> Result<Self> {
        let mut lines = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'));
        let (Some(line), None) = (lines.next(), lines.next()) else {
            return Err(Error::Key("expected one key on one line".into()));
        };
        line.parse().map(Self).map_err(|_| {
            Error::Key("this is not a Sysel recovery key. It starts with AGE-SECRET-KEY-PQ-".into())
        })
    }

    /// Whether `text` was meant to be a recovery key and not a password.
    pub(crate) fn looks_like_one(text: &str) -> bool {
        const START: &str = "AGE-SECRET-KEY-";
        text.trim()
            .get(..START.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(START))
    }

    /// The matching public key, for the settings.
    #[must_use]
    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.0.to_public())
    }

    /// The key as text, wrapped so that its memory is cleared after use.
    #[must_use]
    pub fn to_secret_string(&self) -> SecretString {
        self.0.to_string()
    }

    /// Locks the key with a password, so that it can be stored.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Key`] if the password is too short.
    pub fn lock(&self, password: &SecretString) -> Result<LockedKey> {
        if password.expose_secret().chars().count() < MIN_PASSWORD_CHARS {
            return Err(Error::Key(format!(
                "the password is too short. Use at least {MIN_PASSWORD_CHARS} characters, for \
                 example four random words"
            )));
        }
        self.lock_with_any(password)
    }

    fn lock_with_any(&self, password: &SecretString) -> Result<LockedKey> {
        let failed = |e: io::Error| Error::Key(format!("it cannot be locked: {e}"));
        let mut recipient = age::scrypt::Recipient::new(password.clone());
        recipient.set_work_factor(WORK_FACTOR);
        let armor = ArmoredWriter::wrap_output(Vec::new(), Format::AsciiArmor).map_err(failed)?;
        let mut writer =
            age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .map_err(|error| Error::Key(error.to_string()))?
                .wrap_output(armor)
                .map_err(failed)?;
        writer
            .write_all(self.to_secret_string().expose_secret().as_bytes())
            .and_then(|()| writer.write_all(b"\n"))
            .map_err(failed)?;
        let text = writer
            .finish()
            .and_then(ArmoredWriter::finish)
            .map_err(failed)?;
        // The same text on every system.
        let text = String::from_utf8_lossy(&text).replace("\r\n", "\n");
        Ok(LockedKey(text))
    }

    /// Reads an encrypted stream.
    pub(crate) fn decrypt<'a>(&self, input: impl Read + 'a) -> Result<Box<dyn Read + 'a>> {
        let failed = |error: age::DecryptError| match error {
            age::DecryptError::NoMatchingKeys => Error::Key(
                "this key does not open this backup, or the start of the file is damaged".into(),
            ),
            other => Error::Damaged(other.to_string()),
        };
        let decryptor = age::Decryptor::new(input).map_err(failed)?;
        let reader = decryptor
            .decrypt(std::iter::once(&self.0 as &dyn age::Identity))
            .map_err(failed)?;
        Ok(Box::new(reader))
    }
}

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKey(hidden)")
    }
}

/// A recovery key that only the user's password opens. Safe to store.
///
/// It is an ordinary `age` file, encrypted with a passphrase. The `age` program
/// accepts it as an identity file and asks for the password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LockedKey(String);

impl LockedKey {
    /// The locked key as text, for a file.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Opens it. This takes about a second.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Key`] if the password is wrong.
    pub fn unlock(&self, password: &SecretString) -> Result<RecoveryKey> {
        let mut identity = age::scrypt::Identity::new(password.clone());
        identity.set_max_work_factor(MAX_WORK_FACTOR);
        let mut text = Zeroizing::new(String::new());
        self.decryptor()?
            .decrypt(std::iter::once(&identity as &dyn age::Identity))
            .map_err(|error| match error {
                age::DecryptError::DecryptionFailed
                | age::DecryptError::KeyDecryptionFailed
                | age::DecryptError::NoMatchingKeys => Error::Key("wrong password".into()),
                other => Error::Key(format!("the locked key cannot be opened: {other}")),
            })?
            .take(MAX_KEY_BYTES)
            .read_to_string(&mut text)
            .map_err(|e| Error::Key(format!("the locked key is damaged: {e}")))?;
        RecoveryKey::parse(&text)
    }

    fn decryptor(&self) -> Result<age::Decryptor<impl Read + '_>> {
        age::Decryptor::new(ArmoredReader::new(self.0.as_bytes()))
            .ok()
            .filter(age::Decryptor::is_scrypt)
            .ok_or_else(|| Error::Key("this is not a key that is locked with a password".into()))
    }
}

impl FromStr for LockedKey {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let key = Self(format!("{}\n", text.trim().replace("\r\n", "\n")));
        key.decryptor()?;
        Ok(key)
    }
}

impl TryFrom<String> for LockedKey {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<LockedKey> for String {
    fn from(key: LockedKey) -> Self {
        key.0
    }
}

impl fmt::Debug for LockedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LockedKey(..)")
    }
}

/// Recognises the password that protects the settings. Safe to store.
///
/// It is a key that opens nothing, locked with that password. So the password is
/// kept as carefully as the one for the backups, with the same code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SettingsLock(LockedKey);

impl SettingsLock {
    /// Creates a lock that only `password` opens.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SettingsPassword`] if the password is too short.
    pub fn new(password: &SecretString) -> Result<Self> {
        if password.expose_secret().chars().count() < MIN_SETTINGS_PASSWORD_CHARS {
            return Err(Error::SettingsPassword(format!(
                "it is too short. Use at least {MIN_SETTINGS_PASSWORD_CHARS} characters"
            )));
        }
        RecoveryKey::generate().lock_with_any(password).map(Self)
    }

    /// Checks a password. This takes about a second.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SettingsPassword`] if it is wrong.
    pub fn check(&self, password: &SecretString) -> Result<()> {
        match self.0.unlock(password) {
            Ok(_) => Ok(()),
            Err(Error::Key(reason)) => Err(Error::SettingsPassword(reason)),
            Err(other) => Err(other),
        }
    }
}

/// The public key that new backups are encrypted for. Safe to store and show.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PublicKey(age::pq::Recipient);

impl PublicKey {
    /// Starts an encrypted stream. The caller must call `finish` on it.
    pub(crate) fn encrypt<W: Write>(&self, output: W) -> Result<age::stream::StreamWriter<W>> {
        age::Encryptor::with_recipients(std::iter::once(&self.0 as &dyn age::Recipient))
            .map_err(|error| Error::Key(error.to_string()))?
            .wrap_output(output)
            .map_err(|source| Error::Io {
                action: "cannot start the encrypted archive".into(),
                source,
            })
    }
}

impl FromStr for PublicKey {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        text.trim()
            .parse()
            .map(Self)
            .map_err(|_| Error::Key("the public key is not valid".into()))
    }
}

impl TryFrom<String> for PublicKey {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<PublicKey> for String {
    fn from(key: PublicKey) -> Self {
        key.to_string()
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({self})")
    }
}

impl PartialEq for PublicKey {
    fn eq(&self, other: &Self) -> bool {
        self.to_string() == other.to_string()
    }
}

impl Eq for PublicKey {}

#[cfg(test)]
mod tests {
    use super::*;

    fn encrypt(key: &PublicKey, text: &[u8]) -> Vec<u8> {
        let mut writer = key.encrypt(Vec::new()).unwrap();
        writer.write_all(text).unwrap();
        writer.finish().unwrap()
    }

    #[test]
    fn the_recovery_key_opens_what_the_public_key_locked() {
        let key = RecoveryKey::generate();
        let sealed = encrypt(&key.public_key(), b"secret");
        assert!(!sealed.windows(6).any(|part| part == b"secret"));

        let written_down = key.to_secret_string();
        let typed_back = RecoveryKey::parse(written_down.expose_secret()).unwrap();
        let mut opened = Vec::new();
        typed_back
            .decrypt(sealed.as_slice())
            .unwrap()
            .read_to_end(&mut opened)
            .unwrap();
        assert_eq!(opened, b"secret");
    }

    #[test]
    fn another_key_is_refused() {
        let sealed = encrypt(&RecoveryKey::generate().public_key(), b"secret");
        let result = RecoveryKey::generate().decrypt(sealed.as_slice());
        assert!(matches!(result.err(), Some(Error::Key(_))));
    }

    #[test]
    fn only_the_right_password_opens_a_locked_key() {
        let password = SecretString::from("správný kůň baterie".to_owned());
        let key = RecoveryKey::generate();
        let locked = key.lock(&password).unwrap();
        assert!(!locked.as_str().contains("AGE-SECRET-KEY"));

        let stored = serde_json::to_string(&locked).unwrap();
        let loaded: LockedKey = serde_json::from_str(&stored).unwrap();
        assert_eq!(loaded, locked);
        assert_eq!(
            loaded.unlock(&password).unwrap().public_key(),
            key.public_key()
        );

        let error = locked.unlock(&"something else".to_owned().into());
        assert!(error.unwrap_err().to_string().contains("wrong password"));
    }

    #[test]
    fn only_the_right_password_opens_the_settings() {
        let password = |text: &str| SecretString::from(text.to_owned());
        assert!(SettingsLock::new(&password("7 chars")).is_err());
        let lock = SettingsLock::new(&password("8 chars!")).unwrap();
        lock.check(&password("8 chars!")).unwrap();
        let error = lock.check(&password("8 chars?")).unwrap_err();
        assert_eq!(error.to_string(), "settings password: wrong password");
    }

    #[test]
    fn short_passwords_and_other_texts_are_refused() {
        let key = RecoveryKey::generate();
        let error = key.lock(&"fourteen chars".to_owned().into()).unwrap_err();
        assert!(error.to_string().contains("too short"));
        assert!(!error.to_string().contains("fourteen"));

        assert!("nonsense".parse::<LockedKey>().is_err());
        // Encrypted for a key, not with a password.
        let mut armor = ArmoredWriter::wrap_output(Vec::new(), Format::AsciiArmor).unwrap();
        armor.write_all(&encrypt(&key.public_key(), b"x")).unwrap();
        let text = String::from_utf8(armor.finish().unwrap()).unwrap();
        assert!(text.parse::<LockedKey>().is_err());
    }

    #[test]
    fn a_cut_off_file_is_noticed() {
        let key = RecoveryKey::generate();
        let sealed = encrypt(&key.public_key(), &[7; 200_000]);
        let mut reader = key.decrypt(&sealed[..sealed.len() - 100_000]).unwrap();
        assert!(reader.read_to_end(&mut Vec::new()).is_err());
    }

    #[test]
    fn key_files_with_comments_are_accepted_and_errors_do_not_leak() {
        let key = RecoveryKey::generate();
        let file = format!("# made today\n{}\n", key.to_secret_string().expose_secret());
        assert_eq!(
            RecoveryKey::parse(&file).unwrap().public_key(),
            key.public_key()
        );

        let error = RecoveryKey::parse("AGE-SECRET-KEY-PQ-1OOPS").unwrap_err();
        assert!(!error.to_string().contains("OOPS"));
        assert_eq!(format!("{key:?}"), "RecoveryKey(hidden)");
    }

    #[test]
    fn the_public_key_survives_the_settings_file() {
        let key = RecoveryKey::generate().public_key();
        let text = serde_json::to_string(&key).unwrap();
        assert_eq!(serde_json::from_str::<PublicKey>(&text).unwrap(), key);
        assert!(serde_json::from_str::<PublicKey>("\"age1nope\"").is_err());
    }
}
