//! Backing up, restoring, exporting and removing the books on this computer.
//!
//! The work itself is `books/` beside this folder, a script the bundled Node
//! runs with the workspace's own PostgreSQL programs. This module decides what
//! it may touch: files come only from the system's file picker, folders only
//! from the list of workspaces, and only the bundled window can ask.
//!
//! A restore is prepared beside the books in use, which stay open meanwhile.
//! They are closed only for the last step, a handful of renames; the app then
//! restarts into the result and says how it went.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::{
    places::{self, Place, Places, Started},
    runtime,
};

const EXTENSION: &str = "lmbackup";
/// Written while books change places (`books/swap.ts`).
pub const JOURNAL: &str = "books-swap.json";

/// One piece of work at a time; nothing is switched, closed or updated under it.
#[derive(Default)]
pub struct Busy(pub AtomicBool);

/// The backup the person picked and has been told about.
#[derive(Default)]
pub struct Picked(Mutex<Option<PathBuf>>);

struct Hold(AppHandle);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.state::<Busy>().0.store(false, Ordering::SeqCst);
    }
}

fn hold(app: &AppHandle) -> Result<Hold, String> {
    if app.state::<Busy>().0.swap(true, Ordering::SeqCst) {
        return Err("Wait for the backup or restore to finish.".to_string());
    }
    Ok(Hold(app.clone()))
}

pub fn busy(app: &AppHandle) -> bool {
    app.state::<Busy>().0.load(Ordering::SeqCst)
}

fn parts(app: &AppHandle) -> Option<(PathBuf, PathBuf)> {
    let script = app
        .path()
        .resource_dir()
        .ok()
        .map(|dir| dir.join("books/books.mjs"))
        .filter(|path| path.is_file());
    #[cfg(debug_assertions)]
    let script = script.or_else(|| {
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("books/books.mjs"))
            .filter(|path| path.is_file())
    });
    Some((runtime::node(app)?, script?))
}

/// Run one request and wait for its answer; progress goes to the window. The
/// pipe stays open until then: closing it tells the script to give up.
fn tool(app: &AppHandle, request: &Value) -> Result<Value, String> {
    let (node, script) = parts(app).ok_or(
        "This installation is missing its backup tool. Reinstall the desktop application.",
    )?;
    let mut command = Command::new(node);
    command
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    runtime::quietly(app, &mut command)?;
    let failed = |error: std::io::Error| format!("The backup tool could not run: {error}");
    let mut child = command.spawn().map_err(failed)?;
    let mut input = child.stdin.take().ok_or("The backup tool has no input.")?;
    let output = child
        .stdout
        .take()
        .ok_or("The backup tool has no output.")?;
    writeln!(input, "{request}").map_err(failed)?;
    let mut answer = None;
    for line in BufReader::new(output).lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(step) = message["progress"].as_str() {
            let _ = app.emit_to(places::WINDOW, "books-progress", step);
        } else {
            answer = Some(message);
        }
    }
    drop(input);
    let _ = child.wait();
    result(answer)
}

fn result(answer: Option<Value>) -> Result<Value, String> {
    let Some(answer) = answer else {
        return Err("The work stopped before it was finished.".to_string());
    };
    if answer["ok"] == Value::Bool(true) {
        Ok(answer["result"].clone())
    } else {
        Err(answer["error"]
            .as_str()
            .unwrap_or("That did not work.")
            .to_string())
    }
}

/// Before the books are opened: finish or undo a change of books that was cut
/// off, for example by a power cut.
pub fn recover(app: &AppHandle, data_dir: &Path) -> Result<(), String> {
    if !data_dir.join(JOURNAL).exists() {
        return Ok(());
    }
    // The window can already ask for a restore, which reads the same journal.
    let _hold = hold(app)?;
    tool(app, &json!({"op": "recover", "dataDir": data_dir})).map(|_| ())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}

/// A workspace on this computer and its folder.
fn on_this_computer(app: &AppHandle, id: &str) -> Result<(Place, PathBuf), String> {
    let root = app.state::<Started>().root.clone();
    let place = Places::load(&root)
        .places
        .into_iter()
        .find(|place| place.id == id && place.server.is_none())
        .ok_or("That workspace is not on this computer.")?;
    let folder = places::directory(&root, id);
    Ok((place, folder))
}

fn picked(path: Option<FilePath>) -> Option<PathBuf> {
    path.and_then(|path| path.into_path().ok())
}

