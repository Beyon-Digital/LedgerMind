//! The agent host sidecar and the window that supervises it (ADR-0016 §3).
//!
//! The window is bundled with the app and is the only webview granted these
//! commands: the web app in the main window, and any page the agent visits, can
//! reach none of them. Folders and import files come only from the system file
//! picker, so nothing a webview says can widen what the agent reads.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;

pub const WINDOW: &str = "copilot";
const REPLY_TIMEOUT: Duration = Duration::from_secs(180);

/// Requests the window may send as written. Folder and import paths are not
/// among them: those go through the file picker commands below.
const FROM_WINDOW: &[&str] = &[
    "send",
    "newTask",
    "stop",
    "approve",
    "deny",
    "removeFolder",
    "addSite",
    "removeSite",
    "addViewOnly",
    "removeViewOnly",
    "setMcpAccess",
    "setSchedule",
    "deleteSchedule",
    "commitImport",
    "dismissImport",
    "signIn",
    "signOut",
    "chooseWorkspace",
    "connectModel",
    "disconnectModel",
];

#[derive(Default)]
struct Shared {
    pending: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    state: Mutex<Option<Value>>,
}

#[derive(Default)]
pub struct Agent {
    process: Mutex<Option<Child>>,
    input: Mutex<Option<ChildStdin>>,
    shared: Arc<Shared>,
    next_id: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the sidecar is made of.
pub struct Parts {
    pub node: PathBuf,
    pub script: PathBuf,
    pub agent_browser: PathBuf,
}

/// Where the host does its work.
pub enum Target<'a> {
    /// The runtime on this computer, with this launch's secret.
    Local { origin: &'a str, secret: &'a str },
    /// A LedgerMind server, which the person signs in to.
    Server(&'a str),
}

/// Start the host. The launch secret and the keychain key go over stdin only.
pub fn start(
    app: &AppHandle,
    parts: Parts,
    target: Target<'_>,
    session_key: Option<&str>,
    data_dir: &std::path::Path,
) -> Result<(), String> {
    let mut command = Command::new(&parts.node);
    command
        .arg(&parts.script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let agent = app.state::<Agent>();
    // Held until the child is stored, so that `stop` finds it or it never runs.
    let mut process = lock(&agent.process);
    if crate::runtime::closed(app) {
        return Err("The app is closing.".to_string());
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("start the agent host: {e}"))?;
    let mut input = child.stdin.take().ok_or("the agent host has no stdin")?;
    let mut start = json!({
        "type": "start",
        "dataDir": data_dir,
        "agentBrowser": parts.agent_browser,
        "sessionKey": session_key,
    });
    match target {
        Target::Local { origin, secret } => {
            start["origin"] = origin.into();
            start["launchSecret"] = secret.into();
        }
        Target::Server(server) => start["server"] = server.into(),
    }
    writeln!(input, "{start}").map_err(|e| format!("start the agent host: {e}"))?;
    let output = child.stdout.take().ok_or("the agent host has no stdout")?;

    *lock(&agent.input) = Some(input);
    *process = Some(child);
    drop(process);
    let shared = Arc::clone(&agent.shared);
    let handle = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            receive(&handle, &shared, message);
        }
        lock(&shared.pending).clear();
    });
    Ok(())
}

fn receive(app: &AppHandle, shared: &Shared, message: Value) {
    if let Some(event) = message.get("event").and_then(Value::as_str) {
        match event {
            "state" => {
                let data = message.get("data").cloned().unwrap_or(Value::Null);
                *lock(&shared.state) = Some(data.clone());
                let _ = app.emit_to(WINDOW, "agent-state", data);
            }
            "attention" => show(app),
            "yield" => set_hidden(app, true),
            "restore" => set_hidden(app, false),
            "fatal" => eprintln!("[agent-host] {}", message["data"]),
            _ => {}
        }
        return;
    }
    if let Some(id) = message.get("id").and_then(Value::as_u64) {
        if let Some(reply) = lock(&shared.pending).remove(&id) {
            let _ = reply.send(message);
        }
    }
}

/// Get out of the way while the agent reads or drives the screen, so it never
/// sees or clicks its own approval card.
fn set_hidden(app: &AppHandle, hidden: bool) {
    #[cfg(target_os = "macos")]
    {
        let _ = if hidden { app.hide() } else { app.show() };
    }
    #[cfg(not(target_os = "macos"))]
    for window in app.webview_windows().values() {
        let _ = if hidden {
            window.minimize()
        } else {
            window.unminimize()
        };
    }
}

