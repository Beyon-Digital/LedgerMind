//! AES-256-GCM secret storage for AI provider API keys.
//!
//! The 32-byte key comes from `ADMIN_SECRETS_KEY` (base64). To rotate it, set the
//! new key there and list the old one(s) in `ADMIN_SECRETS_KEY_PREVIOUS` (CSV):
//! old values still open, every new write uses the new key, and start-up re-seals
//! stored secrets, after which the old key can be removed. Each secret gets a
//! fresh random 96-bit nonce; the provider row id is bound as associated data
//! so a ciphertext copied onto another row fails authentication. Nothing in
//! this module logs or renders plaintext: [`SecretString`], [`Sealed`] and
//! [`SecretBox`] all redact themselves in `Debug`.

use aes_gcm::aead::{generic_array::GenericArray, Aead, OsRng, Payload};
use aes_gcm::{AeadCore, Aes256Gcm, KeyInit};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE},
    Engine as _,
};

pub const SECRETS_KEY_ENV: &str = "ADMIN_SECRETS_KEY";
pub const PREVIOUS_SECRETS_KEY_ENV: &str = "ADMIN_SECRETS_KEY_PREVIOUS";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretsError {
    /// `ADMIN_SECRETS_KEY` is unset or blank: secret writes fail closed.
    NotConfigured,
    /// The key is present but not 32 bytes of base64.
    BadKey(&'static str),
    Seal,
    Open,
}

/// Encrypted secret: ciphertext (with GCM tag appended) plus its nonce.
#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sealed([redacted])")
    }
}

/// A decrypted secret. Only [`SecretString::expose`] reveals the value.
#[derive(Clone)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        SecretString(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretString([redacted])")
    }
}

pub struct SecretBox {
    key: [u8; KEY_LEN],
    /// Retired keys: they may open old values, they never seal.
    previous: Vec<[u8; KEY_LEN]>,
}

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretBox([redacted])")
    }
}

impl SecretBox {
    pub fn from_base64(raw: &str) -> Result<Self, SecretsError> {
        Ok(SecretBox {
            key: decode_key(raw)?,
            previous: Vec::new(),
        })
    }

    /// Also accept these retired keys (comma-separated base64) when opening.
    pub fn with_previous(mut self, list: &str) -> Result<Self, SecretsError> {
        for raw in list.split(',').map(str::trim).filter(|k| !k.is_empty()) {
            self.previous.push(decode_key(raw)?);
        }
        Ok(self)
    }

    /// Read the key from `ADMIN_SECRETS_KEY` (and retired ones from
    /// `ADMIN_SECRETS_KEY_PREVIOUS`); unset/blank is `NotConfigured`.
    pub fn from_env() -> Result<Self, SecretsError> {
        let current = match std::env::var(SECRETS_KEY_ENV) {
            Ok(raw) => Self::from_base64(&raw)?,
            Err(_) => return Err(SecretsError::NotConfigured),
        };
        match std::env::var(PREVIOUS_SECRETS_KEY_ENV) {
            Ok(list) => current.with_previous(&list),
            Err(_) => Ok(current),
        }
    }

    /// Whether this value was sealed with the current key (not a retired one).
    pub fn sealed_with_current(&self, aad: &[u8], ciphertext: &[u8], nonce: &[u8]) -> bool {
        open_with(&self.key, aad, ciphertext, nonce).is_ok()
    }

    /// A keyed digest of `data` that is safe to store beside the data's owner
    /// (for example in an idempotency payload): without the key it cannot be
    /// brute-forced from a low-entropy value such as an account number. It is
    /// a fingerprint for equality checks, never a way to recover `data`.
    pub fn fingerprint(&self, domain: &[u8], data: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"ledgermind/fingerprint/v1\0");
        h.update(self.key);
        h.update([0u8]);
        h.update(domain);
        h.update([0u8]);
        h.update(data);
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn seal(&self, aad: &[u8], plaintext: &str) -> Result<Sealed, SecretsError> {
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| SecretsError::BadKey("must decode to exactly 32 bytes"))?;
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.as_bytes(),
                    aad,
                },
            )
            .map_err(|_| SecretsError::Seal)?;
        Ok(Sealed {
            ciphertext,
            nonce: nonce.as_slice().to_vec(),
        })
    }

    pub fn open(
        &self,
        aad: &[u8],
        ciphertext: &[u8],
        nonce: &[u8],
    ) -> Result<SecretString, SecretsError> {
        std::iter::once(&self.key)
            .chain(self.previous.iter())
            .find_map(|key| open_with(key, aad, ciphertext, nonce).ok())
            .ok_or(SecretsError::Open)
    }
}

