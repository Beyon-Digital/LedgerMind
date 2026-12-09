//! Where LedgerMind runs: on this computer, or on a LedgerMind server.
//!
//! On this computer the shell starts the local runtime and the data stays here.
//! On a server the shell is only its window: the app, the data and the AI are
//! the server's, and the person signs in there. The choice is kept in the data
//! directory and takes effect when the app restarts.
//!
//! Only the bundled "connection" window may change it.

use std::{
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const WINDOW: &str = "connection";
const FILE: &str = "connection.json";

/// The scheme the web app navigates to when the person asks to change this.
const LINK_SCHEME: &str = "ledgermind";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// The server's origin; `None` runs on this computer.
    pub server: Option<String>,
}

/// What the shell started with, for the connection window.
pub struct Started {
    pub data_dir: PathBuf,
    pub connection: Connection,
    /// The saved server did not answer when the app started.
    pub unreachable: bool,
}

#[derive(Serialize)]
pub struct View {
    server: Option<String>,
    unreachable: bool,
}

/// A missing or unreadable choice means this computer.
pub fn load(data_dir: &Path) -> Connection {
    let saved = std::fs::read_to_string(data_dir.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Connection>(&text).ok())
        .unwrap_or_default();
    // A hand-edited address is held to the same rules as a typed one.
    Connection {
        server: saved.server.and_then(|server| server_origin(&server).ok()),
    }
}

pub fn save(data_dir: &Path, connection: &Connection) -> Result<(), String> {
    let text = serde_json::to_string_pretty(connection).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(data_dir)
        .and_then(|()| std::fs::write(data_dir.join(FILE), text))
        .map_err(|error| format!("The choice could not be saved: {error}"))
}

fn on_this_computer(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// The origin of a server the app may open: `https` anywhere, plain `http` only
/// on this computer.
pub fn server_origin(address: &str) -> Result<String, String> {
    let address = address.trim();
    let invalid = || "Enter the server's address, such as app.example.com.".to_string();
    if address.is_empty() {
        return Err(invalid());
    }
    let full = if address.contains("://") {
        address.to_string()
    } else {
        let host = address.split(['/', ':']).next().unwrap_or_default();
        let scheme = if on_this_computer(host) {
            "http"
        } else {
            "https"
        };
        format!("{scheme}://{address}")
    };
    let url = Url::parse(&full).map_err(|_| invalid())?;
    let host = url.host_str().ok_or_else(invalid)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Leave the user name and password out of the address.".to_string());
    }
    match url.scheme() {
        "https" => {}
        "http" if on_this_computer(host) => {}
        "http" => return Err("A server must be reached over https.".to_string()),
        _ => return Err(invalid()),
    }
    Ok(url.origin().ascii_serialization())
}

/// Whether anything answers at the server's address.
pub fn reachable(origin: &str) -> bool {
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (host, port)
        .to_socket_addrs()
        .into_iter()
        .flatten()
        .any(|address| TcpStream::connect_timeout(&address, Duration::from_secs(4)).is_ok())
}

/// The navigation rule of the main window: its request to change the connection
/// opens the bundled window instead of going anywhere.
pub fn intercept(app: AppHandle) -> impl Fn(&Url) -> bool {
    move |url| {
        if url.scheme() != LINK_SCHEME {
            return true;
        }
        if url.host_str() == Some(WINDOW) {
            show(&app);
        }
        false
    }
}

/// Open or focus the connection window.
pub fn show(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(WINDOW) {
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        let page = WebviewUrl::App("agent/connection.html".into());
        let built = WebviewWindowBuilder::new(&handle, WINDOW, page)
            .title("Where LedgerMind runs")
            .inner_size(480.0, 560.0)
            .min_inner_size(380.0, 460.0)
            .center()
            .on_navigation(crate::agent::bundled)
            .build();
        if let Err(error) = built {
            eprintln!("could not open the connection window: {error}");
        }
    });
}

/// Only the bundled window, and only while it is showing bundled content.
fn require_window(window: &WebviewWindow) -> Result<(), String> {
    let bundled = window
        .url()
        .map(|url| crate::agent::bundled(&url))
        .unwrap_or(false);
    if window.label() == WINDOW && bundled {
        Ok(())
    } else {
        Err("not allowed from this window".to_string())
    }
}

#[tauri::command]
pub fn connection_get(window: WebviewWindow) -> Result<View, String> {
    require_window(&window)?;
    let started = window.state::<Started>();
    Ok(View {
        server: started.connection.server.clone(),
        unreachable: started.unreachable,
    })
}

/// Save the choice and restart into it.
#[tauri::command]
pub async fn connection_set(window: WebviewWindow, server: Option<String>) -> Result<(), String> {
    require_window(&window)?;
    let next = match server {
        None => Connection::default(),
        Some(address) => {
            let origin = server_origin(&address)?;
            if !reachable(&origin) {
                return Err(format!("Nothing answers at {origin}."));
            }
            Connection {
                server: Some(origin),
            }
        }
    };
    save(&window.state::<Started>().data_dir, &next)?;
    window.app_handle().request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_https_unless_it_is_this_computer() {
        for (typed, origin) in [
            (
                "https://app.example.com/app/home?x=1",
                "https://app.example.com",
            ),
            (" app.example.com ", "https://app.example.com"),
            ("localhost:5198", "http://localhost:5198"),
            ("http://127.0.0.1:5198/", "http://127.0.0.1:5198"),
        ] {
            assert_eq!(server_origin(typed).as_deref(), Ok(origin), "{typed}");
        }
        for refused in [
            "",
            "http://app.example.com",
            "http://localhost.example.com",
            "https://user:secret@app.example.com",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(server_origin(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn the_choice_is_kept_and_anything_odd_means_this_computer() {
        let dir = std::env::temp_dir().join(format!("lm-connection-{}", std::process::id()));
        assert_eq!(load(&dir), Connection::default());
        let server = Connection {
            server: Some("https://app.example.com".to_string()),
        };
        save(&dir, &server).unwrap();
        assert_eq!(load(&dir), server);
        for odd in ["not json", r#"{"server":"http://app.example.com"}"#] {
            std::fs::write(dir.join(FILE), odd).unwrap();
            assert_eq!(load(&dir), Connection::default(), "{odd}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
