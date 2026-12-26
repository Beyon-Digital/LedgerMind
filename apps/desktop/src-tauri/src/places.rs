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
    io::Write,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const WINDOW: &str = "workspaces";
const FILE: &str = "workspaces.json";
/// The first workspace: the app's own data directory.
const FIRST: &str = "this-computer";
const FIRST_NAME: &str = "This computer";
/// What the last restore or removal did, for the window to say after a restart.
const NOTICE: &str = "notice.json";
/// The books a restore replaced (`books/swap.ts`).
const EARLIER: &str = "earlier-books";

/// What the books of a new workspace start with. The runtime reads it once, when
/// it opens them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    /// ISO 3166-1 alpha-2, such as `IN`.
    pub country: String,
    /// ISO 4217, such as `INR`.
    pub currency: String,
    /// Month the financial year starts, 1 to 12.
    pub year_start_month: u8,
}

impl Setup {
    fn valid(&self) -> bool {
        let capitals = |text: &str, length: usize| {
            text.len() == length && text.bytes().all(|b| b.is_ascii_uppercase())
        };
        capitals(&self.country, 2)
            && capitals(&self.currency, 3)
            && (1..=12).contains(&self.year_start_month)
    }

    fn checked(self) -> Result<Setup, String> {
        if self.valid() {
            Ok(self)
        } else {
            Err("Choose the country, the currency and when the year starts.".to_string())
        }
    }
}

/// The scheme the web app navigates to for the shell to act.
const LINK_SCHEME: &str = "ledgermind";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub id: String,
    pub name: String,
    /// The server's origin; `None` is a workspace on this computer.
    #[serde(default)]
    pub server: Option<String>,
    /// Chosen when a workspace on this computer was made. Older ones have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<Setup>,
}

impl Place {
    /// The first workspace, before anybody gave it a name.
    pub fn unnamed(&self) -> bool {
        self.id == FIRST && self.name == FIRST_NAME
    }

    /// What the runtime is told about this workspace.
    pub fn runtime_env(&self) -> Vec<(&'static str, String)> {
        let mut env = Vec::new();
        // Unnamed, it keeps the runtime's own name for it.
        if !self.unnamed() {
            env.push(("LEDGERMIND_WORKSPACE_NAME", self.name.clone()));
        }
        if let Some(setup) = &self.setup {
            env.push(("LEDGERMIND_WORKSPACE_COUNTRY", setup.country.clone()));
            env.push(("LEDGERMIND_WORKSPACE_CURRENCY", setup.currency.clone()));
            env.push((
                "LEDGERMIND_WORKSPACE_YEAR_START",
                setup.year_start_month.to_string(),
            ));
        }
        env
    }

    /// New, and nobody has said yet what its books start with.
    pub fn needs_setup(&self, root: &Path) -> bool {
        let folder = directory(root, &self.id);
        self.server.is_none()
            && self.setup.is_none()
            && !folder.join("pg").join("data").exists()
            // A restore that was cut off: the books can be there, set aside.
            // `asks_again` looks once more when that is settled.
            && !folder.join(crate::books::JOURNAL).exists()
    }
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
        name: FIRST_NAME.to_string(),
        server: None,
        setup: None,
    }
}

pub fn is_first(id: &str) -> bool {
    id == FIRST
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
                    places[0].setup = place.setup.filter(Setup::valid);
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
                setup: place
                    .setup
                    .filter(|setup| server.is_none() && setup.valid()),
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
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(root)?;
            // Beside it and renamed over it: a full disk or a crash must not
            // lose the list, which is all that names the other workspaces.
            let fresh = root.join(format!("{FILE}.new"));
            let mut file = std::fs::File::create(&fresh)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&fresh, root.join(FILE))
        };
        write().map_err(|error| format!("The workspaces could not be saved: {error}"))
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
    pub fn add_local(&mut self, root: &Path, name: &str, setup: Setup) -> Result<(), String> {
        let name = clean_name(name)?;
        let setup = setup.checked()?;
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
            setup: Some(setup),
        });
        self.current = id;
        Ok(())
    }

    /// The answers of the first start, for the workspace that is open.
    pub fn begin(&mut self, name: &str, setup: Setup) -> Result<(), String> {
        let (name, setup) = (clean_name(name)?, setup.checked()?);
        let place = self
            .places
            .iter_mut()
            .find(|place| place.id == self.current && place.server.is_none())
            .ok_or("That workspace is not on this computer.")?;
        place.name = name;
        place.setup = Some(setup);
        Ok(())
    }

    /// Take a workspace on this computer off the list, once its books are gone.
    /// The first one is the app's own folder: it stays, empty, to start again.
    pub fn forget(&mut self, id: &str) {
        if id == FIRST {
            self.places[0] = first();
        } else {
            self.places
                .retain(|place| place.id != id || place.server.is_some());
        }
        if self.current == id {
            self.current = self
                .places
                .iter()
                .find(|place| place.id != id)
                .map_or(FIRST, |place| place.id.as_str())
                .to_string();
        }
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
                setup: None,
            });
            id
        });
        self.current = id;
        Ok(())
    }

    /// Take a server off the list. Workspaces on this computer hold the only
    /// copy of their data: `books_remove` asks for their name first.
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

