//! The workspaces this app can open: ones kept on this computer, and LedgerMind
//! servers. One is current at a time; changing it restarts the app into it.
//!
//! A workspace on this computer has its own data directory, so its books, files,
//! AI key and Copilot permissions are its own. On a server the shell is only the
//! window: the app, the data and the AI are the server's, and the person signs in
//! there.
//!
//! The list is kept in the app's data directory. Only the bundled "workspaces"
//! window changes it; the web app can ask the shell to open that window, and the
//! local web app (never a server's) can ask to switch.

use std::{
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const WINDOW: &str = "workspaces";
const FILE: &str = "workspaces.json";
/// The first workspace: the app's own data directory.
const FIRST: &str = "this-computer";

/// The scheme the web app navigates to for the shell to act.
const LINK_SCHEME: &str = "ledgermind";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub id: String,
    pub name: String,
    /// The server's origin; `None` is a workspace on this computer.
    #[serde(default)]
    pub server: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Places {
    pub current: String,
    pub places: Vec<Place>,
}

impl Default for Places {
    fn default() -> Self {
        Self {
            current: FIRST.to_string(),
            places: vec![first()],
        }
    }
}

fn first() -> Place {
    Place {
        id: FIRST.to_string(),
        name: "This computer".to_string(),
        server: None,
    }
}

/// Ids become directory names.
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn clean_name(name: &str) -> Result<String, String> {
    let name: String = name.trim().chars().take(60).collect();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err("Give the workspace a name.".to_string());
    }
    Ok(name)
}

impl Places {
    /// A missing or unreadable list is just the first workspace. A hand-edited
    /// entry is held to the same rules as a typed one.
    pub fn load(root: &Path) -> Places {
        let Some(saved) = std::fs::read_to_string(root.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<Places>(&text).ok())
        else {
            return Places::default();
        };
        let mut places: Vec<Place> = vec![first()];
        for place in saved.places {
            if !safe_id(&place.id) || places.iter().any(|p| p.id == place.id) {
                if place.id == FIRST {
                    // The first workspace keeps the name the person gave it.
                    if let Ok(name) = clean_name(&place.name) {
                        places[0].name = name;
                    }
                }
                continue;
            }
            let server = match place.server {
                Some(address) => match server_origin(&address) {
                    Ok(origin) => Some(origin),
                    Err(_) => continue,
                },
                None => None,
            };
            let Ok(name) = clean_name(&place.name) else {
                continue;
            };
            places.push(Place {
                id: place.id,
                name,
                server,
            });
        }
        let current = if places.iter().any(|p| p.id == saved.current) {
            saved.current
        } else {
            FIRST.to_string()
        };
        Places { current, places }
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root)
            .and_then(|()| std::fs::write(root.join(FILE), text))
            .map_err(|error| format!("The workspaces could not be saved: {error}"))
    }

    pub fn current(&self) -> &Place {
        self.places
            .iter()
            .find(|p| p.id == self.current)
            .unwrap_or(&self.places[0])
    }

    fn free_id(&self, kind: &str) -> String {
        (1..)
            .map(|n| format!("{kind}-{n}"))
            .find(|id| self.places.iter().all(|p| &p.id != id))
            .expect("an unused number")
    }

    pub fn switch(&mut self, id: &str) -> Result<(), String> {
        if self.places.iter().all(|p| p.id != id) {
            return Err("That workspace is not in the list.".to_string());
        }
        self.current = id.to_string();
        Ok(())
    }

    /// A new, empty workspace on this computer, made current.
    pub fn add_local(&mut self, root: &Path, name: &str) -> Result<(), String> {
        let name = clean_name(name)?;
        let mut id = self.free_id("local");
        // Never reuse a directory that already holds data.
        let mut n = 1;
        while directory(root, &id).exists() {
            n += 1;
            id = format!("local-{n}");
        }
        self.places.push(Place {
            id: id.clone(),
            name,
            server: None,
        });
        self.current = id;
        Ok(())
    }

    /// A server, made current. The same address is listed once.
    pub fn add_server(&mut self, address: &str) -> Result<(), String> {
        let origin = server_origin(address)?;
        let existing = self
            .places
            .iter()
            .find(|p| p.server.as_deref() == Some(origin.as_str()))
            .map(|p| p.id.clone());
        let id = existing.unwrap_or_else(|| {
            let id = self.free_id("server");
            let name = origin
                .split_once("://")
                .map_or(origin.as_str(), |(_, host)| host)
                .to_string();
            self.places.push(Place {
                id: id.clone(),
                name,
                server: Some(origin.clone()),
            });
            id
        });
        self.current = id;
        Ok(())
    }

    /// Take a server off the list. Workspaces on this computer hold the only
    /// copy of their data, so they are not removable here.
    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        if id == self.current {
            return Err("Switch to another workspace first.".to_string());
        }
        let Some(at) = self.places.iter().position(|p| p.id == id) else {
            return Err("That workspace is not in the list.".to_string());
        };
        if self.places[at].server.is_none() {
            return Err("A workspace on this computer holds your data.".to_string());
        }
        self.places.remove(at);
        Ok(())
    }
}

