//! The local runtime of the workspace that is open: starting its sidecar, showing
//! it once it serves, and closing it.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::{
    agent, books, keychain,
    places::{self, Place},
    sidecar_path, signin, splash, update,
};

/// This launch's secret. It reaches the two sidecars over stdin and the main
/// window through its initialization script, and nowhere else.
struct LaunchSecret(String);

fn new_secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random source: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// How long to wait for the sidecar to report a listening port before showing
/// a failure page in the window.
const BOOT_TIMEOUT: Duration = Duration::from_secs(120);

/// The sidecar while it runs.
#[derive(Default)]
pub struct Sidecar {
    process: Mutex<Option<Child>>,
    drain: Mutex<Option<JoinHandle<()>>>,
    /// Set for good by [`stop`]: whatever is still starting then must not start.
    /// Everything that stops the runtime quits or restarts the app afterwards.
    closed: AtomicBool,
}

pub fn closed(app: &AppHandle) -> bool {
    app.state::<Sidecar>().closed.load(Ordering::SeqCst)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A free loopback port for the runtime to bind. The final authority is the
/// port recorded in `server.json` (the runtime falls back to a free port if
/// this one was taken in between).
fn pick_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(8480)
}

fn resource_web_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    let dir = app.path().resource_dir().ok()?.join("web");
    dir.join("index.html").exists().then_some(dir)
}

/// `<arch>-<vendor-os>` matching the sidecar filename suffix `externalBin`
/// bundles (`ledgermind-local-<triple>[.exe]`).
fn target_triple() -> String {
    if let Some(t) = option_env!("TAURI_ENV_TARGET_TRIPLE") {
        return t.to_string();
    }
    let arch = std::env::consts::ARCH;
    match std::env::consts::OS {
        "macos" => format!("{arch}-apple-darwin"),
        "windows" => format!("{arch}-pc-windows-msvc"),
        "linux" => format!("{arch}-unknown-linux-gnu"),
        other => format!("{arch}-{other}"),
    }
}

/// Roots for the bundled sidecar: alongside the executable and under the
/// resource dir (bundler layouts differ per platform).
pub fn sidecar_roots(app: &tauri::AppHandle) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(dir) = exe_path.parent() {
            roots.push(dir.to_path_buf());
        }
    }
    if let Ok(res) = app.path().resource_dir() {
        roots.push(res.clone());
        roots.push(res.join("binaries"));
    }
    roots
}

/// The bundled runtime; in a dev workspace, one found on PATH. An installed
/// release must use its own verified runtime, never an unrelated executable.
pub fn binary(app: &AppHandle) -> Result<PathBuf, String> {
    let found = sidecar_path::find(
        &sidecar_roots(app),
        &target_triple(),
        std::env::consts::EXE_EXTENSION,
    );
    #[cfg(debug_assertions)]
    let found = found.or_else(|| Some(PathBuf::from("ledgermind-local")));
    found.ok_or_else(|| {
        "The bundled LedgerMind runtime is missing. Reinstall the desktop application.".to_string()
    })
}

/// How a child process is started on this system: without a console window, and
/// with the bundled libraries PostgreSQL needs. It is extracted under app data,
/// away from the VC runtime DLLs installed beside this executable by both NSIS
/// and MSI. Only the child and its descendants inherit the bundle's paths.
pub fn quietly(app: &AppHandle, command: &mut Command) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let path = sidecar_path::runtime_search_path(
            &sidecar_roots(app),
            std::env::var_os("PATH").as_deref(),
        )
        .map_err(|error| format!("configure bundled runtime library path: {error}"))?;
        command.env("PATH", path);
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = (app, command);
    Ok(())
}

/// The key saved sign-ins are sealed with, or `None` where there is no keychain.
fn session_key(app: &AppHandle) -> Option<String> {
    keychain::session_key(&app.config().identifier)
        .inspect_err(|error| eprintln!("the keychain cannot be used: {error}"))
        .ok()
}

/// Open a workspace on this computer. Returns at once: the keychain may ask the
/// person, and the database takes a moment.
pub fn start(app: &AppHandle, place: Place, data_dir: PathBuf) {
    let app = app.clone();
    std::thread::spawn(move || {
        let recovered = books::recover(&app, &data_dir);
        if recovered.is_ok() && places::asks_again(&app, &place) {
            return;
        }
        let opened = recovered.and_then(|()| {
            let secret = new_secret()?;
            let key = session_key(&app);
            spawn_local(&app, &data_dir, &secret, key.as_deref(), &place)?;
            app.manage(LaunchSecret(secret));
            Ok(key)
        });
        match opened {
            Ok(key) => open_when_ready(app, data_dir, key),
            Err(_) if closed(&app) => {}
            Err(error) => {
                eprintln!("{error}");
                show_failure(&app, &error);
            }
        }
    });
}

