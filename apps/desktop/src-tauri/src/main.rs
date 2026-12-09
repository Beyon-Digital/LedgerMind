//! LedgerMind desktop shell.
//!
//! The main window is a thin webview over the local runtime: on startup we
//! show the [`splash`] screen, spawn the bundled `ledgermind-local` sidecar
//! (embedded Postgres + media vault + API + SPA), wait for its
//! `<data>/server.json` discovery file, then open the main window on the
//! loopback origin. The SPA mints its own session
//! token; an initialization script adds this launch's secret to that one
//! request (ADR-0016 §6). The main window is granted no IPC.
//!
//! The agent host sidecar and the "Copilot on this computer" window, which can
//! act on the machine with the person's approval, live in [`agent`].
//!
//! The app opens one workspace at a time ([`places`]): one kept on this computer,
//! or a LedgerMind server, in which case no local runtime starts, the main window
//! shows the server and the agent signs in to it.
//!
//! Running on this computer, only Copilot inference leaves the machine, and only
//! after the person connects a model inside the app (the agent's browser and
//! approved commands also reach wherever the person lets them).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    io::Write,
    path::PathBuf,
    process::{Child, Command},
    sync::Mutex,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

mod agent;
mod places;
mod sidecar_path;
mod splash;

const OPEN_COPILOT: &str = "open-copilot";
const MANAGE_WORKSPACES: &str = "manage-workspaces";
/// A menu item that switches to the workspace named after the colon.
const SWITCH_TO: &str = "switch-to:";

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