/// Where a workspace keeps its files.
pub fn directory(root: &Path, id: &str) -> PathBuf {
    if id == FIRST {
        root.to_path_buf()
    } else {
        root.join("workspaces").join(id)
    }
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

/// What the shell started with.
pub struct Started {
    pub root: PathBuf,
    pub places: Places,
    /// The current server did not answer when the app started.
    pub unreachable: bool,
}

#[derive(Serialize)]
pub struct View {
    current: String,
    places: Vec<Place>,
    unreachable: bool,
}

/// Tells the web app it is inside the desktop app, and what it may offer. A
/// server's page is told nothing about the person's other workspaces.
pub fn web_script(origin: &str, places: Option<&Places>) -> String {
    let origin = serde_json::to_string(origin).unwrap_or_default();
    let list = places.map_or_else(Vec::new, |places| {
        places
            .places
            .iter()
            .map(|p| {
                serde_json::json!({
                    "id": p.id,
                    "name": p.name,
                    "server": p.server.is_some(),
                    "current": p.id == places.current,
                })
            })
            .collect()
    });
    let list = serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string());
    format!(
        "if (window.location.origin === {origin}) window.__LEDGERMIND_DESKTOP__ = {{ places: {list} }};"
    )
}

/// What a link from the web app asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Link<'a> {
    Manage,
    Switch(&'a str),
}

pub fn link(url: &Url) -> Option<Link<'_>> {
    if url.scheme() != LINK_SCHEME || url.host_str() != Some(WINDOW) {
        return None;
    }
    match url.path().trim_matches('/') {
        "" => Some(Link::Manage),
        path => path
            .strip_prefix("switch/")
            .filter(|id| safe_id(id))
            .map(Link::Switch),
    }
}

/// The navigation rule of the main window. Only the local web app may switch;
/// anything else can only open the window, where the person decides.
pub fn intercept(app: AppHandle, may_switch: bool) -> impl Fn(&Url) -> bool {
    move |url| {
        if url.scheme() != LINK_SCHEME {
            return true;
        }
        match link(url) {
            Some(Link::Switch(id)) if may_switch => {
                if let Err(error) = switch_to(&app, id) {
                    eprintln!("{error}");
                }
            }
            Some(_) => show(&app),
            None => {}
        }
        false
    }
}

/// Make another workspace current and restart into it.
pub fn switch_to(app: &AppHandle, id: &str) -> Result<(), String> {
    let started = app.state::<Started>();
    let mut places = Places::load(&started.root);
    if places.current == id && !started.unreachable {
        return Ok(());
    }
    places.switch(id)?;
    places.save(&started.root)?;
    app.request_restart();
    Ok(())
}

