//! Per-launch secrets for the loopback perimeter (ADR-0016 §6).
//!
//! Being able to reach `127.0.0.1` is not proof of anything: every process on
//! the machine can, and a web page can try. A session token is therefore only
//! issued to a caller that presents the secret made for this launch.
//!
//! * The desktop shell makes the secret and writes it as the first line of the
//!   runtime's stdin. It is never on disk, in an environment variable or on a
//!   command line.
//! * A headless runtime (development, CI, LAN testing) makes its own and
//!   publishes it to `<data>/launch-secret`, readable by its owner only.
//! * MCP has its own secret and its own signing key, so an MCP token opens
//!   `/mcp` and nothing else. In the desktop app the person turns MCP access on.

use std::path::Path;
use std::sync::Arc;

use uuid::Uuid;

/// Request header that carries the launch (or MCP) secret.
pub const LAUNCH_HEADER: &str = "x-ledgermind-launch";
/// Set by a parent that writes the secret as the first line of stdin.
pub const LAUNCH_STDIN_ENV: &str = "LEDGERMIND_LAUNCH_STDIN";
/// Headless runtimes publish their secret here.
pub const LAUNCH_FILE: &str = "launch-secret";
/// Present only while MCP access is on.
pub const MCP_SECRET_FILE: &str = "mcp-secret";
/// Marker recording that the person turned MCP access on.
const MCP_ENABLED_FILE: &str = "mcp-access";
const MIN_SECRET_CHARS: usize = 32;

/// 244 bits from the operating system's generator, as 64 hex characters.
pub fn random_secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// The secrets of one boot. Cheap to clone; never printed.
#[derive(Clone)]
pub struct LocalAuth {
    launch_secret: Arc<str>,
    mcp_secret: Arc<str>,
    mcp_key: Arc<str>,
    /// Whether a parent supplied the launch secret (the desktop shell).
    managed: bool,
}

impl std::fmt::Debug for LocalAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalAuth")
            .field("managed", &self.managed)
            .finish_non_exhaustive()
    }
}

impl LocalAuth {
    /// Secrets for this boot. `supplied` is the parent's launch secret; one
    /// that is too short is refused rather than silently replaced.
    pub fn new(supplied: Option<&str>) -> Result<LocalAuth, String> {
        let (launch, managed) = match supplied {
            Some(secret) => {
                let secret = secret.trim();
                if secret.len() < MIN_SECRET_CHARS {
                    return Err("the launch secret is too short".to_string());
                }
                (secret.to_string(), true)
            }
            None => (random_secret(), false),
        };
        Ok(LocalAuth {
            launch_secret: launch.into(),
            mcp_secret: random_secret().into(),
            mcp_key: random_secret().into(),
            managed,
        })
    }

    pub fn launch_matches(&self, presented: &str) -> bool {
        constant_time_eq(&self.launch_secret, presented)
    }

    pub fn mcp_matches(&self, presented: &str) -> bool {
        constant_time_eq(&self.mcp_secret, presented)
    }

    /// HS256 key for MCP-only tokens.
    pub fn mcp_key(&self) -> &str {
        &self.mcp_key
    }

    /// Make the secrets reachable by local tools where that is intended: a
    /// headless runtime publishes its launch secret; MCP access, once on,
    /// publishes the MCP secret. Stale files from an earlier boot are removed.
    pub fn publish(&self, data_dir: &Path) -> std::io::Result<()> {
        clear_published(data_dir);
        if !self.managed {
            write_private(&data_dir.join(LAUNCH_FILE), &self.launch_secret)?;
        }
        if mcp_enabled(data_dir) {
            write_private(&data_dir.join(MCP_SECRET_FILE), &self.mcp_secret)?;
        }
        Ok(())
    }

    /// Turn MCP access on or off, effective immediately.
    pub fn set_mcp_access(&self, data_dir: &Path, enabled: bool) -> std::io::Result<()> {
        if enabled {
            write_private(&data_dir.join(MCP_ENABLED_FILE), "on")?;
            write_private(&data_dir.join(MCP_SECRET_FILE), &self.mcp_secret)?;
        } else {
            remove_if_present(&data_dir.join(MCP_ENABLED_FILE))?;
            remove_if_present(&data_dir.join(MCP_SECRET_FILE))?;
        }
        Ok(())
    }
}

