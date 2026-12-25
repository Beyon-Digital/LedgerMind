//! Saved sign-ins: the cloud account's tokens and the Gmail refresh token.
//!
//! The desktop shell keeps a random key in the operating system's keychain and
//! hands it over on stdin at each launch. With it, a saved sign-in is written
//! sealed (AES-256-GCM, bound to its file name): a copy of the data folder
//! opens nothing. The tokens themselves do not go into the keychain, because
//! Windows caps an entry at 2,560 bytes, which an access token and a refresh
//! token pass together.
//!
//! A runtime started without a key (`ledgermind-local` by hand, `ledgermind-mcp`
//! on its own) keeps the owner-only file it always had, and cannot open a sealed
//! one: to it the person is signed out.

use std::path::Path;
use std::sync::OnceLock;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::admin::crypto::SecretBox;

/// Set by a parent that writes the key as the second line of stdin.
pub const KEY_STDIN_ENV: &str = "LEDGERMIND_SESSION_KEY_STDIN";

/// Every file that holds a saved sign-in.
pub const CLOUD: &str = "cloud-session.json";
pub const GMAIL: &str = "gmail-session.json";

static KEY: OnceLock<SecretBox> = OnceLock::new();

/// Seal from now on with the shell's key (32 bytes, base64).
pub fn use_key(raw: &str) -> Result<(), String> {
    let key = SecretBox::from_base64(raw.trim())
        .map_err(|_| "the key for saved sign-ins is not a key".to_string())?;
    let _ = KEY.set(key);
    Ok(())
}

/// Whether saved sign-ins are sealed with a key from the keychain.
pub fn sealed() -> bool {
    KEY.get().is_some()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedFile {
    sealed: u8,
    nonce: String,
    data: String,
}

/// What is saved under a name.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Nothing,
    /// Sealed, and this runtime cannot open it.
    Locked,
    Open(String),
}

fn bound_to(name: &str) -> Vec<u8> {
    format!("ledgermind/saved-sign-in/v1\0{name}").into_bytes()
}

fn sealed_file(text: &str) -> Option<SealedFile> {
    serde_json::from_str(text).ok()
}

fn read_with(key: Option<&SecretBox>, data_dir: &Path, name: &str) -> Saved {
    let Ok(text) = std::fs::read_to_string(data_dir.join(name)) else {
        return Saved::Nothing;
    };
    let Some(file) = sealed_file(&text) else {
        return Saved::Open(text);
    };
    let opened = key.and_then(|key| {
        let nonce = STANDARD.decode(&file.nonce).ok()?;
        let data = STANDARD.decode(&file.data).ok()?;
        key.open(&bound_to(name), &data, &nonce).ok()
    });
    opened.map_or(Saved::Locked, |text| Saved::Open(text.expose().to_string()))
}

fn write_with(
    key: Option<&SecretBox>,
    data_dir: &Path,
    name: &str,
    text: &str,
) -> std::io::Result<()> {
    let contents = match key {
        None => text.to_string(),
        Some(key) => {
            let sealed = key
                .seal(&bound_to(name), text)
                .map_err(|_| std::io::Error::other("the sign-in could not be sealed"))?;
            serde_json::to_string(&SealedFile {
                sealed: 1,
                nonce: STANDARD.encode(&sealed.nonce),
                data: STANDARD.encode(&sealed.ciphertext),
            })
            .map_err(std::io::Error::other)?
        }
    };
    // Beside it and renamed over it: a crash leaves the old one or the new one.
    let fresh = data_dir.join(format!("{name}.new"));
    // One left by a crash could have a looser mode.
    let _ = std::fs::remove_file(&fresh);
    super::write_secret(&fresh, &contents)?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&fresh)?
        .sync_all()?;
    std::fs::rename(&fresh, data_dir.join(name))
}

pub fn read(data_dir: &Path, name: &str) -> Saved {
    read_with(KEY.get(), data_dir, name)
}

