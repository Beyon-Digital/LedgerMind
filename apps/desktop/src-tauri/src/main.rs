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

use std::path::PathBuf;

use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu, HELP_SUBMENU_ID},
    Manager, RunEvent, WindowEvent,
};
use tauri_plugin_deep_link::DeepLinkExt;

mod agent;
mod books;
mod keychain;
mod places;
mod runtime;
mod sidecar_path;
mod signin;
mod splash;
mod update;

const OPEN_COPILOT: &str = "open-copilot";
const MANAGE_WORKSPACES: &str = "manage-workspaces";
const CHECK_FOR_UPDATES: &str = "check-for-updates";
/// A menu item that switches to the workspace named after the colon.
const SWITCH_TO: &str = "switch-to:";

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
    if update::configured(app) {
        let check = MenuItem::with_id(
            app,
            CHECK_FOR_UPDATES,
            "Check for updates…",
            true,
            None::<&str>,
        )?;
        if let Some(help) = menu.get(HELP_SUBMENU_ID) {
            if let Some(help) = help.as_submenu() {
                help.append(&check)?;
            }
        }
    }
    Ok(menu)
}

/// The app was opened again while it runs: show the window that is there.
fn come_forward(app: &tauri::AppHandle) {
    for label in [splash::LABEL, "main", places::WINDOW, "failure"] {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.unminimize();
            let _ = window.set_focus();
            return;
        }
    }
}

/// Listen for the link the browser comes back to. Installers register it with
/// the system; an AppImage and a development build have none, so they do it here.
fn listen_for_links(app: &tauri::AppHandle) {
    #[cfg(target_os = "linux")]
    let itself = cfg!(debug_assertions) || app.env().appimage.is_some();
    #[cfg(windows)]
    let itself = cfg!(debug_assertions);
    #[cfg(any(target_os = "linux", windows))]
    if itself {
        if let Err(error) = app.deep_link().register_all() {
            eprintln!("could not register the sign-in link: {error}");
        }
    }
    let handle = app.clone();
    app.deep_link()
        .on_open_url(move |event| signin::receive(&handle, &event.urls()));
}

fn main() {
    tauri::Builder::default()
        // First, so a second copy of the app hands over its link and quits
        // before it opens anything: two of them must never share a data folder.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            come_forward(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(agent::Agent::default())
        .manage(runtime::Sidecar::default())
        .manage(signin::SignIn::default())
        .manage(books::Busy::default())
        .manage(books::Picked::default())
        .invoke_handler(tauri::generate_handler![
            agent::agent_request,
            agent::agent_state,
            agent::agent_pick_folder,
            agent::agent_pick_import,
            places::places_get,
            places::places_begin,
            places::places_switch,
            places::places_add_local,
            places::places_add_server,
            places::places_remove,
            books::books_backup,
            books::books_pick_backup,
            books::books_restore,
            books::books_put_back,
            books::books_forget_earlier,
            books::books_export,
            books::books_remove,
        ])
        .on_window_event(|window, event| {
            let WindowEvent::CloseRequested { api, .. } = event else {
                return;
            };
            let app = window.app_handle();
            if window.label() == splash::LABEL {
                // Closing the splash screen means "never mind": quit.
                app.exit(0);
            } else if window.label() == places::WINDOW && books::busy(app) {
                // It shows how the backup or restore goes.
                api.prevent_close();
            }
        })
        .menu(build_menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN_COPILOT => agent::show(app),
            MANAGE_WORKSPACES => places::show(app),
            CHECK_FOR_UPDATES => update::check(app, true),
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
            listen_for_links(handle);
            let root = data_directory(handle);
            let list = places::Places::load(&root);
            let place = list.current().clone();
            let data_dir = places::directory(&root, &place.id);
            std::fs::create_dir_all(&data_dir).ok();
            let unreachable = place
                .server
                .as_deref()
                .is_some_and(|origin| !places::reachable(origin));
            let started = places::Started::new(root, list, unreachable);
            let asks_setup = started.asks_setup();
            app.manage(started);
            if asks_setup {
                // Nothing is opened until the person has said what the new
                // books start with, or picked a backup to restore.
                places::show(handle);
                return Ok(());
            }
            if let Err(error) = splash::open(handle) {
                eprintln!("could not open the splash screen: {error}");
            }
            let Some(origin) = place.server.clone() else {
                runtime::start(handle, place, data_dir);
                return Ok(());
            };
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
                runtime::start_server(h, origin, data_dir).await;
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit) {
                runtime::stop(app);
            }
        });
}
