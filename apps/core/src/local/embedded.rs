//! Embedded-PostgreSQL runtime — `feature = "local"` only.
//!
//! One self-contained data plane per data dir: a `postgresql_embedded`
//! instance bound to `127.0.0.1` on a free port, holding `global_catalog` +
//! `tenant_pool` databases, bootstrapped through the unchanged
//! [`crate::db::bootstrap`] routine — migrations, seed tenant, template
//! provisioning all run exactly as they do against the compose cluster.
//!
//! Lifecycle invariants:
//! * At most one engine per data dir — a stale `server.json` is only a
//!   pointer for the MCP proxy path, never a lock.
//! * The engine stops on graceful shutdown; `--local` and the desktop shell
//!   both route through [`run_server`].

use std::io::ErrorKind;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sea_orm::{ConnectionTrait, TransactionTrait};
use serde_json::json;

use crate::config::{DbTarget, Settings};
use crate::db::{bootstrap, DbRegistry};

use super::{LocalContext, DEFAULT_PORT, PORT_ENV, WEB_DIR_ENV};

/// Local boot/serve failures — all carry an actionable message.
#[derive(Debug)]
pub enum LocalError {
    Io(std::io::Error),
    Postgres(String),
    Config(String),
    Db(String),
}

impl std::fmt::Display for LocalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocalError::Io(e) => write!(f, "filesystem error: {e}"),
            LocalError::Postgres(m) => write!(f, "embedded postgres: {m}"),
            LocalError::Config(m) => write!(f, "configuration: {m}"),
            LocalError::Db(m) => write!(f, "data plane: {m}"),
        }
    }
}
impl std::error::Error for LocalError {}
impl From<std::io::Error> for LocalError {
    fn from(e: std::io::Error) -> Self {
        LocalError::Io(e)
    }
}

/// Boot parameters — all optional; defaults resolve from env/platform.
#[derive(Default, Clone)]
pub struct LocalOptions {
    /// `LEDGERMIND_DATA_DIR` override (tests should always pass one).
    pub data_dir: Option<PathBuf>,
    /// `LEDGERMIND_WEB_DIR` override; falls back to `<exe>/../web` then
    /// `<data>/web`.
    pub web_dir: Option<PathBuf>,
    /// `LEDGERMIND_LOCAL_PORT` override; 0 picks a free port.
    pub port: Option<u16>,
    /// The parent's launch secret; `None` makes one and publishes it.
    pub launch_secret: Option<String>,
}

/// The launch secret never reaches a log line.
impl std::fmt::Debug for LocalOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalOptions")
            .field("data_dir", &self.data_dir)
            .field("web_dir", &self.web_dir)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// A live local runtime: data plane + identity + media root. The embedded
/// Postgres is owned here — `stop()` flushes and exits the engine.
pub struct LocalRuntime {
    pub ctx: Arc<LocalContext>,
    pub registry: Arc<DbRegistry>,
    /// HC05 — the `local-worker` service principal the supervised finance
    /// worker mints claims under (registered at boot, durable across
    /// restarts).
    pub worker_principal: uuid::Uuid,
    pg: postgresql_embedded::PostgreSQL,
    /// The data-dir ownership marker this process claimed at boot —
    /// released after the engine stops.
    owner_marker: PathBuf,
}

impl LocalRuntime {
    /// Graceful stop — the embedded engine writes its final checkpoint, then
    /// the data-dir ownership marker is released so the next boot may claim
    /// it. Ordering matters: the marker must outlive the postmaster so a
    /// racing boot sees a live owner instead of an "orphan" mid-shutdown.
    pub async fn shutdown(self) {
        let _ = self.pg.stop().await;
        let _ = std::fs::remove_file(&self.owner_marker);
    }

    /// HTTP origin this server is reachable at.
    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.ctx.port)
    }
}

/// Pick a free loopback port (or honor `requested` when nonzero).
fn pick_port(requested: u16) -> Result<u16, LocalError> {
    if requested != 0 {
        TcpListener::bind(("127.0.0.1", requested))
            .map(|listener| {
                drop(listener);
                requested
            })
            .map_err(|e| LocalError::Config(format!("cannot bind 127.0.0.1:{requested}: {e}")))
    } else {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        Ok(listener.local_addr()?.port())
    }
}

fn resolve_web_dir(data_dir: &Path, explicit: Option<PathBuf>) -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = [
        explicit,
        std::env::var(WEB_DIR_ENV).ok().map(PathBuf::from),
        // Desktop bundle: <install>/web next to the executable.
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|p| p.join("web"))),
        // Headless installs ship the bundle inside the data dir.
        Some(data_dir.join("web")),
        // Dev convenience: the repo's vite build output.
        std::env::current_exe().ok().and_then(|exe| {
            exe.parent()
                .map(|p| p.join("../../apps/web/dist"))
                .map(|p| p.canonicalize().unwrap_or(p))
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
}

// ---------------------------------------------------------------------------
// Data-dir ownership + orphan reaping (HC10-H, finding F-2)
//
// `kill -9` (or any crash) strands the embedded postmaster: it keeps running
// with `pg/data/postmaster.pid` held, so the next boot's `pg_ctl start`
// refuses and only the SECOND attempt boots. Before `setup()` this boot:
//
//  1. claims the data dir via a `pg-owner.json` pid marker (a second live
//     runtime — `ledgermind-local`, desktop sidecar, or a standalone
//     `ledgermind-mcp`, which never writes `server.json` — is refused rather
//     than allowed to kill a sibling's engine);
//  2. classifies `postmaster.pid`: dead/reused pid → the stale lockfile is
//     removed; live postmaster with no live owner → orphan → stopped cleanly
//     (the same SIGINT fast shutdown `pg_ctl -m fast` sends, via the
//     install's own `pg_ctl` when present). A lock whose pid we cannot
//     classify is never removed — two engines on one dir is corruption.
// ---------------------------------------------------------------------------

/// The ownership marker `<data>/pg-owner.json` — written before the engine
/// starts so a mid-boot crash still leaves a (stale, dead-pid) claim the
/// next boot reclaims deterministically.
const OWNER_FILE: &str = "pg-owner.json";

/// Marker whose deletion on drop releases the data-dir claim; `persist()`
/// moves it into the runtime when boot succeeds.
struct OwnerGuard {
    marker: PathBuf,
}

impl OwnerGuard {
    fn persist(self) -> PathBuf {
        let marker = self.marker.clone();
        std::mem::forget(self);
        marker
    }
}

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.marker);
    }
}

