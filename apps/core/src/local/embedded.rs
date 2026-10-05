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
#[derive(Debug, Default, Clone)]
pub struct LocalOptions {
    /// `LEDGERMIND_DATA_DIR` override (tests should always pass one).
    pub data_dir: Option<PathBuf>,
    /// `LEDGERMIND_WEB_DIR` override; falls back to `<exe>/../web` then
    /// `<data>/web`.
    pub web_dir: Option<PathBuf>,
    /// `LEDGERMIND_LOCAL_PORT` override; 0 picks a free port.
    pub port: Option<u16>,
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
}

impl LocalRuntime {
    /// Graceful stop — the embedded engine writes its final checkpoint.
    pub async fn shutdown(self) {
        let _ = self.pg.stop().await;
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
    let data_dir = options
        .data_dir
        .clone()
        .unwrap_or_else(super::data_dir)
        .canonicalize()
        .unwrap_or_else(|_| options.data_dir.clone().unwrap_or_else(super::data_dir));
    std::fs::create_dir_all(&data_dir)?;
    // Propagate the resolved dir so MCP/copilot tool paths (e.g. OCR model
    // materialization) share it even when it came from --data-dir rather
    // than the env var.
    std::env::set_var(super::DATA_DIR_ENV, &data_dir);
    let media_root = data_dir.join("media");
    std::fs::create_dir_all(&media_root)?;
    std::fs::create_dir_all(data_dir.join("pg"))?;
    std::fs::create_dir_all(data_dir.join("pg/socket"))?;

    // The perimeter resolves legacy HS256 through this env — populate it
    // BEFORE any pool opens so a token minted at boot verifies for the whole
    // run. Honors a caller-provided secret (tests pin one).
    if std::env::var(crate::auth::JWT_SIGNING_SECRET_ENV).is_err() {
        let secret = super::ensure_signing_secret(&data_dir)?;
        std::env::set_var(crate::auth::JWT_SIGNING_SECRET_ENV, secret);
    } else {
        // Keep the file in sync so later runs recover the same secret.
        let _ = super::ensure_signing_secret(&data_dir);
    }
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
            .installation_dir(pg_dir.join("install"))
            .data_dir(pg_dir.join("data"))
            .password_file(pg_dir.join(".pgpass"))
            .socket_dir(pg_dir.join("socket"))
            .config("listen_addresses", "127.0.0.1")
            // Zonky's repo URL resolves to the maven provider — binaries come
            // from repo1.maven.org, so no GitHub API token or rate limit.
            .releases_url("https://github.com/zonkyio/embedded-postgres-binaries")
            .build(),
    );
    tracing::info!(data_dir = %data_dir.display(), port = pg_port, "starting embedded postgres");
    pg.setup()
        .await
        .map_err(|e| LocalError::Postgres(format!("setup failed: {e}")))?;
    pg.start()
        .await
        .map_err(|e| LocalError::Postgres(format!("start failed: {e}")))?;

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
    });
    Ok(LocalRuntime {
        ctx,
        registry,
        worker_principal,
        pg,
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
    if let Some(row) = registry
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
        return uuid::Uuid::parse_str(&raw)
            .map_err(|e| LocalError::Db(format!("worker sp uuid: {e}")));
    }
    let sp = crate::finance::identity::register_service_principal(
        registry,
        actor,
        mapped.entity_id,
        "local-worker",
        &super::local_scopes(),
        "local://embedded-worker",
        None,
    )
    .await
    .map_err(|e| LocalError::Db(format!("worker sp register: {e}")))?;
    Ok(sp.id)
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

/// Boot + serve until SIGTERM/SIGINT, then stop the embedded engine.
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
    let app = crate::app_router_local(Some(Arc::clone(&runtime.registry)), Arc::clone(&ctx));

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| LocalError::Config(format!("bind 127.0.0.1:{port}: {e}")))?;
    write_server_file(&ctx.data_dir, port, std::process::id())?;
    tracing::info!(origin = %format!("http://127.0.0.1:{port}"), "local ledgermind serving");

    // HC05 — the embedded runtime runs its own supervised finance worker:
    // local queues are never inert. Same `jobs::standard_host`
    // composition as the hosted `core-worker` fleet; one process means
    // claim-worker identity can equal the host id.
    let worker_id = format!("local-worker-{}", std::process::id());
    let worker = crate::finance::jobs::standard_host(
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
            tenant_refresh_ms: 60_000,
            tenant_allowlist: None,
            schema_epoch: crate::finance::jobs::host::WORKER_SCHEMA_EPOCH,
        },
        &[],
    )
    .spawn();

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    clear_server_file(&ctx.data_dir);
    // Draining order: flip the token (stop claiming), let the in-flight
    // row finalize (join), THEN stop the engine — never the reverse.
    worker.shutdown();
    match worker.join().await {
        Ok(summary) => tracing::info!(
            passes = summary.passes,
            tenants_served = summary.tenants_served,
            "local finance worker stopped"
        ),
        Err(e) => tracing::warn!("local finance worker join: {e}"),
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
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("local shutdown signal received");
}