/// Change the saved list.
fn edit(root: &Path, change: impl FnOnce(&mut Places) -> Result<(), String>) -> Result<(), String> {
    let mut places = Places::load(root);
    change(&mut places)?;
    places.save(root)
}

pub fn rename(root: &Path, id: &str, name: &str) -> Result<(), String> {
    edit(root, |places| {
        let name = clean_name(name)?;
        if let Some(place) = places.places.iter_mut().find(|place| place.id == id) {
            place.name = name;
        }
        Ok(())
    })
}

/// Forget what a workspace's books started with, before they are removed. If the
/// app is quit before the list is changed, the next start then asks, and does
/// not open new books in the old ones' name.
pub fn clear_setup(root: &Path, id: &str) -> Result<(), String> {
    edit(root, |places| {
        if let Some(place) = places.places.iter_mut().find(|place| place.id == id) {
            place.setup = None;
        }
        Ok(())
    })
}

pub fn forget(root: &Path, id: &str) -> Result<(), String> {
    edit(root, |places| {
        places.forget(id);
        Ok(())
    })
}

/// Keep something to say until the next start.
pub fn leave_notice(root: &Path, notice: &Value) {
    if let Err(error) = std::fs::write(root.join(NOTICE), notice.to_string()) {
        eprintln!("{notice} (and it could not be kept for the next start: {error})");
    }
}

fn take_notice(root: &Path) -> Option<Value> {
    let path = root.join(NOTICE);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(path);
    serde_json::from_str(&text).ok()
}

/// What the shell started with.
pub struct Started {
    pub root: PathBuf,
    pub places: Places,
    /// The current server did not answer when the app started.
    pub unreachable: bool,
    /// The current workspace is new: the person chooses before it opens.
    asks_setup: AtomicBool,
    notice: Mutex<Option<Value>>,
}

impl Started {
    pub fn new(root: PathBuf, places: Places, unreachable: bool) -> Started {
        Started {
            asks_setup: AtomicBool::new(places.current().needs_setup(&root)),
            notice: Mutex::new(take_notice(&root)),
            root,
            places,
            unreachable,
        }
    }

    pub fn asks_setup(&self) -> bool {
        self.asks_setup.load(Ordering::SeqCst)
    }

    pub fn has_notice(&self) -> bool {
        self.notice
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
}

/// A place as the window lists it.
#[derive(Serialize)]
struct Listed {
    id: String,
    name: String,
    server: Option<String>,
    /// The books a restore replaced are still kept.
    earlier: bool,
}

#[derive(Serialize)]
pub struct View {
    current: String,
    places: Vec<Listed>,
    unreachable: bool,
    asks_setup: bool,
    notice: Option<Value>,
}

/// Tells the web app it is inside the desktop app, and what it may offer. A
/// server's page is told nothing about the person's other workspaces.
pub fn web_script(origin: &str, places: Option<&Places>, sign_in: Option<&str>) -> String {
    let mut info = serde_json::json!({});
    if let Some(link) = sign_in {
        info["signIn"] = link.into();
    }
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
    info["places"] = Value::Array(list);
    format!("if (window.location.origin === {origin}) window.__LEDGERMIND_DESKTOP__ = {info};")
}

/// What a link from the web app asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Link<'a> {
    Manage,
    /// The window, at the open workspace's backups.
    Books,
    Switch(&'a str),
}

pub fn link(url: &Url) -> Option<Link<'_>> {
    if url.scheme() != LINK_SCHEME || url.host_str() != Some(WINDOW) {
        return None;
    }
    match url.path().trim_matches('/') {
        "" => Some(Link::Manage),
        "books" => Some(Link::Books),
        path => path
            .strip_prefix("switch/")
            .filter(|id| safe_id(id))
            .map(Link::Switch),
    }
}