/// Is `pid` alive? `Some` only when the check is conclusive — `/proc` on
/// Linux, `kill -0` elsewhere; `None` means "cannot tell" and callers must
/// refuse rather than guess.
#[cfg(unix)]
fn pid_alive(pid: u32) -> Option<bool> {
    if Path::new("/proc/self").exists() {
        return Some(Path::new(&format!("/proc/{pid}")).exists());
    }
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()
        .map(|s| s.success())
}

#[cfg(not(unix))]
fn pid_alive(_pid: u32) -> Option<bool> {
    // No portable liveness check — stay conservative; a lock we cannot
    // classify is never removed.
    None
}

/// `/proc/*/comm` contains a bare executable name, while macOS `ps comm`
/// returns its path. Never split on whitespace: app/data paths may contain
/// spaces. Missing, truncated output or command arguments are undecidable.
#[cfg(unix)]
fn executable_basename(comm: &str) -> Option<&str> {
    let comm = comm.trim();
    if comm.is_empty()
        || comm.chars().any(char::is_control)
        || comm.ends_with('/')
        || comm.ends_with("/.")
        || comm.ends_with("/..")
        || comm.contains(" -")
        || (!Path::new(comm).is_absolute() && comm.contains('/'))
    {
        return None;
    }
    let name = Path::new(comm).file_name()?.to_str()?;
    if name.chars().any(char::is_whitespace) || matches!(name, "?" | "-" | "." | "..") {
        return None;
    }
    Some(name)
}

#[cfg(unix)]
fn process_comm(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .or_else(|| {
            std::process::Command::new("ps")
                .args(["-ww", "-o", "comm=", "-p", &pid.to_string()])
                .output()
                .ok()
                .filter(|o| o.status.success())
                // Corrupt/unreadable output cannot prove that a live process
                // is unrelated, so preserve the caller's conservative answer.
                .and_then(|o| String::from_utf8(o.stdout).ok())
        })
}

#[cfg(unix)]
fn comm_is_postmaster(comm: &str) -> Option<bool> {
    executable_basename(comm).map(|name| matches!(name, "postgres" | "postmaster"))
}

#[cfg(unix)]
fn comm_is_ledgermind(comm: &str) -> Option<bool> {
    executable_basename(comm).map(|name| {
        // Linux truncates comm to 15 bytes: `ledgermind-local` becomes
        // `ledgermind-loca`. Staged sidecars may retain their target suffix.
        if matches!(
            name,
            "ledgermind-local" | "ledgermind-mcp" | "ledgermind-loca"
        ) {
            return true;
        }
        ["ledgermind-local-", "ledgermind-mcp-"]
            .iter()
            .filter_map(|prefix| name.strip_prefix(*prefix))
            .any(|target| {
                matches!(
                    target,
                    "aarch64-apple-darwin"
                        | "x86_64-apple-darwin"
                        | "x86_64-unknown-linux-gnu"
                        | "x86_64-pc-windows-msvc"
                )
            })
    })
}

/// Is `pid` a postmaster? `Some(false)` when the pid is alive but plainly
/// not postgres (stale file + pid reuse); `None` when undecidable.
#[cfg(unix)]
fn pid_is_postmaster(pid: u32) -> Option<bool> {
    process_comm(pid).as_deref().and_then(comm_is_postmaster)
}

#[cfg(not(unix))]
fn pid_is_postmaster(_pid: u32) -> Option<bool> {
    None
}

/// Is `pid` one of the LedgerMind local binaries (`ledgermind-local`,
/// `-mcp`, the desktop sidecar)? Guards the owner check against pid reuse:
/// a marker naming a live-but-unrelated process is stale, not an owner.
/// `None` when undecidable — callers then keep the conservative answer.
#[cfg(unix)]
fn pid_is_ledgermind(pid: u32) -> Option<bool> {
    process_comm(pid).as_deref().and_then(comm_is_ledgermind)
}

#[cfg(not(unix))]
fn pid_is_ledgermind(_pid: u32) -> Option<bool> {
    None
}

/// A pid recorded by `pg-owner.json` or `server.json` that is still alive
/// AND is a LedgerMind local binary — i.e. another local runtime currently
/// owns this data dir. The caller's own pid never counts: a process may
/// re-`boot()` after dropping a runtime. Pid-reuse safety: a marker naming
/// a live but plainly non-LedgerMind pid is stale and is reclaimed.
fn live_owner_pid(data_dir: &Path) -> Option<u32> {
    for rel in [OWNER_FILE, "server.json"] {
        let Ok(raw) = std::fs::read_to_string(data_dir.join(rel)) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(pid) = meta
            .get("pid")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok())
        else {
            continue;
        };
        if pid == std::process::id() || pid_alive(pid) != Some(true) {
            continue;
        }
        match pid_is_ledgermind(pid) {
            Some(true) | None => return Some(pid),
            Some(false) => continue, // stale marker + recycled pid
        }
    }
    None
}