/// A name a file can have on every system, and the day the window gave.
fn file_name(workspace: &str, day: &str) -> String {
    let clean: String = workspace
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clean.trim_matches(|c: char| c == '.' || c == ' ');
    let name = if clean.is_empty() { "Books" } else { clean };
    let date = day.len() == 10
        && day.bytes().enumerate().all(|(at, b)| {
            if at == 4 || at == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    if date {
        format!("{name} {day}.{EXTENSION}")
    } else {
        format!("{name}.{EXTENSION}")
    }
}

fn version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Whether this place's books are the ones in the main window.
fn is_open(app: &AppHandle, id: &str) -> bool {
    app.state::<Started>().places.current == id
}

/// Close the open workspace's window and runtime. The workspaces window stays,
/// so the app does not quit.
fn close(app: &AppHandle) {
    let shut = || {
        for label in ["main", crate::agent::WINDOW] {
            if let Some(window) = app.get_webview_window(label) {
                let _ = window.destroy();
            }
        }
    };
    shut();
    runtime::stop(app);
    // One that was still being made the first time.
    shut();
}

/// Do the last, short step of a change to a workspace's books. When they are the
/// ones that are open, the app closes them for it and restarts into the result,
/// whatever it is; the window then shows `notice`, or what went wrong.
fn change(
    app: &AppHandle,
    id: &str,
    request: &Value,
    notice: Value,
    then: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Value, String> {
    let root = app.state::<Started>().root.clone();
    // The books have changed once the tool is done, whatever becomes of the
    // list: a failure to save that is not a failure to restore or remove.
    let work = || {
        tool(app, request).map(|_| {
            if let Err(error) = then(&root) {
                eprintln!("{error}");
            }
        })
    };
    if !is_open(app, id) {
        work()?;
        return Ok(notice);
    }
    close(app);
    let done = work();
    places::leave_notice(
        &root,
        &match done {
            Ok(()) => notice.clone(),
            // A removal that stopped may have deleted some of it, and a swap that
            // did is settled by the next start.
            Err(error) => json!({
                "kind": "failed",
                "error": error,
                "kept": request["op"] != "remove"
                    && !places::directory(&root, id).join(JOURNAL).exists(),
            }),
        },
    );
    app.request_restart();
    Ok(notice)
}

#[tauri::command]
pub async fn books_backup(
    window: WebviewWindow,
    id: String,
    include_key: bool,
    day: String,
) -> Result<Option<Value>, String> {
    places::require_window(&window)?;
    let app = window.app_handle().clone();
    blocking(move || {
        let (place, folder) = on_this_computer(&app, &id)?;
        let _hold = hold(&app)?;
        let Some(file) = picked(
            app.dialog()
                .file()
                .set_title("Back up")
                .set_file_name(file_name(&place.name, &day))
                .add_filter("LedgerMind backup", &[EXTENSION])
                .blocking_save_file(),
        ) else {
            return Ok(None);
        };
        let made = tool(
            &app,
            &json!({
                "op": "backup",
                "dataDir": folder,
                "file": file,
                "workspace": place.name,
                "app": version(&app),
                "includeKey": include_key,
            }),
        )?;
        Ok(Some(json!({
            "file": file.file_name().map(|name| name.to_string_lossy()),
            "about": made["about"],
        })))
    })
    .await
}

/// Pick a backup and read all of it. What it says is shown before anything else
/// can happen with it.
#[tauri::command]
pub async fn books_pick_backup(window: WebviewWindow) -> Result<Option<Value>, String> {
    places::require_window(&window)?;
    let app = window.app_handle().clone();
    blocking(move || {
        let _hold = hold(&app)?;
        let Some(file) = picked(
            app.dialog()
                .file()
                .set_title("Pick a backup")
                .add_filter("LedgerMind backup", &[EXTENSION])
                .blocking_pick_file(),
        ) else {
            return Ok(None);
        };
        let read = tool(
            &app,
            &json!({"op": "inspect", "file": file, "app": version(&app)}),
        )?;
        *app.state::<Picked>()
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(file);
        Ok(Some(read["about"].clone()))
    })
    .await
}

/// Put the picked backup's books in a workspace's place.
#[tauri::command]
pub async fn books_restore(window: WebviewWindow, id: String) -> Result<Value, String> {
    places::require_window(&window)?;
    let app = window.app_handle().clone();
    blocking(move || {
        let (place, folder) = on_this_computer(&app, &id)?;
        let _hold = hold(&app)?;
        let file = app
            .state::<Picked>()
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or("Pick a backup first.")?;
        let ready = tool(
            &app,
            &json!({
                "op": "prepare",
                "dataDir": folder,
                "file": file,
                "runtime": runtime::binary(&app)?,
                "app": version(&app),
            }),
        )?;
        let notice = json!({
            "kind": "restored",
            "made_at": ready["about"]["made_at"],
            "records": ready["records"],
        });
        let name = ready["about"]["workspace"].as_str().map(str::to_string);
        change(
            &app,
            &id,
            &json!({"op": "putInPlace", "dataDir": folder}),
            notice,
            // A workspace nobody has named yet takes the backup's name.
            |root| match name.filter(|_| place.unnamed()) {
                Some(name) => places::rename(root, &place.id, &name),
                None => Ok(()),
            },
        )
    })
    .await
}

/// Undo the last restore: the earlier books come back, and the restored ones
/// become the earlier ones.
#[tauri::command]
pub async fn books_put_back(window: WebviewWindow, id: String) -> Result<Value, String> {
    places::require_window(&window)?;
    let app = window.app_handle().clone();
    blocking(move || {
        let (_, folder) = on_this_computer(&app, &id)?;
        let _hold = hold(&app)?;
        change(
            &app,
            &id,
            &json!({"op": "putBack", "dataDir": folder}),
            json!({"kind": "put_back"}),
            |_| Ok(()),
        )
    })
    .await
}

#[tauri::command]
pub async fn books_forget_earlier(window: WebviewWindow, id: String) -> Result<(), String> {
    places::require_window(&window)?;
    let app = window.app_handle().clone();
    blocking(move || {
        let (_, folder) = on_this_computer(&app, &id)?;
        let _hold = hold(&app)?;
        tool(&app, &json!({"op": "forgetEarlier", "dataDir": folder})).map(|_| ())
    })
    .await
}

/// The books as files other programs open, in a new folder where the person
/// picks.
#[tauri::command]
pub async fn books_export(window: WebviewWindow, id: String) -> Result<Option<Value>, String> {
    places::require_window(&window)?;
    let app = window.app_handle().clone();
    blocking(move || {
        let (place, folder) = on_this_computer(&app, &id)?;
        let _hold = hold(&app)?;
        let Some(into) = picked(
            app.dialog()
                .file()
                .set_title("Pick where the export goes")
                .blocking_pick_folder(),
        ) else {
            return Ok(None);
        };
        let made = tool(
            &app,
            &json!({
                "op": "export",
                "dataDir": folder,
                "into": into,
                "workspace": place.name,
            }),
        )?;
        let name = made["folder"]
            .as_str()
            .and_then(|path| Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned());
        Ok(Some(json!({"folder": name})))
    })
    .await
}

/// Take a workspace on this computer away, for good. The person types its name;
/// it is compared here, not only in the window.
#[tauri::command]
pub async fn books_remove(
    window: WebviewWindow,
    id: String,
    name: String,
) -> Result<Value, String> {
    places::require_window(&window)?;
    let app = window.app_handle().clone();
    blocking(move || {
        let (place, folder) = on_this_computer(&app, &id)?;
        if name.trim() != place.name {
            return Err("Type the workspace’s name as it is written.".to_string());
        }
        let _hold = hold(&app)?;
        // Only matters if the app is quit before the list is changed. A full
        // disk must not stop somebody from making room.
        if let Err(error) = places::clear_setup(&app.state::<Started>().root, &id) {
            eprintln!("{error}");
        }
        change(
            &app,
            &id,
            &json!({"op": "remove", "dataDir": folder, "first": places::is_first(&id)}),
            json!({"kind": "removed", "workspace": place.name}),
            |root| places::forget(root, &id),
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_is_named_for_the_workspace_and_the_day() {
        for (workspace, day, expected) in [
            (
                "Corner shop",
                "2026-12-25",
                "Corner shop 2026-12-25.lmbackup",
            ),
            ("A/B: \"C\"", "2026-12-25", "A B C 2026-12-25.lmbackup"),
            ("../..", "2026-12-25", "Books 2026-12-25.lmbackup"),
            ("Shop", "../../x-yz", "Shop.lmbackup"),
            ("Shop", "", "Shop.lmbackup"),
        ] {
            assert_eq!(file_name(workspace, day), expected);
        }
    }

    #[test]
    fn an_answer_is_a_result_or_words_and_silence_is_a_failure() {
        assert_eq!(
            result(Some(json!({"ok": true, "result": {"a": 1}}))),
            Ok(json!({"a": 1}))
        );
        assert_eq!(
            result(Some(json!({"ok": false, "error": "No space left."}))),
            Err("No space left.".to_string())
        );
        assert!(result(Some(json!({"ok": "yes"}))).is_err());
        assert!(result(None).is_err());
    }
}
