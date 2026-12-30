//! Encryption with [age](https://age-encryption.org).
//!
//! Sysel creates its own key pair. The private half is the *recovery key*. It
//! is shown to the user once and never stored, so a stolen or infected computer
//! cannot open old backups. The public half is kept in the settings and is all
//! that a nightly run needs.
//!
//! The keys are age's hybrid post-quantum type: backups are kept for years, and
//! a copy taken today should not become readable when quantum computers arrive.

use std::fmt;
use std::io::{Read, Write};
use std::str::FromStr;

use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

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
    use age::secrecy::ExposeSecret;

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