/// Open a workspace on a server.
pub async fn start_server(app: AppHandle, origin: String, data_dir: PathBuf) {
    if let Err(error) = open_server(&app, &origin) {
        show_failure(&app, &error);
        return;
    }
    let asking = app.clone();
    let key = tauri::async_runtime::spawn_blocking(move || session_key(&asking))
        .await
        .ok()
        .flatten();
    start_agent(
        &app,
        agent::Target::Server(&origin),
        key.as_deref(),
        &data_dir,
    );
    after_opening(&app);
}

/// Close the open workspace: the agent first, which must not outlive the runtime
/// it reports to. Does nothing when nothing is open.
pub fn stop(app: &AppHandle) {
    let sidecar = app.state::<Sidecar>();
    // Before either lock is taken: whoever holds one has stored its child by the
    // time it is ours, and whoever comes later sees this.
    sidecar.closed.store(true, Ordering::SeqCst);
    app.state::<agent::Agent>().stop();
    let child = lock(&sidecar.process).take();
    if let Some(mut child) = child {
        stop_sidecar(&mut child);
    }
    let drain = lock(&sidecar.drain).take();
    if let Some(drain) = drain.filter(JoinHandle::is_finished) {
        let _ = drain.join();
    }
}

fn start_agent(app: &AppHandle, target: agent::Target<'_>, key: Option<&str>, data_dir: &Path) {
    let Some(parts) = agent_parts(app) else {
        eprintln!("Copilot on this computer is unavailable: its files are missing");
        return;
    };
    if let Err(error) = agent::start(app, parts, target, key, data_dir) {
        eprintln!("{error}");
    }
}

/// The workspace is on screen: say what the last restore or removal did, and
/// look for an update.
fn after_opening(app: &AppHandle) {
    if app.state::<places::Started>().has_notice() {
        places::show(app);
    }
    update::watch(app);
}

/// Where people sign in, when the release was built with it: an installed app has
/// no environment of its own. Public values; the environment at launch wins.
const BUILT_IN: [(&str, Option<&str>); 3] = [
    (
        "LEDGERMIND_AUTH_ISSUER_URL",
        option_env!("LEDGERMIND_AUTH_ISSUER_URL"),
    ),
    (
        "LEDGERMIND_AUTH_CLIENT_ID",
        option_env!("LEDGERMIND_AUTH_CLIENT_ID"),
    ),
    (
        "LEDGERMIND_AUTH_AUDIENCE",
        option_env!("LEDGERMIND_AUTH_AUDIENCE"),
    ),
];

/// Start the sidecar and hand it the launch secret and the keychain key.
fn spawn_local(
    app: &AppHandle,
    data_dir: &Path,
    secret: &str,
    key: Option<&str>,
    place: &Place,
) -> Result<(), String> {
    let mut args = vec![
        "--data-dir".to_string(),
        data_dir.to_string_lossy().to_string(),
        "--port".to_string(),
        pick_port().to_string(),
    ];
    if let Some(web) = resource_web_dir(app) {
        args.push("--web-dir".to_string());
        args.push(web.to_string_lossy().to_string());
    }

    let binary = binary(app)?;
    let mut command = Command::new(&binary);
    command
        .args(&args)
        .env("LEDGERMIND_PARENT_STDIN", "1")
        .env("LEDGERMIND_LAUNCH_STDIN", "1")
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if key.is_some() {
        command.env("LEDGERMIND_SESSION_KEY_STDIN", "1");
    }
    command.envs(place.runtime_env());
    for (name, value) in BUILT_IN {
        // A build variable nobody set can arrive as an empty one.
        let value = value.filter(|value| !value.is_empty());
        if let (Some(value), None) = (value, std::env::var_os(name)) {
            command.env(name, value);
        }
    }
    quietly(app, &mut command)?;
    // Held until the child is stored, so that `stop` finds it or it never runs:
    // a runtime must not open a folder whose books are being moved.
    let sidecar = app.state::<Sidecar>();
    let mut process = lock(&sidecar.process);
    if sidecar.closed.load(Ordering::SeqCst) {
        return Err("The app is closing.".to_string());
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", binary.display()))?;

    // The launch secret is the first line of the pipe whose EOF stops the child,
    // the key for saved sign-ins the second.
    let handed = child.stdin.as_mut().map(|stdin| {
        writeln!(stdin, "{secret}")?;
        if let Some(key) = key {
            writeln!(stdin, "{key}")?;
        }
        stdin.flush()
    });
    if !matches!(handed, Some(Ok(()))) {
        let _ = child.kill();
        return Err("could not hand the local runtime its launch secret".to_string());
    }

    // Drain stderr on a thread so a chatty sidecar cannot stall on a full
    // pipe buffer.
    let drain = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            for line in BufReader::new(err).lines() {
                match line {
                    Ok(line) => eprintln!("[ledgermind-local] {line}"),
                    Err(_) => break,
                }
            }
        })
    });

    *process = Some(child);
    drop(process);
    *lock(&sidecar.drain) = drain;
    Ok(())
}