pub fn mcp_enabled(data_dir: &Path) -> bool {
    data_dir.join(MCP_ENABLED_FILE).is_file()
}

/// Remove the published secrets (on shutdown, and before publishing new ones).
pub fn clear_published(data_dir: &Path) {
    for name in [LAUNCH_FILE, MCP_SECRET_FILE] {
        let _ = std::fs::remove_file(data_dir.join(name));
    }
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Create `path` owner-readable only. The old file is removed first so a looser
/// mode left on it can never carry over.
fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    remove_if_present(path)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(contents.as_bytes())
}

/// Equality whose running time does not depend on where the inputs differ.
fn constant_time_eq(expected: &str, presented: &str) -> bool {
    let (a, b) = (expected.as_bytes(), presented.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Loopback names only. A DNS-rebinding page reaches the port under its own
/// host name, so the `Host` header gives it away.
pub fn is_loopback_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(name, _port)| name)
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lm-launch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_supplied_secret_never_reaches_the_disk() {
        let dir = scratch();
        let secret = random_secret();
        let auth = LocalAuth::new(Some(&secret)).unwrap();
        auth.publish(&dir).unwrap();
        assert!(auth.launch_matches(&secret));
        assert!(!dir.join(LAUNCH_FILE).exists());
        assert!(!dir.join(MCP_SECRET_FILE).exists(), "MCP is off by default");
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_headless_runtime_publishes_an_owner_only_secret_and_removes_it() {
        let dir = scratch();
        let auth = LocalAuth::new(None).unwrap();
        auth.publish(&dir).unwrap();
        let written = std::fs::read_to_string(dir.join(LAUNCH_FILE)).unwrap();
        assert!(auth.launch_matches(&written));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(LAUNCH_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        clear_published(&dir);
        assert!(!dir.join(LAUNCH_FILE).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn mcp_access_writes_and_removes_its_own_secret() {
        let dir = scratch();
        let auth = LocalAuth::new(Some(&random_secret())).unwrap();
        auth.set_mcp_access(&dir, true).unwrap();
        let written = std::fs::read_to_string(dir.join(MCP_SECRET_FILE)).unwrap();
        assert!(auth.mcp_matches(&written));
        assert!(!auth.launch_matches(&written), "not the launch secret");
        // The choice survives a relaunch, with a new secret.
        let next = LocalAuth::new(Some(&random_secret())).unwrap();
        next.publish(&dir).unwrap();
        let republished = std::fs::read_to_string(dir.join(MCP_SECRET_FILE)).unwrap();
        assert!(next.mcp_matches(&republished));
        assert_ne!(written, republished);
        next.set_mcp_access(&dir, false).unwrap();
        assert!(!dir.join(MCP_SECRET_FILE).exists());
        assert!(!mcp_enabled(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_short_supplied_secret_is_refused() {
        assert!(LocalAuth::new(Some("short")).is_err());
        assert!(LocalAuth::new(Some("")).is_err());
    }

    #[test]
    fn debug_never_prints_a_secret() {
        let secret = random_secret();
        let auth = LocalAuth::new(Some(&secret)).unwrap();
        assert!(!format!("{auth:?}").contains(&secret));
    }

    #[test]
    fn only_loopback_host_names_pass() {
        for ok in [
            "127.0.0.1:8480",
            "localhost:8480",
            "[::1]:8480",
            "localhost",
        ] {
            assert!(is_loopback_host(ok), "{ok}");
        }
        for bad in [
            "evil.example:8480",
            "127.0.0.1.evil.example",
            "localhost.evil.example:80",
            "10.0.0.2:8480",
            "",
        ] {
            assert!(!is_loopback_host(bad), "{bad}");
        }
    }

    // Property 1 (desktop-agent): only the exact launch secret matches.
    // Validates: Requirements 1.1.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn only_the_exact_secret_matches(guess in "\\PC{0,80}") {
            let auth = LocalAuth::new(None).unwrap();
            prop_assert!(!auth.launch_matches(&guess));
            prop_assert!(!auth.mcp_matches(&guess));
        }
    }
}
