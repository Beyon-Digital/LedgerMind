//! LedgerMind desktop shell.
//!
//! The window is a thin webview over the local runtime: on startup we spawn
//! the bundled `ledgermind-local` sidecar (embedded Postgres + media vault +
//! API + SPA), wait for its `<data>/server.json` discovery file, then navigate
//! the main window to the loopback origin. The session token is minted by the
//! SPA itself via `POST /api/v1/local/session`, so the shell needs no IPC.
//!
//! Only Copilot inference leaves the machine, and only after the user connects
//! a cloud account inside the app.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    path::PathBuf,
    process::{Child, Command},
    sync::Mutex,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use tauri::{Manager, RunEvent};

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

/// Candidates for the bundled sidecar: alongside the executable and under the
/// resource dir (bundler layouts differ per platform). In a dev workspace
/// (no bundled binaries) the caller falls back to PATH.
fn sidecar_candidates(app: &tauri::AppHandle) -> Vec<PathBuf> {
    let name = format!("ledgermind-local-{}", target_triple());
    let exe = std::env::consts::EXE_EXTENSION;
    let name = if exe.is_empty() { name } else { format!("{name}.{exe}") };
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
    roots.into_iter().map(|r| r.join(&name)).collect()
}

/// Spawn the bundled sidecar; in a dev workspace fall back to a
/// `ledgermind-local` found on PATH.
fn spawn_local(app: &tauri::AppHandle, data_dir: &std::path::Path) -> Result<Sidecar, String> {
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

    let binary = sidecar_candidates(app)
        .into_iter()
        .find(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("ledgermind-local"));

    let mut child = Command::new(&binary)
        .args(&args)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", binary.display()))?;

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
    if let Some(window) = app.get_webview_window("main") {
        let page = format!(
            "data:text/html,<h2 style=\"font-family:system-ui\">LedgerMind could not start</h2><pre>{}</pre>",
            message.replace('<', "&lt;")
        );
        if let Ok(url) = page.parse() {
            let _ = window.navigate(url);
        }
        let _ = window.show();
    }
}

fn sidecar_pid(app: &tauri::AppHandle) -> Option<u32> {
    let sidecar = app.try_state::<Sidecar>()?;
    let guard = sidecar.process.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().map(Child::id)
}

fn navigate_when_ready(app: tauri::AppHandle, data_dir: PathBuf) {
    let started = Instant::now();
    let server_file = data_dir.join("server.json");
    loop {
        if started.elapsed() > BOOT_TIMEOUT {
            show_failure(&app, "Timed out waiting for the local runtime (120s).");
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&server_file) {
            if let Some(file) = serde_json::from_str::<serde_json::Value>(&text).ok() {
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
                        origin.trim_start_matches("http://").split('/').next().unwrap_or(""),
                    )
                    .is_ok()
                    {
                        if let Some(window) = app.get_webview_window("main") {
                            if let Ok(url) = origin.parse() {
                                let _ = window.navigate(url);
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                        return;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Ask the sidecar to exit on its own (SIGTERM on unix) so it can shut the
/// embedded Postgres down cleanly; a SIGKILL orphan would leave the engine
/// mid-transaction. Windows has no graceful stdlib signal — kill() there is
/// TerminateProcess, which the sidecar's next-boot recovery handles.
fn stop_sidecar(child: &mut Child) {
    #[cfg(unix)]
    {
        use std::io::ErrorKind;
        let sent = unsafe { libc::kill(child.id() as i32, libc::SIGTERM) } == 0;
        if sent {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Ok(None) => break,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle();
            let data_dir = handle
                .path()
                .app_local_data_dir()
                .unwrap_or_else(|_| PathBuf::from("ledgermind-data"));
            std::fs::create_dir_all(&data_dir).ok();

            match spawn_local(handle, &data_dir) {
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
            std::thread::spawn(move || navigate_when_ready(h, data_dir));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit) {
                if let Some(sidecar) = app.try_state::<Sidecar>() {
                    let mut guard = sidecar.process.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(mut child) = guard.take() {
                        stop_sidecar(&mut child);
                    }
                    if let Some(drain) = sidecar.drain.lock().unwrap_or_else(|e| e.into_inner()).take()
                    {
                        let _ = drain.join();
                    }
                }
            }
        });
}