/// Claim the data dir for this process. Refuses when another runtime owns
/// it; reclaims markers whose recorded pid is dead (crash leftovers).
fn claim_data_dir(data_dir: &Path) -> Result<OwnerGuard, LocalError> {
    let marker = data_dir.join(OWNER_FILE);
    for _ in 0..10 {
        if let Some(pid) = live_owner_pid(data_dir) {
            return Err(LocalError::Config(format!(
                "another local runtime (pid {pid}) already owns this data dir — \
                 refusing to start a second embedded postgres"
            )));
        }
        // Marker present but its pid is dead — crash leftover, reclaim.
        if marker.exists() {
            let _ = std::fs::remove_file(&marker);
        }
        let body = serde_json::to_string_pretty(&json!({
            "pid": std::process::id(),
            "claimed_at": chrono::Utc::now().to_rfc3339(),
        }))
        .unwrap_or_default();
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
        {
            Ok(mut f) => {
                use std::io::Write;
                f.write_all(body.as_bytes())?;
                return Ok(OwnerGuard { marker });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(LocalError::Io(e)),
        }
    }
    Err(LocalError::Config(
        "data-dir ownership marker contention".into(),
    ))
}

/// The `pg_ctl` binary inside the newest semver-named install dir, if any.
#[cfg(unix)]
fn find_pg_ctl(data_dir: &Path) -> Option<PathBuf> {
    let install = data_dir.join("pg").join("install");
    let mut candidates: Vec<(Vec<u64>, PathBuf)> = std::fs::read_dir(install)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let parts: Option<Vec<u64>> = name.split('.').map(|s| s.parse::<u64>().ok()).collect();
            let pg_ctl = entry.path().join("bin").join("pg_ctl");
            parts
                .filter(|v| !v.is_empty() && pg_ctl.is_file())
                .map(|v| (v, pg_ctl))
        })
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    candidates.pop().map(|(_, path)| path)
}

/// Fast-stop an orphaned postmaster (SIGINT, what `pg_ctl -m fast` sends)
/// and wait for it to release `postmaster.pid`.
#[cfg(unix)]
async fn stop_orphaned_postmaster(
    data_dir: &Path,
    pg_data: &Path,
    pid: u32,
) -> Result<(), LocalError> {
    tracing::warn!(
        pid,
        "orphaned postmaster still holds the data-dir lock — stopping it (fast shutdown)"
    );
    let pid_file = pg_data.join("postmaster.pid");
    let mut stopped = false;
    if let Some(pg_ctl) = find_pg_ctl(data_dir) {
        let outcome = tokio::process::Command::new(&pg_ctl)
            .arg("stop")
            .arg("-D")
            .arg(pg_data)
            .arg("-m")
            .arg("fast")
            .arg("-w")
            .arg("-t")
            .arg("60")
            .output()
            .await;
        stopped = matches!(&outcome, Ok(o) if o.status.success());
        if !stopped {
            tracing::warn!(?outcome, "pg_ctl fast-stop failed; falling back to SIGINT");
        }
    }
    if !stopped {
        let _ = std::process::Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .status();
    }
    // The postmaster removes postmaster.pid on exit; if it died without
    // cleaning up, the file is now stale and safe to remove ourselves.
    for _ in 0..120 {
        if !pid_file.exists() {
            return Ok(());
        }
        if pid_alive(pid) == Some(false) {
            let _ = std::fs::remove_file(&pid_file);
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    Err(LocalError::Postgres(format!(
        "orphaned postmaster pid {pid} still holds the data-dir lock after 30s"
    )))
}

/// Reap an orphaned embedded postmaster before `setup()`/`start()`. A stale
/// `postmaster.pid` (dead or reused pid) is removed; a live orphaned
/// postmaster is fast-stopped so this boot starts on the first attempt.
/// Must run AFTER [`claim_data_dir`] — a live owner means the postmaster is
/// legitimately held and must not be touched.
async fn reap_orphaned_postmaster(data_dir: &Path) -> Result<(), LocalError> {
    #[cfg(not(unix))]
    {
        let _ = data_dir;
        return Ok(());
    }
    #[cfg(unix)]
    {
        let pg_data = data_dir.join("pg").join("data");
        let pid_file = pg_data.join("postmaster.pid");
        let Ok(raw) = std::fs::read_to_string(&pid_file) else {
            return Ok(()); // no lock — nothing to reap
        };
        let mut lines = raw.lines();
        let Some(pid) = lines
            .next()
            .and_then(|line| line.trim().parse::<u32>().ok())
        else {
            // Corrupt lock — let pg_ctl surface the real error rather than
            // guessing at liveness.
            tracing::warn!("unparsable postmaster.pid — leaving it for pg_ctl");
            return Ok(());
        };
        // Line 2 of postmaster.pid is the cluster's own data-dir path. When
        // it names a DIFFERENT directory the file is misleading (e.g. copied
        // or the pid was recycled onto another dir's postmaster) — refusing
        // is the only safe answer; never signal a postmaster that isn't ours.
        if let Some(recorded_dir) = lines.next() {
            let recorded = Path::new(recorded_dir.trim());
            let same = recorded == pg_data
                || (recorded
                    .canonicalize()
                    .map(|c| c == pg_data.canonicalize().unwrap_or_else(|_| pg_data.clone()))
                    .unwrap_or(false));
            if !same {
                return Err(LocalError::Postgres(format!(
                    "postmaster.pid names {} — refusing to touch a lock that may \
                     belong to a different data dir",
                    recorded_dir.trim()
                )));
            }
        }
        match pid_alive(pid) {
            Some(false) => {
                // Recorded pid is dead — a crash leftover, not a live lock.
                tracing::info!(pid, "removing stale postmaster.pid (dead pid)");
                std::fs::remove_file(&pid_file)?;
            }
            Some(true) => match pid_is_postmaster(pid) {
                Some(true) => {
                    stop_orphaned_postmaster(data_dir, &pg_data, pid).await?;
                }
                Some(false) => {
                    // Live pid that isn't postgres: the file is stale and the
                    // pid was reused — removing the lock frees nothing alive.
                    tracing::info!(pid, "removing stale postmaster.pid (pid reused)");
                    std::fs::remove_file(&pid_file)?;
                }
                None => {
                    return Err(LocalError::Postgres(format!(
                        "postmaster.pid names live pid {pid} but its identity is \
                         undecidable — refusing to boot over a lock that may be held"
                    )));
                }
            },
            None => {
                return Err(LocalError::Postgres(format!(
                    "postmaster.pid names pid {pid} but liveness is undecidable — \
                     refusing to boot over a lock that may be held"
                )));
            }
        }
        Ok(())
    }
}

/// The embedded cluster's bootstrap superuser is fixed by
/// `postgresql_embedded` (`initdb -U postgres`); only the password is ours.
/// Persisted so restarts keep verifying against the same cluster.
fn read_or_init_pg_credentials(data_dir: &Path) -> std::io::Result<(String, String)> {
    let path = data_dir.join("pg-credentials.json");
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
            let user = value.get("username").and_then(|v| v.as_str()).unwrap_or("");
            let pass = value.get("password").and_then(|v| v.as_str()).unwrap_or("");
            if !user.is_empty() && !pass.is_empty() {
                return Ok((user.to_string(), pass.to_string()));
            }
        }
    }
    let username = postgresql_embedded::BOOTSTRAP_SUPERUSER.to_string();
    let password = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    super::write_secret(
        &path,
        &serde_json::to_string_pretty(&json!({"username": username, "password": password}))
            .unwrap_or_default(),
    )?;
    Ok((username, password))
}