/// Open or focus the supervising window.
pub fn show(app: &AppHandle) {
    let handle = app.clone();
    // Window creation must not run on the thread that is reading the pipe.
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(WINDOW) {
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        let built =
            WebviewWindowBuilder::new(&handle, WINDOW, WebviewUrl::App("agent/index.html".into()))
                .title("Copilot on this computer")
                .inner_size(480.0, 780.0)
                .min_inner_size(380.0, 560.0)
                // This window can drive the agent: it never leaves its own page,
                // whatever a reply or a file it shows might link to.
                .on_navigation(bundled)
                .build();
        if let Err(error) = built {
            eprintln!("could not open the Copilot window: {error}");
        }
    });
}

impl Agent {
    fn call(&self, method: &str, params: Value) -> Result<mpsc::Receiver<Value>, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = mpsc::channel();
        lock(&self.shared.pending).insert(id, sender);
        let mut input = lock(&self.input);
        let input = input.as_mut().ok_or("Copilot is not running yet.")?;
        let request = json!({"id": id, "method": method, "params": params});
        writeln!(input, "{request}").map_err(|_| "Copilot stopped unexpectedly.".to_string())?;
        Ok(receiver)
    }

    /// Close the pipe, which asks the host to finish, then make sure it did.
    pub fn stop(&self) {
        // The process first: `start` holds it until the input is stored too.
        let child = lock(&self.process).take();
        drop(lock(&self.input).take());
        if let Some(mut child) = child {
            if !crate::runtime::wait_for_exit(&mut child, Duration::from_secs(5)) {
                let _ = child.kill();
                let _ = crate::runtime::wait_for_exit(&mut child, Duration::from_secs(2));
            }
        }
    }
}

/// Content that ships inside the app.
pub(crate) fn bundled(url: &tauri::Url) -> bool {
    url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost")
}

/// Only the bundled window, and only while it is showing bundled content.
fn require_window(window: &WebviewWindow) -> Result<(), String> {
    let bundled = window.url().map(|url| bundled(&url)).unwrap_or(false);
    if window.label() == WINDOW && bundled {
        Ok(())
    } else {
        Err("not allowed".to_string())
    }
}

async fn reply(app: AppHandle, method: &'static str, params: Value) -> Result<Value, String> {
    let receiver = app.state::<Agent>().call(method, params)?;
    let answer = tauri::async_runtime::spawn_blocking(move || receiver.recv_timeout(REPLY_TIMEOUT))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "Copilot did not answer.".to_string())?;
    if answer["ok"] == Value::Bool(true) {
        Ok(answer["result"].clone())
    } else {
        Err(answer["error"]
            .as_str()
            .unwrap_or("That did not work.")
            .to_string())
    }
}

#[tauri::command]
pub async fn agent_request(
    app: AppHandle,
    window: WebviewWindow,
    method: String,
    params: Value,
) -> Result<Value, String> {
    require_window(&window)?;
    let method = FROM_WINDOW
        .iter()
        .copied()
        .find(|m| *m == method)
        .ok_or("not allowed")?;
    reply(app, method, params).await
}

#[tauri::command]
pub fn agent_state(app: AppHandle, window: WebviewWindow) -> Result<Option<Value>, String> {
    require_window(&window)?;
    Ok(lock(&app.state::<Agent>().shared.state).clone())
}

#[tauri::command]
pub async fn agent_pick_folder(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_window(&window)?;
    let picker = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        picker
            .dialog()
            .file()
            .set_title("Pick a folder Copilot may work in")
            .blocking_pick_folder()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(());
    };
    reply(app, "addFolder", json!({"path": path})).await?;
    Ok(())
}

#[tauri::command]
pub async fn agent_pick_import(
    app: AppHandle,
    window: WebviewWindow,
    source: String,
    role: String,
) -> Result<(), String> {
    require_window(&window)?;
    let picker = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        picker
            .dialog()
            .file()
            .set_title("Pick the export file")
            .add_filter("Exports", &["csv", "xml", "txt"])
            .blocking_pick_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(());
    };
    reply(
        app,
        "previewImport",
        json!({"path": path, "source": source, "role": role}),
    )
    .await?;
    Ok(())
}