fn decode_key(raw: &str) -> Result<[u8; KEY_LEN], SecretsError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SecretsError::NotConfigured);
    }
    let bytes = STANDARD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .map_err(|_| SecretsError::BadKey("not valid base64"))?;
    bytes
        .try_into()
        .map_err(|_| SecretsError::BadKey("must decode to exactly 32 bytes"))
}

fn open_with(
    key: &[u8; KEY_LEN],
    aad: &[u8],
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<SecretString, SecretsError> {
    if nonce.len() != NONCE_LEN {
        return Err(SecretsError::Open);
    }
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| SecretsError::BadKey("must decode to exactly 32 bytes"))?;
    let plaintext = cipher
        .decrypt(
            GenericArray::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| SecretsError::Open)?;
    String::from_utf8(plaintext)
        .map(SecretString)
        .map_err(|_| SecretsError::Open)
}

/// Last four characters for operator recognition. Keys shorter than eight
/// characters get no hint (four characters would be half the secret).
pub fn hint_for(secret: &str) -> Option<String> {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() < 8 {
        return None;
    }
    Some(chars[chars.len() - 4..].iter().collect())
}

/// Remove `secret` (and over-long token-looking words) from an upstream error
/// message so it can be shown to an operator.
pub fn redact_detail(message: &str, secret: Option<&str>) -> String {
    let mut text = message.to_string();
    if let Some(secret) = secret.filter(|s| !s.is_empty()) {
        text = text.replace(secret, "[redacted]");
    }
    let redacted: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            let core = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            let tokenish = core.len() >= 20
                && core
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '*');
            if tokenish {
                "[redacted]".to_string()
            } else {
                word.to_string()
            }
        })
        .collect();
    let joined = redacted.join(" ");
    if joined.chars().count() > 300 {
        let cut: String = joined.chars().take(300).collect();
        format!("{cut}...")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_box() -> SecretBox {
        SecretBox::from_base64(&STANDARD.encode([7u8; 32])).expect("32-byte key")
    }

    #[test]
    fn round_trips_and_uses_fresh_nonces() {
        let bx = test_box();
        let a = bx.seal(b"row-1", "sk-test-1234567890").unwrap();
        let b = bx.seal(b"row-1", "sk-test-1234567890").unwrap();
        assert_ne!(a.nonce, b.nonce, "nonce must be random per secret");
        assert_ne!(a.ciphertext, b.ciphertext);
        assert_eq!(a.nonce.len(), 12);
        assert!(!a
            .ciphertext
            .windows(7)
            .any(|window| window == b"sk-test".as_slice()));
        let opened = bx.open(b"row-1", &a.ciphertext, &a.nonce).unwrap();
        assert_eq!(opened.expose(), "sk-test-1234567890");
    }

    fn ring(current: u8, previous: &str) -> SecretBox {
        SecretBox::from_base64(&STANDARD.encode([current; 32]))
            .and_then(|b| b.with_previous(previous))
            .expect("ring")
    }

    #[test]
    fn a_previous_key_still_opens_and_new_writes_use_the_current_key() {
        let old = ring(7, "");
        let sealed = old.seal(b"row-1", "sk-test-1234567890").unwrap();
        let rotated = ring(8, &STANDARD.encode([7u8; 32]));
        let opened = rotated
            .open(b"row-1", &sealed.ciphertext, &sealed.nonce)
            .unwrap();
        assert_eq!(opened.expose(), "sk-test-1234567890");
        assert!(!rotated.sealed_with_current(b"row-1", &sealed.ciphertext, &sealed.nonce));
        let resealed = rotated.seal(b"row-1", opened.expose()).unwrap();
        assert!(rotated.sealed_with_current(b"row-1", &resealed.ciphertext, &resealed.nonce));
        // Once the old key is dropped from the list it can no longer read the old value.
        let only_new = ring(8, "");
        assert!(only_new
            .open(b"row-1", &sealed.ciphertext, &sealed.nonce)
            .is_err());
        assert!(only_new
            .open(b"row-1", &resealed.ciphertext, &resealed.nonce)
            .is_ok());
    }

    #[test]
    fn several_previous_keys_are_accepted_and_bad_ones_are_refused() {
        let list = format!(
            "{}, {}",
            STANDARD.encode([1u8; 32]),
            STANDARD.encode([2u8; 32])
        );
        let sealed = ring(2, "").seal(b"a", "value-12345").unwrap();
        assert!(ring(9, &list)
            .open(b"a", &sealed.ciphertext, &sealed.nonce)
            .is_ok());
        let base = SecretBox::from_base64(&STANDARD.encode([3u8; 32])).unwrap();
        assert!(matches!(
            base.with_previous("not-base64!!"),
            Err(SecretsError::BadKey(_))
        ));
    }

    #[test]
    fn tampering_is_detected() {
        let bx = test_box();
        let sealed = bx.seal(b"row-1", "super-secret-value").unwrap();
        let mut flipped = sealed.ciphertext.clone();
        flipped[0] ^= 0x01;
        assert_eq!(
            bx.open(b"row-1", &flipped, &sealed.nonce).unwrap_err(),
            SecretsError::Open
        );
        let mut bad_nonce = sealed.nonce.clone();
        bad_nonce[0] ^= 0x01;
        assert!(bx.open(b"row-1", &sealed.ciphertext, &bad_nonce).is_err());
        assert!(bx
            .open(b"row-1", &sealed.ciphertext, &sealed.nonce[..3])
            .is_err());
        let mut truncated = sealed.ciphertext.clone();
        truncated.pop();
        assert!(bx.open(b"row-1", &truncated, &sealed.nonce).is_err());
    }

    #[test]
    fn associated_data_binds_ciphertext_to_its_row() {
        let bx = test_box();
        let sealed = bx.seal(b"row-1", "super-secret-value").unwrap();
        assert!(bx
            .open(b"row-2", &sealed.ciphertext, &sealed.nonce)
            .is_err());
    }

    #[test]
    fn wrong_key_cannot_open() {
        let sealed = test_box().seal(b"r", "super-secret-value").unwrap();
        let other = SecretBox::from_base64(&STANDARD.encode([9u8; 32])).unwrap();
        assert!(other.open(b"r", &sealed.ciphertext, &sealed.nonce).is_err());
    }

    #[test]
    fn key_validation_fails_closed() {
        assert_eq!(
            SecretBox::from_base64("").unwrap_err(),
            SecretsError::NotConfigured
        );
        assert_eq!(
            SecretBox::from_base64("   ").unwrap_err(),
            SecretsError::NotConfigured
        );
        assert!(matches!(
            SecretBox::from_base64("%%%not-base64%%%"),
            Err(SecretsError::BadKey(_))
        ));
        assert!(matches!(
            SecretBox::from_base64(&STANDARD.encode([1u8; 16])),
            Err(SecretsError::BadKey(_))
        ));
        assert!(matches!(
            SecretBox::from_base64(&STANDARD.encode([1u8; 33])),
            Err(SecretsError::BadKey(_))
        ));
    }

    #[test]
    fn debug_output_never_contains_secret_material() {
        let bx = test_box();
        let sealed = bx.seal(b"r", "plaintext-secret").unwrap();
        let secret = SecretString::new("plaintext-secret");
        for rendered in [
            format!("{bx:?}"),
            format!("{sealed:?}"),
            format!("{secret:?}"),
        ] {
            assert!(rendered.contains("redacted"));
            assert!(!rendered.contains("plaintext-secret"));
        }
    }

    #[test]
    fn hint_is_last_four_for_long_keys_only() {
        assert_eq!(hint_for("sk-abcdefgh1234").as_deref(), Some("1234"));
        assert_eq!(hint_for("short"), None);
        assert_eq!(hint_for("1234567"), None);
        assert_eq!(hint_for("12345678").as_deref(), Some("5678"));
    }

    #[test]
    fn redaction_removes_the_key_and_token_like_words() {
        let key = "sk-live-ABCDEFGHIJKLMNOP1234";
        let out = redact_detail(
            &format!("401 Incorrect API key provided: {key}."),
            Some(key),
        );
        assert!(!out.contains(key), "{out}");
        let masked = redact_detail("bad key sk-proj-********************abcd rejected", None);
        assert!(!masked.contains("sk-proj"), "{masked}");
        assert!(masked.contains("rejected"));
        let long = redact_detail(&"word ".repeat(200), None);
        assert!(long.chars().count() <= 303);
    }
}