/// Post-`start()` work: create the databases, open the pools, run the
/// migration/bootstrap chain. Split out so callers can stop the engine on
/// failure instead of leaving an orphan holding the cluster lock.
async fn init_data_plane(
    pg: &postgresql_embedded::PostgreSQL,
    pg_port: u16,
    username: &str,
    password: &str,
) -> Result<(Arc<DbRegistry>, crate::db::BootstrapResult), LocalError> {
    // The two databases the engine expects — create on first boot only.
    for db_name in ["global_catalog", "tenant_pool"] {
        match pg.database_exists(db_name).await {
            Ok(true) => {}
            Ok(false) => pg
                .create_database(db_name)
                .await
                .map_err(|e| LocalError::Postgres(format!("create {db_name}: {e}")))?,
            Err(e) => {
                return Err(LocalError::Postgres(format!(
                    "database probe for {db_name} failed: {e}"
                )))
            }
        }
    }

    let settings = Settings {
        global_catalog: DbTarget::new("127.0.0.1", pg_port, "global_catalog", username, password),
        tenant_pool: DbTarget::new("127.0.0.1", pg_port, "tenant_pool", username, password),
    };
    let registry = Arc::new(
        DbRegistry::from_settings(&settings)
            .await
            .map_err(|e| LocalError::Db(format!("registry init: {e}")))?,
    );
    let boot = bootstrap(&registry)
        .await
        .map_err(|e| LocalError::Db(format!("bootstrap: {e}")))?;
    Ok((registry, boot))
}