/// Open or focus the workspaces window.
pub fn show(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(WINDOW) {
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        let page = WebviewUrl::App("agent/workspaces.html".into());
        let built = WebviewWindowBuilder::new(&handle, WINDOW, page)
            .title("Workspaces")
            .inner_size(480.0, 640.0)
            .min_inner_size(380.0, 480.0)
            .center()
            .on_navigation(crate::agent::bundled)
            .build();
        if let Err(error) = built {
            eprintln!("could not open the workspaces window: {error}");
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

fn view(app: &AppHandle) -> View {
    let started = app.state::<Started>();
    let places = Places::load(&started.root);
    View {
        current: places.current,
        places: places.places,
        unreachable: started.unreachable,
    }
}

/// Save the list and, when the current workspace changed, restart into it.
fn commit(
    app: &AppHandle,
    change: impl FnOnce(&Path, &mut Places) -> Result<(), String>,
) -> Result<View, String> {
    let (root, before) = {
        let started = app.state::<Started>();
        (started.root.clone(), started.places.current.clone())
    };
    let mut places = Places::load(&root);
    change(&root, &mut places)?;
    places.save(&root)?;
    if places.current != before {
        app.request_restart();
    }
    Ok(view(app))
}

#[tauri::command]
pub fn places_get(window: WebviewWindow) -> Result<View, String> {
    require_window(&window)?;
    Ok(view(window.app_handle()))
}

#[tauri::command]
pub fn places_switch(window: WebviewWindow, id: String) -> Result<(), String> {
    require_window(&window)?;
    switch_to(window.app_handle(), &id)
}

#[tauri::command]
pub fn places_add_local(window: WebviewWindow, name: String) -> Result<View, String> {
    require_window(&window)?;
    commit(window.app_handle(), |root, places| {
        places.add_local(root, &name)
    })
}

#[tauri::command]
pub async fn places_add_server(window: WebviewWindow, address: String) -> Result<View, String> {
    require_window(&window)?;
    let origin = server_origin(&address)?;
    if !reachable(&origin) {
        return Err(format!("Nothing answers at {origin}."));
    }
    commit(window.app_handle(), |_, places| places.add_server(&origin))
}

#[tauri::command]
pub fn places_remove(window: WebviewWindow, id: String) -> Result<View, String> {
    require_window(&window)?;
    commit(window.app_handle(), |_, places| places.remove(&id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lm-places-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        dir
    }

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
    fn workspaces_are_added_switched_and_kept_apart() {
        let root = scratch("list");
        let mut places = Places::load(&root);
        assert_eq!(places, Places::default());
        assert_eq!(directory(&root, &places.current), root);

        places.add_local(&root, " Side business ").unwrap();
        assert_eq!(places.current().name, "Side business");
        assert_eq!(
            directory(&root, &places.current),
            root.join("workspaces/local-1")
        );
        places.add_server("app.example.com").unwrap();
        places.add_server("https://app.example.com/other").unwrap();
        assert_eq!(places.places.len(), 3, "an address is listed once");
        assert_eq!(places.current().name, "app.example.com");

        // Only a server that is not open can be taken off.
        assert!(places.remove("server-1").is_err());
        places.switch("this-computer").unwrap();
        assert!(places.remove("local-1").is_err());
        assert!(places.switch("nowhere").is_err());
        places.remove("server-1").unwrap();
        assert!(places.add_local(&root, "   ").is_err());

        places.save(&root).unwrap();
        assert_eq!(Places::load(&root), places);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_hand_edited_list_cannot_point_anywhere_odd() {
        let root = scratch("odd");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(FILE),
            r#"{"current":"x","places":[
                {"id":"../up","name":"a"},
                {"id":"x","name":"b","server":"http://app.example.com"},
                {"id":"y","name":"c","server":"https://ok.example.com"}]}"#,
        )
        .unwrap();
        let places = Places::load(&root);
        let ids: Vec<&str> = places.places.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["this-computer", "y"]);
        assert_eq!(places.current, "this-computer");
        std::fs::write(root.join(FILE), "not json").unwrap();
        assert_eq!(Places::load(&root), Places::default());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn only_the_workspace_links_mean_anything() {
        let parse = |text: &str| Url::parse(text).unwrap();
        assert_eq!(link(&parse("ledgermind://workspaces")), Some(Link::Manage));
        assert_eq!(
            link(&parse("ledgermind://workspaces/switch/local-1")),
            Some(Link::Switch("local-1"))
        );
        for odd in [
            "ledgermind://workspaces/switch/..%2Fup",
            "ledgermind://workspaces/delete/local-1",
            "ledgermind://other",
            "https://workspaces/switch/local-1",
        ] {
            assert_eq!(link(&parse(odd)), None, "{odd}");
        }
    }

    #[test]
    fn a_server_page_is_told_of_no_workspaces() {
        let mut places = Places::default();
        places.add_server("app.example.com").unwrap();
        let server = web_script("https://app.example.com", None);
        assert!(server.contains("places: []"), "{server}");
        let local = web_script("http://127.0.0.1:1", Some(&places));
        assert!(local.contains("This computer") && local.contains("app.example.com"));
        assert!(local.starts_with("if (window.location.origin === \"http://127.0.0.1:1\")"));
    }
}
