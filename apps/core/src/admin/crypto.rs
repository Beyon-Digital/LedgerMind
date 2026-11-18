//! AES-256-GCM secret storage for AI provider API keys.
//!
//! The 32-byte key comes from `ADMIN_SECRETS_KEY` (base64). Each secret gets a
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
}

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretBox([redacted])")
    }
}

impl SecretBox {
    pub fn from_base64(raw: &str) -> Result<Self, SecretsError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(SecretsError::NotConfigured);
        }
        let bytes = STANDARD
            .decode(trimmed)
            .or_else(|_| URL_SAFE.decode(trimmed))
            .map_err(|_| SecretsError::BadKey("not valid base64"))?;
        let key: [u8; KEY_LEN] = bytes
            .try_into()
            .map_err(|_| SecretsError::BadKey("must decode to exactly 32 bytes"))?;
        Ok(SecretBox { key })
    }

    /// Read the key from `ADMIN_SECRETS_KEY`; unset/blank is `NotConfigured`.
    pub fn from_env() -> Result<Self, SecretsError> {
        match std::env::var(SECRETS_KEY_ENV) {
            Ok(raw) => Self::from_base64(&raw),
            Err(_) => Err(SecretsError::NotConfigured),
        }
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
        if nonce.len() != NONCE_LEN {
            return Err(SecretsError::Open);
        }
        let cipher = Aes256Gcm::new_from_slice(&self.key)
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
        assert!(bx.open(b"row-1", &sealed.ciphertext, &[0u8; 3]).is_err());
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
            assert!(rendered.contains("redacted"), "{rendered}");
            assert!(!rendered.contains("plaintext-secret"), "{rendered}");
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