/// Boot the embedded engine + data plane. Idempotent: a data dir that was
/// used before resumes with its existing PG cluster and media store.
pub async fn boot(options: &LocalOptions) -> Result<LocalRuntime, LocalError> {
    let data_dir = super::postgres_paths::canonical_data_dir(
        options.data_dir.clone().unwrap_or_else(super::data_dir),
    );
    std::fs::create_dir_all(&data_dir)?;
    // Propagate the resolved dir so MCP/copilot tool paths (e.g. OCR model
    // materialization) share it even when it came from --data-dir rather
    // than the env var.
    std::env::set_var(super::DATA_DIR_ENV, &data_dir);
    let media_root = data_dir.join("media");
    std::fs::create_dir_all(&media_root)?;
    std::fs::create_dir_all(data_dir.join("pg"))?;

    // HC10-H (F-2) — claim the data dir, then reap any postmaster orphaned
    // by a crash so THIS boot is the first-attempt success. The guard
    // auto-releases the marker on every error path below.
    let owner = claim_data_dir(&data_dir)?;
    reap_orphaned_postmaster(&data_dir).await?;

    // The signing key earlier versions kept on disk.
    let _ = std::fs::remove_file(data_dir.join("local-signing-secret"));
    let auth = super::launch::LocalAuth::new(options.launch_secret.as_deref())
        .map_err(LocalError::Config)?;
    std::env::set_var(super::LOCAL_MODE_ENV, "1");
    // Media never honors inherited MEDIA_STORAGE_* env in local mode — the
    // router and the stdio runtime both pin `MediaBackend::Local` at
    // `media_root` directly.

    let (username, password) = read_or_init_pg_credentials(&data_dir)?;
    let pg_port = pick_port(0)?;
    let pg_dir = data_dir.join("pg");
    let mut pg = postgresql_embedded::PostgreSQL::new(
        postgresql_embedded::SettingsBuilder::new()
            .host("127.0.0.1")
            .port(pg_port)
            .username(&username)
            .password(&password)
            .temporary(false)
            // Fresh Windows clusters can exceed the crate's five-second
            // command default while initdb initializes the bundled files.
            .timeout(Some(std::time::Duration::from_secs(60)))
            .installation_dir(pg_dir.join("install"))
            .data_dir(pg_dir.join("data"))
            .password_file(pg_dir.join(".pgpass"))
            .config("listen_addresses", "127.0.0.1")
            // Every embedded client uses loopback TCP. A socket beneath a
            // long macOS temp/user directory exceeds sockaddr_un.sun_path;
            // leaving PostgreSQL's default socket enabled is unnecessary.
            .config("unix_socket_directories", "")
            // The URL also selects the extractor, even when bytes are bundled.
            // Desktop builds embed Theseus tar.gz archives; the download-on-
            // first-run CLI uses Zonky's Maven-hosted ZIP/JAR archives.
            .releases_url(if cfg!(feature = "local-bundled") {
                postgresql_archive::configuration::theseus::URL
            } else {
                postgresql_archive::configuration::zonky::URL
            })
            .build(),
    );
    tracing::info!(data_dir = %data_dir.display(), port = pg_port, "starting embedded postgres");
    pg.setup()
        .await
        .map_err(|e| LocalError::Postgres(format!("setup failed: {e}")))?;
    pg.start().await.map_err(|e| {
        // pg_ctl only says "Examine the log output" on startup failure.
        // Include the server's bounded startup log before smoke cleanup
        // removes the temporary cluster, so native CI retains the cause.
        let detail = (|| -> std::io::Result<String> {
            use std::io::{Read, Seek, SeekFrom};
            let mut log = std::fs::File::open(pg_dir.join("data/start.log"))?;
            let length = log.metadata()?.len();
            log.seek(SeekFrom::Start(length.saturating_sub(8192)))?;
            let mut tail = Vec::new();
            log.take(8192).read_to_end(&mut tail)?;
            Ok(String::from_utf8_lossy(&tail).into_owned())
        })()
        .unwrap_or_default();
        LocalError::Postgres(format!("start failed: {e}\n{detail}"))
    })?;

    // The perimeter resolves legacy HS256 through this env — populate it
    // BEFORE any data-plane pool opens so a token minted at boot verifies for
    // the whole run, and AFTER the database server has started so the long-lived
    // PostgreSQL processes never inherit it. Honors a caller-provided secret
    // (tests pin one). Made at each boot and never persisted: nothing on disk can
    // mint a session (ADR-0016 §6).
    if std::env::var(crate::auth::JWT_SIGNING_SECRET_ENV).is_err() {
        std::env::set_var(
            crate::auth::JWT_SIGNING_SECRET_ENV,
            super::launch::random_secret(),
        );
    }

    // `postgresql_embedded` initdb's only ever creates the bootstrap
    // superuser; the pool credentials therefore use `postgres` + our
    // persisted password — the cluster is loopback-bound so the role is not
    // reachable off-machine.

    // Everything after start() must not strand the engine on failure.
    let (registry, boot) = match init_data_plane(&pg, pg_port, &username, &password).await {
        Ok(pair) => pair,
        Err(e) => {
            let _ = pg.stop().await;
            return Err(e);
        }
    };
    // The engine writes `pg/.pgpass` itself (0644); tighten it plus any
    // pre-existing secret files from older data dirs.
    super::tighten_secret_perms(&data_dir);
    tracing::info!(
        tenant = %boot.tenant_id,
        schema = %boot.schema_name,
        created = boot.created,
        "local bootstrap complete"
    );

    // Copilot LM: explicit provider env wins; else a persisted cloud session;
    // else stay unbound (copilot fields degrade to internal errors).
    let lm_bound = if crate::copilot::lm::bind_from_env_lenient().await {
        true
    } else if let Some(session) = super::CloudSession::load(&data_dir) {
        crate::copilot::lm::configure_lm(&crate::copilot::lm::hosted_settings(
            session.base_url(),
            session.model(),
            session.token,
        ))
        .await
    } else {
        false
    };
    tracing::info!(lm_bound, "local copilot LM binding resolved");

    // HC05 — bind the embedded worker's authority BEFORE serving: the
    // `local-worker` service principal is found-or-registered against the
    // seed tenant's legal entity, so restarts reuse one row instead of
    // accumulating principals. Failure here is boot failure — a runtime
    // without worker authority would leave its queues inert.
    let worker_principal = match local_worker_principal(&registry, boot.tenant_id).await {
        Ok(p) => p,
        Err(e) => {
            let _ = pg.stop().await;
            return Err(e);
        }
    };
    tracing::info!(%worker_principal, "local finance worker principal bound");

    let web_dir = resolve_web_dir(&data_dir, options.web_dir.clone());
    let ctx = Arc::new(LocalContext {
        data_dir: data_dir.clone(),
        web_dir,
        port: options
            .port
            .or_else(|| std::env::var(PORT_ENV).ok().and_then(|p| p.parse().ok()))
            .unwrap_or(DEFAULT_PORT),
        tenant_id: boot.tenant_id.to_string(),
        schema_name: boot.schema_name.clone(),
        tenant_label: "Local Workspace".to_string(),
        user_id: super::LOCAL_USER_ID.to_string(),
        scopes: super::local_scopes(),
        issuer: super::LOCAL_ISSUER.to_string(),
        media_root,
        auth,
    });
    Ok(LocalRuntime {
        ctx,
        registry,
        worker_principal,
        pg,
        owner_marker: owner.persist(),
    })
}