/// The navigation rule of the main window. Only the local web app may switch;
/// anything else can only open the window, where the person decides. A sign-in
/// that comes back to this app goes to the person's browser.
pub fn intercept(app: AppHandle, origin: String, local: bool) -> impl Fn(&Url) -> bool {
    move |url| {
        if crate::signin::returns_here(url) {
            crate::signin::begin(&app, url, &origin);
            return false;
        }
        if url.scheme() != LINK_SCHEME {
            return true;
        }
        match link(url) {
            Some(Link::Switch(id)) if local => {
                if let Err(error) = switch_to(&app, id) {
                    eprintln!("{error}");
                }
            }
            // Not inside the webview's own callback, which runs on the main
            // thread: a window made there hangs on Windows.
            Some(Link::Books) if local => {
                let app = app.clone();
                std::thread::spawn(move || show_at(&app, "#books"));
            }
            Some(_) => {
                let app = app.clone();
                std::thread::spawn(move || show(&app));
            }
            None => {}
        }
        false
    }
}

/// Make another workspace current and restart into it.
pub fn switch_to(app: &AppHandle, id: &str) -> Result<(), String> {
    not_busy(app)?;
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

/// A restart now would cut off a backup or a restore.
fn not_busy(app: &AppHandle) -> Result<(), String> {
    if crate::books::busy(app) {
        return Err("Wait for the backup or restore to finish.".to_string());
    }
    Ok(())
}

/// Open or focus the workspaces window.
pub fn show(app: &AppHandle) {
    show_at(app, "");
}

/// An undone restore can leave a new workspace with no books: ask what they
/// start with, as on the first start, rather than open made-up ones.
pub fn asks_again(app: &AppHandle, place: &Place) -> bool {
    let started = app.state::<Started>();
    if !place.needs_setup(&started.root) {
        return false;
    }
    started.asks_setup.store(true, Ordering::SeqCst);
    show(app);
    let closing = app.clone();
    let _ = app.run_on_main_thread(move || crate::splash::close(&closing));
    true
}

/// `part` is a fragment the page knows, or nothing.
fn show_at(app: &AppHandle, part: &'static str) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(WINDOW) {
            if !part.is_empty() {
                let _ = window.eval(format!("window.location.hash = \"{part}\""));
            }
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        let page = WebviewUrl::App(format!("agent/workspaces.html{part}").into());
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
pub fn require_window(window: &WebviewWindow) -> Result<(), String> {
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
    let listed = places.places.into_iter().map(|place| Listed {
        earlier: place.server.is_none()
            && directory(&started.root, &place.id).join(EARLIER).is_dir(),
        id: place.id,
        name: place.name,
        server: place.server,
    });
    let notice = started
        .notice
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    View {
        current: places.current,
        places: listed.collect(),
        unreachable: started.unreachable,
        asks_setup: started.asks_setup(),
        notice,
    }
}

/// Save the list and, when the current workspace changed, restart into it.
fn commit(
    app: &AppHandle,
    change: impl FnOnce(&Path, &mut Places) -> Result<(), String>,
) -> Result<View, String> {
    not_busy(app)?;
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
pub fn places_add_local(window: WebviewWindow, name: String, setup: Setup) -> Result<View, String> {
    require_window(&window)?;
    commit(window.app_handle(), |root, places| {
        places.add_local(root, &name, setup)
    })
}

/// The first start: the person has chosen what the new books start with. Async,
/// because it opens a window, which a command on the main thread must not.
#[tauri::command]
pub async fn places_begin(window: WebviewWindow, name: String, setup: Setup) -> Result<(), String> {
    require_window(&window)?;
    let app = window.app_handle().clone();
    not_busy(&app)?;
    let started = app.state::<Started>();
    if !started.asks_setup() {
        return Err("This workspace is already set up.".to_string());
    }
    edit(&started.root, |places| places.begin(&name, setup))?;
    // Only once: a second press must not start a second runtime.
    if !started.asks_setup.swap(false, Ordering::SeqCst) {
        return Ok(());
    }
    let place = Places::load(&started.root).current().clone();
    let folder = directory(&started.root, &place.id);
    let splash = crate::splash::open(&app);
    crate::runtime::start(&app, place, folder);
    match splash {
        Ok(()) => {
            let _ = window.destroy();
        }
        // Closing the only window would quit.
        Err(error) => eprintln!("could not open the splash screen: {error}"),
    }
    Ok(())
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

        places
            .add_local(&root, " Side business ", setup("AU"))
            .unwrap();
        assert_eq!(places.current().name, "Side business");
        assert_eq!(places.current().setup, Some(setup("AU")));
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
        assert!(places.add_local(&root, "   ", setup("AU")).is_err());
        assert!(places.add_local(&root, "Shop", setup("au")).is_err());

        places.save(&root).unwrap();
        assert_eq!(Places::load(&root), places);
        std::fs::remove_dir_all(&root).ok();
    }

    fn setup(country: &str) -> Setup {
        Setup {
            country: country.to_string(),
            currency: "AUD".to_string(),
            year_start_month: 7,
        }
    }

    #[test]
    fn a_new_workspace_is_set_up_once_and_an_older_one_never() {
        let root = scratch("setup");
        let mut places = Places::load(&root);
        assert!(places.current().needs_setup(&root));
        assert!(places.current().runtime_env().is_empty());

        let mut odd = setup("AU");
        odd.year_start_month = 13;
        assert!(places.begin("Corner shop", odd).is_err());
        assert!(places.begin(" ", setup("AU")).is_err());
        places.begin("Corner shop", setup("AU")).unwrap();
        places.save(&root).unwrap();
        let place = Places::load(&root).current().clone();
        assert!(!place.needs_setup(&root) && !place.unnamed());
        assert_eq!(
            place.runtime_env(),
            [
                ("LEDGERMIND_WORKSPACE_NAME", "Corner shop".to_string()),
                ("LEDGERMIND_WORKSPACE_COUNTRY", "AU".to_string()),
                ("LEDGERMIND_WORKSPACE_CURRENCY", "AUD".to_string()),
                ("LEDGERMIND_WORKSPACE_YEAR_START", "7".to_string()),
            ]
        );

        // Books from before there was a setup are opened as they are.
        std::fs::remove_file(root.join(FILE)).unwrap();
        std::fs::create_dir_all(root.join("pg/data")).unwrap();
        assert!(!Places::load(&root).current().needs_setup(&root));
        std::fs::remove_dir_all(root.join("pg")).unwrap();
        assert!(Places::load(&root).current().needs_setup(&root));
        std::fs::write(root.join(crate::books::JOURNAL), "{}").unwrap();
        assert!(!Places::load(&root).current().needs_setup(&root));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_removed_workspace_leaves_the_list_and_another_opens() {
        let root = scratch("forget");
        let mut places = Places::load(&root);
        places.begin("Main shop", setup("AU")).unwrap();
        places.add_local(&root, "Side", setup("AU")).unwrap();
        places.forget("local-1");
        assert_eq!(places.current, FIRST);
        assert_eq!(places.places.len(), 1);

        // Quit in the middle of a removal: its name alone must not open books.
        places.add_local(&root, "Side", setup("AU")).unwrap();
        places.save(&root).unwrap();
        clear_setup(&root, "local-1").unwrap();
        places = Places::load(&root);
        assert!(places.current().needs_setup(&root));
        places.forget("local-1");

        // The first one starts again from nothing; a server is not touched.
        places.add_server("app.example.com").unwrap();
        places.forget("server-1");
        assert_eq!(places.places.len(), 2);
        places.switch(FIRST).unwrap();
        places.forget(FIRST);
        assert_eq!(places.current, "server-1");
        assert!(places.places[0].unnamed() && places.places[0].setup.is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_notice_is_said_once() {
        let root = scratch("notice");
        std::fs::create_dir_all(&root).unwrap();
        let notice = serde_json::json!({"kind": "put_back"});
        leave_notice(&root, &notice);
        assert_eq!(take_notice(&root), Some(notice));
        assert_eq!(take_notice(&root), None);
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
        assert_eq!(
            link(&parse("ledgermind://workspaces/books")),
            Some(Link::Books)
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
        let server = web_script(
            "https://app.example.com",
            None,
            Some("ledgermind://auth/callback"),
        );
        assert!(server.contains(r#""places":[]"#), "{server}");
        assert!(server.contains(r#""signIn":"ledgermind://auth/callback""#));
        let local = web_script("http://127.0.0.1:1", Some(&places), None);
        assert!(local.contains("This computer") && local.contains("app.example.com"));
        assert!(!local.contains("signIn"), "no link, no offer: {local}");
        assert!(local.starts_with("if (window.location.origin === \"http://127.0.0.1:1\")"));
    }
}