pub fn show_failure(app: &tauri::AppHandle, message: &str) {
    // Set as text, never as markup: the message can carry paths and errors.
    let text = serde_json::to_string(&format!("LedgerMind could not start\n\n{message}"))
        .unwrap_or_else(|_| "\"LedgerMind could not start\"".to_string());
    let script = format!(
        "window.addEventListener('DOMContentLoaded', () => {{ \
           const pre = document.createElement('pre'); pre.textContent = {text}; \
           pre.style.cssText = 'white-space:pre-wrap;padding:24px;font:14px system-ui'; \
           document.body.replaceChildren(pre); }});"
    );
    let built = WebviewWindowBuilder::new(app, "failure", WebviewUrl::App("index.html".into()))
        .title("LedgerMind")
        .inner_size(720.0, 420.0)
        .initialization_script(script)
        .build();
    match built {
        // Only once there is another window: closing the last one quits.
        Ok(_) => splash::close(app),
        Err(error) => eprintln!("{message} (and no window could show it: {error})"),
    }
}

/// Adds the launch secret to the session request on exactly the runtime's
/// origin, and to nothing else.
fn session_script(origin: &str, secret: &str) -> String {
    let origin = serde_json::to_string(origin).unwrap_or_default();
    let secret = serde_json::to_string(secret).unwrap_or_default();
    format!(
        r#"(() => {{
  const origin = {origin};
  if (window.location.origin !== origin) return;
  const secret = {secret};
  const send = window.fetch.bind(window);
  window.fetch = (input, init) => {{
    const url = new URL(input instanceof Request ? input.url : String(input), window.location.href);
    if (url.origin !== origin || url.pathname !== "/api/v1/local/session") return send(input, init);
    const headers = new Headers(init && init.headers);
    headers.set("x-ledgermind-launch", secret);
    return send(input, {{ ...init, headers }});
  }};
}})();"#
    )
}

fn open_main(app: &tauri::AppHandle, origin: &str, secret: &str) -> Result<(), String> {
    let url: tauri::Url = origin.parse().map_err(|e| format!("bad origin: {e}"))?;
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("LedgerMind")
        .inner_size(1320.0, 860.0)
        .min_inner_size(960.0, 640.0)
        .center()
        .initialization_script(session_script(origin, secret))
        .initialization_script(places::web_script(
            origin,
            Some(&places::Places::load(&app.state::<places::Started>().root)),
            signin::link(app),
        ))
        .on_navigation(places::intercept(app.clone(), origin.to_string(), true));
    splash::hold(window, origin)
        .build()
        .map(|_| ())
        .map_err(|e| format!("open the main window: {e}"))
}

/// Show a server's web app in the main window. It gets no launch secret and,
/// like the local one, no IPC.
fn open_server(app: &tauri::AppHandle, origin: &str) -> Result<(), String> {
    let url: tauri::Url = format!("{origin}/app/home")
        .parse()
        .map_err(|e| format!("bad address: {e}"))?;
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("LedgerMind")
        .inner_size(1320.0, 860.0)
        .min_inner_size(960.0, 640.0)
        .center()
        .initialization_script(places::web_script(origin, None, signin::link(app)))
        .on_navigation(places::intercept(app.clone(), origin.to_string(), false));
    splash::hold(window, origin)
        .build()
        .map(|_| ())
        .map_err(|e| format!("open window: {e}"))
}

/// The bundled Node, or (debug builds only) the developer's own.
pub fn node(app: &AppHandle) -> Option<PathBuf> {
    let found = sidecar_path::find_named(
        &sidecar_roots(app),
        "ledgermind-agent-node",
        &target_triple(),
        std::env::consts::EXE_EXTENSION,
    );
    #[cfg(debug_assertions)]
    let found = found.or_else(|| Some(PathBuf::from("node")));
    found
}