/// HC05 — the embedded worker's authority. The fixed local user is
/// upserted as the entity admin (the seed keeps no `entity_memberships`
/// rows by default), then the `local-worker` service principal is
/// found-or-registered by `(entity_id, display_name)` — durable across
/// boots, same `credential_ref` scheme the hosted fleet uses.
async fn local_worker_principal(
    registry: &DbRegistry,
    tenant_id: uuid::Uuid,
) -> Result<uuid::Uuid, LocalError> {
    // The bootstrap seed schema carries no `workspace_preferences` row, so
    // `map_existing_tenant` cannot finish the legacy profile seed without one
    // — provision the single-tenant defaults the boot is documented to have
    // ("the workspace provisioned at boot is already active"), else the
    // entity maps PROVISIONING and the worker principal never registers.
    {
        let schema = registry
            .catalog
            .query_one(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "SELECT target_schema_name FROM global_catalog.tenants WHERE id=$1::uuid",
                vec![tenant_id.to_string().into()],
            ))
            .await
            .map_err(|e| LocalError::Db(format!("seed tenant schema lookup: {e}")))?
            .and_then(|row| row.try_get::<String>("", "target_schema_name").ok())
            .ok_or_else(|| LocalError::Db("seed tenant has no schema".into()))?;
        let safe = crate::identifiers::assert_safe_schema_name(&schema)
            .map_err(|e| LocalError::Db(format!("seed schema unsafe: {e}")))?;
        let tenant_conn = registry
            .dedicated_tenant_pool_connection()
            .await
            .map_err(|e| LocalError::Db(format!("tenant pool connection: {e}")))?;
        let tx = tenant_conn
            .begin()
            .await
            .map_err(|e| LocalError::Db(format!("seed prefs tx: {e}")))?;
        tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{safe}\", public"))
            .await
            .map_err(|e| LocalError::Db(format!("seed prefs search_path: {e}")))?;
        tx.execute_unprepared(
            "INSERT INTO workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('INR','IN',1,'service') ON CONFLICT (singleton) DO NOTHING",
        )
        .await
        .map_err(|e| LocalError::Db(format!("seed prefs insert: {e}")))?;
        tx.commit()
            .await
            .map_err(|e| LocalError::Db(format!("seed prefs commit: {e}")))?;
    }
    let mapped = crate::finance::identity::map_existing_tenant(registry, tenant_id)
        .await
        .map_err(|e| LocalError::Db(format!("worker entity map: {e}")))?;
    let actor = uuid::Uuid::parse_str(super::LOCAL_USER_ID)
        .map_err(|e| LocalError::Config(format!("local user id: {e}")))?;
    registry
        .catalog
        .execute(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ($1,'local-owner@local.invalid','!local-loopback','Local','Owner') \
             ON CONFLICT (id) DO NOTHING",
            vec![actor.into()],
        ))
        .await
        .map_err(|e| LocalError::Db(format!("local user profile: {e}")))?;
    registry
        .catalog
        .execute(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes) \
             SELECT $1,$2,'COMPANY_OWNER'::global_catalog.user_role,$3 \
             WHERE NOT EXISTS (SELECT 1 FROM global_catalog.entity_memberships \
                               WHERE entity_id=$1 AND user_id=$2)",
            vec![
                mapped.entity_id.into(),
                actor.into(),
                super::local_scopes().into(),
            ],
        ))
        .await
        .map_err(|e| LocalError::Db(format!("worker admin membership: {e}")))?;
    let sp_id = if let Some(row) = registry
        .catalog
        .query_one(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT id::text AS id FROM global_catalog.service_principals \
             WHERE entity_id=$1 AND display_name='local-worker' AND status='ACTIVE' \
             ORDER BY created_at LIMIT 1",
            vec![mapped.entity_id.into()],
        ))
        .await
        .map_err(|e| LocalError::Db(format!("worker sp lookup: {e}")))?
    {
        let raw: String = row
            .try_get("", "id")
            .map_err(|e| LocalError::Db(format!("worker sp decode: {e}")))?;
        uuid::Uuid::parse_str(&raw).map_err(|e| LocalError::Db(format!("worker sp uuid: {e}")))?
    } else {
        crate::finance::identity::register_service_principal(
            registry,
            actor,
            mapped.entity_id,
            "local-worker",
            &super::local_scopes(),
            "local://embedded-worker",
            None,
        )
        .await
        .map_err(|e| LocalError::Db(format!("worker sp register: {e}")))?
        .id
    };
    // HC10-H (F-1) — the SP is anchored on the seed entity for durability,
    // but this plane drains EVERY entity the user provisions: fan its
    // memberships out now (a provisioned tenant may already exist).
    let granted = sync_local_worker_memberships(registry, sp_id).await?;
    if granted > 0 {
        tracing::info!(granted, "local worker entity scope synced");
    }
    Ok(sp_id)
}

/// HC10-H (F-1) — grant the local worker SP a `DATA_ENTRY` membership on
/// every ACTIVE entity in this data dir's directory. `entities_for_principal`
/// (the worker's claim scope) is driven solely by membership rows, so one
/// idempotent INSERT..SELECT widens the drain to every provisioned tenant.
///
/// Runs at boot and periodically while serving: a tenant provisioned at
/// runtime flips to ACTIVE at the end of the provisioning op and must drain
/// without a restart. Membership writes remain inside the loopback data dir
/// — the hosted multi-tenant worker's scope is untouched.
async fn sync_local_worker_memberships(
    registry: &DbRegistry,
    principal: uuid::Uuid,
) -> Result<u64, LocalError> {
    let res = registry
        .catalog
        .execute(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,service_principal_id,role,granted_scopes) \
             SELECT e.entity_id, $1::uuid, 'DATA_ENTRY'::global_catalog.user_role, $2 \
             FROM global_catalog.legal_entity_directory e \
             WHERE e.status='ACTIVE' \
               AND NOT EXISTS (SELECT 1 FROM global_catalog.entity_memberships m \
                               WHERE m.entity_id=e.entity_id \
                                 AND m.service_principal_id=$1::uuid)",
            vec![principal.into(), super::local_scopes().into()],
        ))
        .await
        .map_err(|e| LocalError::Db(format!("worker membership sync: {e}")))?;
    Ok(res.rows_affected())
}

