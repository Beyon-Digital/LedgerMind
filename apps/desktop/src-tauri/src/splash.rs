//! The splash screen shown while the local runtime starts. It is bundled with
//! the app, has no script and is granted no IPC. The main window loads hidden
//! behind it and takes its place once the web app has drawn its first screen.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
    time::{Duration, Instant},
};

use tauri::{
    webview::PageLoadEvent, AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    Wry,
};

pub const LABEL: &str = "splash";

/// The document title [`ready_script`] sets once there is a screen to look at.
const READY_TITLE: &str = "ledgermind:ready";

/// If that never comes, show the window anyway rather than hold the splash.
const READY_FALLBACK: Duration = Duration::from_secs(10);

/// Long enough for the opening animation to land. A quick start would otherwise
/// cut it off half drawn, which reads as a glitch.
const MIN_SHOWN: Duration = Duration::from_millis(2200);

static SHOWN_AT: OnceLock<Instant> = OnceLock::new();
static REVEALED: AtomicBool = AtomicBool::new(false);

pub fn open(app: &AppHandle) -> tauri::Result<()> {
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("LedgerMind")
        .inner_size(560.0, 420.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .center()
        // Shown once painted, so a dark desktop never gets a white flash.
        .visible(false)
        .on_page_load(|window, payload| {
            if payload.event() == PageLoadEvent::Finished {
                let _ = window.show();
                let _ = window.set_focus();
                let _ = SHOWN_AT.set(Instant::now());
            }
        });
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    builder.build().map(|_| ())
}

/// `destroy`, not `close`: a close request on the splash means the person is
/// quitting.
pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

/// The main window has no IPC, so it reports through its title that the web app
/// has replaced its own "opening" placeholder with a real screen.
fn ready_script(origin: &str) -> String {
    let origin = serde_json::to_string(origin).unwrap_or_default();
    format!(
        r#"(() => {{
  if (window.location.origin !== {origin}) return;
  const watch = new MutationObserver(() => {{
    const root = document.getElementById("root");
    if (!root || !root.firstElementChild || root.querySelector(".lm-startup")) return;
    watch.disconnect();
    const title = document.title;
    document.title = "{READY_TITLE}";
    setTimeout(() => {{ document.title = title; }}, 1000);
  }});
  watch.observe(document, {{ childList: true, subtree: true }});
}})();"#
    )
}

fn reveal(window: &WebviewWindow) {
    if REVEALED.swap(true, Ordering::SeqCst) {
        return;
    }
    let wait = SHOWN_AT
        .get()
        .map_or(Duration::ZERO, |at| MIN_SHOWN.saturating_sub(at.elapsed()));
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        let _ = window.show();
        let _ = window.set_focus();
        close(window.app_handle());
        eprintln!("workspace window shown");
        // Now, not before: a window opened behind the splash screen would end
        // up behind this one.
        crate::runtime::after_opening(window.app_handle());
    });
}

/// Make a window wait behind the splash screen until the web app is drawn.
pub fn hold<'a, M: Manager<Wry>>(
    builder: WebviewWindowBuilder<'a, Wry, M>,
    origin: &str,
) -> WebviewWindowBuilder<'a, Wry, M> {
    builder
        .visible(false)
        .initialization_script(ready_script(origin))
        .on_document_title_changed(|window, title| {
            if title == READY_TITLE {
                reveal(&window);
            }
        })
        .on_page_load(|window, payload| {
            if payload.event() == PageLoadEvent::Finished {
                std::thread::spawn(move || {
                    std::thread::sleep(READY_FALLBACK);
                    if !REVEALED.load(Ordering::SeqCst) {
                        eprintln!("the web app did not report a screen; showing it anyway");
                        reveal(&window);
                    }
                });
            }
        })
}
