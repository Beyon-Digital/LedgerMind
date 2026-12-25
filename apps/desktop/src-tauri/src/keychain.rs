//! The key that seals saved sign-ins, in the operating system's keychain:
//! Keychain on macOS, Credential Manager on Windows, the Secret Service (GNOME
//! Keyring, KWallet) on Linux.
//!
//! The runtime and the agent host write the sign-ins, sealed with this key,
//! which they get on stdin. Keeping the tokens themselves there would not work
//! on Windows, where an entry holds 2,560 bytes at most, and would make every
//! program that needs one ask the person for access to the keychain. Only the
//! shell reads it.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use keyring::{Entry, Error};

const ACCOUNT: &str = "saved-sign-ins";
const LENGTH: usize = 32;

/// The key, made on first use, as base64. An error means this computer has no
/// keychain that can be used now: sign-ins are then kept in files only the
/// person's account can read, as before.
///
/// `app` is the app's identifier: the two editions are separate apps, and each
/// keeps its own key.
pub fn session_key(app: &str) -> Result<String, String> {
    let entry = Entry::new(app, ACCOUNT).map_err(|error| error.to_string())?;
    match entry.get_secret() {
        Ok(key) if key.len() == LENGTH => return Ok(STANDARD.encode(key)),
        // Not this app's; a sign-in it could open does not exist.
        Ok(_) | Err(Error::NoEntry) => {}
        // Locked, or the person said no. Making a new key here would sign them
        // out for good.
        Err(error) => return Err(error.to_string()),
    }
    let mut key = [0u8; LENGTH];
    getrandom::fill(&mut key).map_err(|error| format!("no random source: {error}"))?;
    entry.set_secret(&key).map_err(|error| error.to_string())?;
    // Read back before anything is sealed with it.
    match entry.get_secret() {
        Ok(saved) if saved == key => Ok(STANDARD.encode(key)),
        Ok(_) => Err("the keychain did not keep the key".to_string()),
        Err(error) => Err(error.to_string()),
    }
}