/// The agent host's parts: the bundled ones, or (debug builds only) the
/// workspace's own build and tools.
fn agent_parts(app: &tauri::AppHandle) -> Option<agent::Parts> {
    let roots = sidecar_roots(app);
    let find = |name: &str| {
        sidecar_path::find_named(
            &roots,
            name,
            &target_triple(),
            std::env::consts::EXE_EXTENSION,
        )
    };
    let agent_browser = find("agent-browser");
    let script = app
        .path()
        .resource_dir()
        .ok()
        .map(|dir| dir.join("agent-host/agent-host.mjs"))
        .filter(|path| path.is_file());
    #[cfg(debug_assertions)]
    let (agent_browser, script) = {
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        (
            agent_browser.or_else(|| Some(PathBuf::from("agent-browser"))),
            script.or_else(|| {
                Some(workspace.join("packages/agent-host/dist/agent-host.mjs"))
                    .filter(|path| path.is_file())
            }),
        )
    };
    Some(agent::Parts {
        node: node(app)?,
        script: script?,
        agent_browser: agent_browser?,
    })
}

fn sidecar_pid(app: &tauri::AppHandle) -> Option<u32> {
    lock(&app.state::<Sidecar>().process)
        .as_ref()
        .map(Child::id)
}

/// The sidecar ended by itself; waiting longer would not help.
fn sidecar_ended(app: &AppHandle) -> bool {
    lock(&app.state::<Sidecar>().process)
        .as_mut()
        .is_some_and(|child| matches!(child.try_wait(), Ok(Some(_))))
}

fn open_when_ready(app: tauri::AppHandle, data_dir: PathBuf, key: Option<String>) {
    let started = Instant::now();
    let server_file = data_dir.join("server.json");
    loop {
        if closed(&app) {
            return;
        }
        if started.elapsed() > BOOT_TIMEOUT {
            show_failure(&app, "Timed out waiting for the local runtime (120s).");
            return;
        }
        if sidecar_ended(&app) {
            show_failure(
                &app,
                "The local runtime stopped while it was opening your books.",
            );
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&server_file) {
            if let Ok(file) = serde_json::from_str::<serde_json::Value>(&text) {
                // A stale server.json from a crashed run could name a reused
                // port — only trust the record our own sidecar published.
                let from_this_sidecar = file
                    .get("pid")
                    .and_then(|v| v.as_u64())
                    .map(|pid| Some(pid as u32) == sidecar_pid(&app))
                    .unwrap_or(false);
                let origin = file
                    .get("origin")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                if let (true, Some(origin)) = (from_this_sidecar, origin) {
                    // Give the listener a beat to accept connections before we
                    // hand the URL to the webview.
                    if std::net::TcpStream::connect(
                        origin
                            .trim_start_matches("http://")
                            .split('/')
                            .next()
                            .unwrap_or(""),
                    )
                    .is_ok()
                    {
                        let secret = app.state::<LaunchSecret>().0.clone();
                        if let Err(error) = open_main(&app, &origin, &secret) {
                            show_failure(&app, &error);
                            return;
                        }
                        if closed(&app) {
                            // `stop` came while the window was being made.
                            if let Some(window) = app.get_webview_window("main") {
                                let _ = window.destroy();
                            }
                            return;
                        }
                        let target = agent::Target::Local {
                            origin: &origin,
                            secret: &secret,
                        };
                        start_agent(&app, target, key.as_deref(), &data_dir);
                        after_opening(&app);
                        return;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

pub fn wait_for_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            _ => return false,
        }
    }
}

/// Closing the shell's owned stdin pipe requests graceful shutdown on every
/// OS, including Windows. The runtime drains its worker before stopping PG.
/// Bounded OS termination remains a fallback for an unresponsive sidecar.
fn stop_sidecar(child: &mut Child) {
    drop(child.stdin.take());
    if wait_for_exit(child, Duration::from_secs(15)) {
        return;
    }
    #[cfg(unix)]
    {
        let sent = unsafe { libc::kill(child.id() as i32, libc::SIGTERM) } == 0;
        if sent && wait_for_exit(child, Duration::from_secs(3)) {
            return;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(mut taskkill) = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            if !wait_for_exit(&mut taskkill, Duration::from_secs(5)) {
                let _ = taskkill.kill();
                let _ = wait_for_exit(&mut taskkill, Duration::from_secs(2));
            }
        }
    }
    let _ = child.kill();
    if !wait_for_exit(child, Duration::from_secs(5)) {
        eprintln!("the local runtime did not exit after forced termination");
    }
}