/// Write `<data>/server.json` — the discovery file the `ledgermind-mcp`
/// stdio binary reads to decide between proxying (server running) and
/// booting an embedded runtime itself.
fn write_server_file(data_dir: &Path, port: u16, pid: u32) -> std::io::Result<()> {
    std::fs::write(
        data_dir.join("server.json"),
        serde_json::to_string_pretty(&json!({
            "port": port,
            "pid": pid,
            "origin": format!("http://127.0.0.1:{port}"),
        }))
        .unwrap_or_default(),
    )
}

fn clear_server_file(data_dir: &Path) {
    let _ = std::fs::remove_file(data_dir.join("server.json"));
}

/// Boot + serve until SIGTERM/SIGINT or a managed desktop parent's EOF,
/// then stop the worker and embedded engine in order.
pub async fn run_server(options: &LocalOptions) -> Result<(), LocalError> {
    let mut runtime = boot(options).await?;
    // Bind AFTER boot so a failed boot never leaves a half-open port, and so
    // `port=0` collapses onto the default-or-env selection with fallback to a
    // free port when the preferred one is taken.
    let requested = runtime.ctx.port;
    let port = match pick_port(requested) {
        Ok(p) => p,
        Err(e) if requested != 0 => {
            tracing::warn!(%e, "preferred port unavailable; picking a free port");
            pick_port(0)?
        }
        Err(e) => return Err(e),
    };
    let ctx = Arc::new(LocalContext {
        port,
        ..(*runtime.ctx).clone()
    });
    runtime.ctx = Arc::clone(&ctx);
    let (app, runner) =
        crate::app_router_local_with_runner(Some(Arc::clone(&runtime.registry)), Arc::clone(&ctx));

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| LocalError::Config(format!("bind 127.0.0.1:{port}: {e}")))?;
    ctx.auth.publish(&ctx.data_dir)?;
    write_server_file(&ctx.data_dir, port, std::process::id())?;
    tracing::info!(origin = %format!("http://127.0.0.1:{port}"), "local ledgermind serving");

    // HC05 — the embedded runtime runs its own supervised finance worker:
    // local queues are never inert. Same `jobs::standard_host`
    // composition as the hosted `core-worker` fleet; one process means
    // claim-worker identity can equal the host id.
    let worker_id = format!("local-worker-{}", std::process::id());
    let worker = crate::finance::jobs::standard_host_with_media(
        Arc::clone(&runtime.registry),
        crate::finance::jobs::host::HostConfig {
            worker_id: worker_id.clone(),
            principal: runtime.worker_principal,
            poll_ms: 2_000,
            claim: crate::finance::jobs::ClaimSpec {
                worker: worker_id,
                limit: 8,
                lease_ms: 30_000,
                max_inflight: 8,
            },
            heartbeat_ms: 1_000,
            // HC10-H — provisioned workspaces must drain promptly: refresh
            // the scope cache in seconds, not minutes. A loopback SELECT is
            // cheap; the hosted fleet keeps its own cadence.
            tenant_refresh_ms: 5_000,
            tenant_allowlist: None,
            schema_epoch: crate::finance::jobs::host::WORKER_SCHEMA_EPOCH,
        },
        &[],
        Arc::new(crate::media::MediaBackend::Local {
            root: ctx.media_root.clone(),
        }),
        Some(ctx.data_dir.clone()),
    )
    .spawn();

    // HC10-H (F-1) — keep the membership fan-out current: a company
    // provisioned mid-session activates without a restart. Single
    // INSERT..SELECT every few seconds; aborts with the worker.
    let sync_stop = worker.token();
    let sync_registry = Arc::clone(&runtime.registry);
    let sync_principal = runtime.worker_principal;
    let sync_task = tokio::spawn(async move {
        loop {
            if sync_stop.is_shutdown() {
                break;
            }
            match sync_local_worker_memberships(&sync_registry, sync_principal).await {
                Ok(granted) if granted > 0 => {
                    tracing::info!(granted, "local worker entity scope widened");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("local worker membership sync: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });

    // ADR-0016 §7 — device schedules: start what is due, and move on any run
    // whose computer never answered.
    let schedule_task = runner.map(|engine| {
        let registry = Arc::clone(&runtime.registry);
        let tenant = ctx.tenant_context();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(20));
            loop {
                tick.tick().await;
                if let Err(e) = engine.sweep_client_calls(&tenant).await {
                    tracing::warn!("client call sweep: {e}");
                }
                if let Err(e) = crate::copilot::devices::schedules::dispatch_due(
                    &engine,
                    &registry,
                    &tenant,
                    chrono::Utc::now(),
                )
                .await
                {
                    tracing::warn!("device schedule dispatch: {e}");
                }
            }
        })
    });

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    clear_server_file(&ctx.data_dir);
    super::launch::clear_published(&ctx.data_dir);
    // Draining order: flip the token (stop claiming), let the in-flight
    // row finalize (join), THEN stop the engine — never the reverse.
    worker.shutdown();
    match worker
        .join_and_drain(crate::config::AgentRunSettings::DEFAULT.drain())
        .await
    {
        Ok(summary) => tracing::info!(
            passes = summary.passes,
            tenants_served = summary.tenants_served,
            "local finance worker stopped"
        ),
        Err(e) => tracing::warn!("local finance worker join: {e}"),
    }
    sync_task.abort();
    if let Some(task) = schedule_task {
        task.abort();
    }
    if let Err(e) = serve_result {
        let _ = runtime.shutdown().await;
        return Err(LocalError::Config(format!("server error: {e}")));
    }
    runtime.shutdown().await;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    // Only the desktop shell opts into pipe ownership. A normal terminal or
    // headless server must keep running when its stdin happens to be closed.
    let managed_parent = std::env::var("LEDGERMIND_PARENT_STDIN").as_deref() == Ok("1");
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
        _ = parent_stdin_closed(managed_parent) => {},
    }
    tracing::info!("local shutdown signal received");
}

async fn parent_stdin_closed(enabled: bool) {
    if !enabled {
        return std::future::pending::<()>().await;
    }
    let _ = parent_eof_signal(std::io::stdin()).await;
}

fn parent_eof_signal<R: std::io::Read + Send + 'static>(
    mut reader: R,
) -> tokio::sync::oneshot::Receiver<()> {
    let (closed, receiver) = tokio::sync::oneshot::channel();
    // Stdin reads block and cannot be cancelled on every platform. Use a
    // dedicated OS thread, not Tokio's blocking pool: a Ctrl-C shutdown must
    // not wait for the async runtime to join a still-open stdin read.
    std::thread::spawn(move || {
        let mut buffer = [0; 64];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => {
                    tracing::warn!(%error, "desktop parent pipe closed with an error");
                    break;
                }
            }
        }
        let _ = closed.send(());
    });
    receiver
}