struct Sidecar {
    process: Mutex<Option<Child>>,
    drain: Mutex<Option<JoinHandle<()>>>,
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
fn sidecar_roots(app: &tauri::AppHandle) -> Vec<PathBuf> {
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

/// Spawn the bundled sidecar; in a dev workspace fall back to a
/// `ledgermind-local` found on PATH.
fn spawn_local(
    app: &tauri::AppHandle,
    data_dir: &std::path::Path,
    secret: &str,
    name: Option<&str>,
) -> Result<Sidecar, String> {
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

    let roots = sidecar_roots(app);
    let binary = sidecar_path::find(&roots, &target_triple(), std::env::consts::EXE_EXTENSION);
    // An installed release must use its own verified runtime, never an
    // unrelated executable from PATH. Keep PATH convenient for local dev.
    #[cfg(debug_assertions)]
    let binary = binary.unwrap_or_else(|| PathBuf::from("ledgermind-local"));
    #[cfg(not(debug_assertions))]
    let binary = binary.ok_or_else(|| {
        "The bundled LedgerMind runtime is missing. Reinstall the desktop application.".to_string()
    })?;

    let mut command = Command::new(&binary);
    command
        .args(&args)
        .env("LEDGERMIND_PARENT_STDIN", "1")
        .env("LEDGERMIND_LAUNCH_STDIN", "1")
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(name) = name {
        command.env("LEDGERMIND_WORKSPACE_NAME", name);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // PostgreSQL is extracted under app data, away from the VC runtime
        // DLLs installed beside this executable by both NSIS and MSI. Only
        // this child and its descendants inherit the trusted bundle paths.
        let path = sidecar_path::runtime_search_path(&roots, std::env::var_os("PATH").as_deref())
            .map_err(|error| format!("configure bundled runtime library path: {error}"))?;
        command.env("PATH", path);
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", binary.display()))?;

    // The launch secret is the first line of the pipe whose EOF stops the child.
    let handed = child
        .stdin
        .as_mut()
        .map(|stdin| writeln!(stdin, "{secret}").and_then(|()| stdin.flush()));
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

    Ok(Sidecar {
        process: Mutex::new(Some(child)),
        drain: Mutex::new(drain),
    })
}

fn show_failure(app: &tauri::AppHandle, message: &str) {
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
        ))
        .on_navigation(places::intercept(app.clone(), true));
    splash::hold(window, origin)
        .build()
        .map(|_| ())
        .map_err(|e| format!("open the main window: {e}"))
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
    let node = find("ledgermind-agent-node");
    let agent_browser = find("agent-browser");
    let script = app
        .path()
        .resource_dir()
        .ok()
        .map(|dir| dir.join("agent-host/agent-host.mjs"))
        .filter(|path| path.is_file());
    #[cfg(debug_assertions)]
    let (node, agent_browser, script) = {
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        (
            node.or_else(|| Some(PathBuf::from("node"))),
            agent_browser.or_else(|| Some(PathBuf::from("agent-browser"))),
            script.or_else(|| {
                Some(workspace.join("packages/agent-host/dist/agent-host.mjs"))
                    .filter(|path| path.is_file())
            }),
        )
    };
    Some(agent::Parts {
        node: node?,
        script: script?,
        agent_browser: agent_browser?,
    })
}

fn sidecar_pid(app: &tauri::AppHandle) -> Option<u32> {
    let sidecar = app.try_state::<Sidecar>()?;
    let guard = sidecar.process.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().map(Child::id)
}

fn open_when_ready(app: tauri::AppHandle, data_dir: PathBuf) {
    let started = Instant::now();
    let server_file = data_dir.join("server.json");
    loop {
        if started.elapsed() > BOOT_TIMEOUT {
            show_failure(&app, "Timed out waiting for the local runtime (120s).");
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
                        match agent_parts(&app) {
                            Some(parts) => {
                                let target = agent::Target::Local {
                                    origin: &origin,
                                    secret: &secret,
                                };
                                if let Err(error) = agent::start(&app, parts, target, &data_dir) {
                                    eprintln!("{error}");
                                }
                            }
                            None => eprintln!(
                                "Copilot on this computer is unavailable: its files are missing"
                            ),
                        }
                        return;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> bool {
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

/// The platform data directory, or `LEDGERMIND_DATA_DIR` (portable runs and
/// tests), the same override the runtime and the MCP binary honour.
fn data_directory(app: &tauri::AppHandle) -> PathBuf {
    std::env::var_os("LEDGERMIND_DATA_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            app.path()
                .app_local_data_dir()
                .unwrap_or_else(|_| PathBuf::from("ledgermind-data"))
        })
}

fn build_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    let open = MenuItem::with_id(
        app,
        OPEN_COPILOT,
        "Open Copilot on this computer",
        true,
        Some("CmdOrCtrl+Shift+K"),
    )?;
    menu.append(&Submenu::with_items(app, "Copilot", true, &[&open])?)?;
    let list = places::Places::load(&data_directory(app));
    let workspaces = Submenu::new(app, "Workspaces", true)?;
    for place in &list.places {
        workspaces.append(&CheckMenuItem::with_id(
            app,
            format!("{SWITCH_TO}{}", place.id),
            &place.name,
            true,
            place.id == list.current,
            None::<&str>,
        )?)?;
    }
    workspaces.append(&PredefinedMenuItem::separator(app)?)?;
    workspaces.append(&MenuItem::with_id(
        app,
        MANAGE_WORKSPACES,
        "Manage workspaces…",
        true,
        None::<&str>,
    )?)?;
    menu.append(&workspaces)?;
    Ok(menu)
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
        .initialization_script(places::web_script(origin, None))
        .on_navigation(places::intercept(app.clone(), false));
    splash::hold(window, origin)
        .build()
        .map(|_| ())
        .map_err(|e| format!("open window: {e}"))
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(agent::Agent::default())
        .invoke_handler(tauri::generate_handler![
            agent::agent_request,
            agent::agent_state,
            agent::agent_pick_folder,
            agent::agent_pick_import,
            places::places_get,
            places::places_switch,
            places::places_add_local,
            places::places_add_server,
            places::places_remove,
        ])
        .on_window_event(|window, event| {
            // Closing the splash screen means "never mind": quit.
            if window.label() == splash::LABEL
                && matches!(event, WindowEvent::CloseRequested { .. })
            {
                window.app_handle().exit(0);
            }
        })
        .menu(build_menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN_COPILOT => agent::show(app),
            MANAGE_WORKSPACES => places::show(app),
            id => {
                if let Some(place) = id.strip_prefix(SWITCH_TO) {
                    if let Err(error) = places::switch_to(app, place) {
                        eprintln!("{error}");
                    }
                }
            }
        })
        .setup(|app| {
            let handle = app.handle();
            if let Err(error) = splash::open(handle) {
                eprintln!("could not open the splash screen: {error}");
            }
            let root = data_directory(handle);
            let list = places::Places::load(&root);
            let place = list.current().clone();
            let data_dir = places::directory(&root, &place.id);
            std::fs::create_dir_all(&data_dir).ok();
            let unreachable = place
                .server
                .as_deref()
                .is_some_and(|origin| !places::reachable(origin));
            app.manage(places::Started {
                root,
                places: list,
                unreachable,
            });
            if let Some(origin) = place.server {
                let h = handle.clone();
                // Off the main thread, so a window is up before the splash goes:
                // closing the last window would quit.
                tauri::async_runtime::spawn(async move {
                    if unreachable {
                        // This window is the way back from a server that does
                        // not answer.
                        places::show(&h);
                        let closing = h.clone();
                        let _ = h.run_on_main_thread(move || splash::close(&closing));
                        return;
                    }
                    if let Err(error) = open_server(&h, &origin) {
                        show_failure(&h, &error);
                        return;
                    }
                    match agent_parts(&h) {
                        Some(parts) => {
                            let target = agent::Target::Server(&origin);
                            if let Err(error) = agent::start(&h, parts, target, &data_dir) {
                                eprintln!("{error}");
                            }
                        }
                        None => eprintln!(
                            "Copilot on this computer is unavailable: its files are missing"
                        ),
                    }
                });
                return Ok(());
            }
            let secret = new_secret()?;
            app.manage(LaunchSecret(secret.clone()));

            // The first workspace keeps the runtime's own name for it.
            let name = (place.id != "this-computer").then_some(place.name.as_str());
            match spawn_local(handle, &data_dir, &secret, name) {
                Ok(sidecar) => {
                    app.manage(sidecar);
                }
                Err(e) => {
                    eprintln!("{e}");
                    let h = handle.clone();
                    tauri::async_runtime::spawn(async move {
                        show_failure(&h, &e);
                    });
                }
            }

            let h = handle.clone();
            std::thread::spawn(move || open_when_ready(h, data_dir));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit) {
                // The agent first: it must not outlive the runtime it reports to.
                app.state::<agent::Agent>().stop();
                if let Some(sidecar) = app.try_state::<Sidecar>() {
                    let mut guard = sidecar.process.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(mut child) = guard.take() {
                        stop_sidecar(&mut child);
                    }
                    if let Some(drain) = sidecar
                        .drain
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take()
                    {
                        if drain.is_finished() {
                            let _ = drain.join();
                        }
                    }
                }
            }
        });
}