pub fn write(data_dir: &Path, name: &str, text: &str) -> std::io::Result<()> {
    write_with(KEY.get(), data_dir, name, text)
}

/// Seal what an earlier version left readable. Does nothing without a key, and
/// nothing the second time.
pub fn move_in(data_dir: &Path) {
    if let Some(key) = KEY.get() {
        move_with(key, data_dir);
    }
}

fn move_with(key: &SecretBox, data_dir: &Path) {
    for name in [CLOUD, GMAIL] {
        let Ok(text) = std::fs::read_to_string(data_dir.join(name)) else {
            continue;
        };
        if sealed_file(&text).is_some() {
            continue;
        }
        // The readable one stays when it cannot be sealed: losing the sign-in
        // would be worse, and the next start tries again.
        match write_with(Some(key), data_dir, name, &text) {
            Ok(()) => tracing::info!(name, "saved sign-in moved behind the keychain"),
            Err(error) => tracing::warn!(name, %error, "saved sign-in could not be sealed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lm-tokens-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn key(fill: u8) -> SecretBox {
        SecretBox::from_base64(&STANDARD.encode([fill; 32])).unwrap()
    }

    #[test]
    fn a_sealed_sign_in_opens_with_its_key_under_its_own_name_only() {
        let dir = scratch();
        let saved = r#"{"token":"abc"}"#;
        write_with(Some(&key(1)), &dir, CLOUD, saved).unwrap();
        let on_disk = std::fs::read_to_string(dir.join(CLOUD)).unwrap();
        assert!(!on_disk.contains("abc"), "{on_disk}");
        assert_eq!(
            read_with(Some(&key(1)), &dir, CLOUD),
            Saved::Open(saved.into())
        );
        assert_eq!(read_with(Some(&key(2)), &dir, CLOUD), Saved::Locked);
        assert_eq!(read_with(None, &dir, CLOUD), Saved::Locked);
        std::fs::copy(dir.join(CLOUD), dir.join(GMAIL)).unwrap();
        assert_eq!(read_with(Some(&key(1)), &dir, GMAIL), Saved::Locked);
        assert_eq!(read_with(Some(&key(1)), &dir, "other"), Saved::Nothing);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_odd_nonce_is_locked_not_a_panic() {
        let dir = scratch();
        std::fs::write(
            dir.join(CLOUD),
            r#"{"sealed":1,"nonce":"AAAA","data":"AAAA"}"#,
        )
        .unwrap();
        assert_eq!(read_with(Some(&key(1)), &dir, CLOUD), Saved::Locked);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_earlier_versions_file_is_moved_once_and_still_opens() {
        let dir = scratch();
        let saved = r#"{"token":"abc","refresh_token":"r"}"#;
        std::fs::write(dir.join(CLOUD), saved).unwrap();
        // Readable before the move, so nobody is signed out by an update.
        assert_eq!(
            read_with(Some(&key(1)), &dir, CLOUD),
            Saved::Open(saved.into())
        );
        move_with(&key(1), &dir);
        let first = std::fs::read_to_string(dir.join(CLOUD)).unwrap();
        assert!(!first.contains("abc"), "{first}");
        assert_eq!(
            read_with(Some(&key(1)), &dir, CLOUD),
            Saved::Open(saved.into())
        );
        move_with(&key(1), &dir);
        assert_eq!(std::fs::read_to_string(dir.join(CLOUD)).unwrap(), first);
        assert!(!dir.join(GMAIL).exists(), "nothing is made up");
        assert!(!dir.join(format!("{CLOUD}.new")).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(CLOUD))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn without_a_key_the_file_is_as_it_always_was() {
        let dir = scratch();
        write_with(None, &dir, GMAIL, "{}").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(GMAIL)).unwrap(), "{}");
        assert_eq!(read_with(None, &dir, GMAIL), Saved::Open("{}".into()));
        std::fs::remove_dir_all(&dir).ok();
    }
}