#[cfg(test)]
mod parent_shutdown_tests {
    use super::{parent_eof_signal, parent_stdin_closed};
    use std::io::{Error, ErrorKind, Read};
    use std::sync::mpsc;
    use std::time::Duration;

    struct HeldPipe(mpsc::Receiver<()>);

    impl Read for HeldPipe {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            match self.0.recv() {
                Ok(()) => {
                    buffer[0] = 1;
                    Ok(1)
                }
                Err(_) => Ok(0),
            }
        }
    }

    #[tokio::test]
    async fn managed_parent_shutdown_waits_for_eof_without_blocking_tokio() {
        let (parent, pipe) = mpsc::channel();
        let mut closed = parent_eof_signal(HeldPipe(pipe));
        parent.send(()).unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(30), &mut closed)
            .await
            .is_err());
        drop(parent);
        tokio::time::timeout(Duration::from_secs(1), closed)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn ordinary_cli_stdin_does_not_request_shutdown() {
        assert!(
            tokio::time::timeout(Duration::from_millis(30), parent_stdin_closed(false))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn interrupted_parent_read_does_not_request_shutdown() {
        struct InterruptedRead(bool, HeldPipe);
        impl Read for InterruptedRead {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if std::mem::take(&mut self.0) {
                    Err(Error::from(ErrorKind::Interrupted))
                } else {
                    self.1.read(buffer)
                }
            }
        }
        let (parent, pipe) = mpsc::channel();
        let mut closed = parent_eof_signal(InterruptedRead(true, HeldPipe(pipe)));
        assert!(tokio::time::timeout(Duration::from_millis(30), &mut closed)
            .await
            .is_err());
        drop(parent);
        tokio::time::timeout(Duration::from_secs(1), closed)
            .await
            .unwrap()
            .unwrap();
    }
}

#[cfg(all(test, unix))]
mod process_identity_tests {
    use super::{comm_is_ledgermind, comm_is_postmaster};

    #[test]
    fn postmaster_identity_handles_proc_names_and_macos_paths_with_spaces() {
        for comm in [
            "postgres\n",
            "postmaster",
            "  /Users/Jai Name/Library/Application Support/LedgerMind/pg/bin/postgres\n",
            "/Applications/PostgreSQL 18/bin/postmaster",
        ] {
            assert_eq!(comm_is_postmaster(comm), Some(true), "{comm:?}");
        }
        for comm in [
            "postgres-backup",
            "postgresql-client",
            "/postgres/bin/python3",
            "/Users/ledgermind/postgres/tools/pg_ctl",
            "ledgermind-local",
        ] {
            assert_eq!(comm_is_postmaster(comm), Some(false), "{comm:?}");
        }
    }

    #[test]
    fn local_owner_identity_handles_paths_truncated_proc_names_and_staged_sidecars() {
        for comm in [
            "ledgermind-local\n",
            "ledgermind-loca",
            "ledgermind-mcp",
            "/Users/Jai Name/Library/Application Support/LedgerMind/bin/ledgermind-local",
            "/Applications/LedgerMind.app/Contents/MacOS/ledgermind-local",
            "/tmp/build/ledgermind-local-aarch64-apple-darwin",
            "/tmp/build/ledgermind-mcp-x86_64-unknown-linux-gnu",
        ] {
            assert_eq!(comm_is_ledgermind(comm), Some(true), "{comm:?}");
        }
        for comm in [
            "ledgermind-unrelated",
            "ledgermind-local-backup",
            "ledgermind-local-aarch64-apple-darwin-helper",
            "/Users/ledgermind-local/bin/python3",
            "postgres",
        ] {
            assert_eq!(comm_is_ledgermind(comm), Some(false), "{comm:?}");
        }
    }

    #[test]
    fn undecidable_process_output_never_proves_a_live_lock_is_stale() {
        for comm in [
            "",
            " \n",
            "?",
            "/",
            "/usr/bin/",
            "/usr/bin/.",
            "/usr/bin/..",
            "postgres\npython3",
            "/tmp/postgres\0",
            "postgres --data-directory=/tmp/data",
            "/tmp/ledgermind-local --port=8481",
            "/usr/bin/postgres -D /tmp/data",
            "/tmp/ledgermind-local --data-dir=/tmp/owner",
            "target/debug/ledgermind-local",
        ] {
            assert_eq!(comm_is_postmaster(comm), None, "{comm:?}");
            assert_eq!(comm_is_ledgermind(comm), None, "{comm:?}");
        }
    }
}
