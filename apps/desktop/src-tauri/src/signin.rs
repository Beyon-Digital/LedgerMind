//! Signing in through the person's own browser (RFC 8252).
//!
//! The web app in the main window makes the PKCE pair and the state, and goes to
//! the sign-in service asking to come back to [`RETURN_LINK`]. The shell opens
//! that address in the system browser instead of the window, and remembers the
//! state. When the operating system hands the link back, it is let in only if it
//! answers that request: then the window goes to its own callback page, which
//! checks the state again and holds the PKCE verifier. The local runtime's port
//! changes at every start, so an address on this computer could not be
//! registered with the sign-in service; this link can.
//!
//! Anybody can open the link: a web page, a message, another program. Nothing in
//! it is acted on unless a sign-in started here is waiting for exactly it, and
//! then only its code or its refusal is passed on.

use std::{
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Manager, Url};

/// The redirect registered with the sign-in service for the desktop app.
pub const RETURN_LINK: &str = "ledgermind://auth/callback";

/// As long as the callback page itself accepts one.
const LIFETIME: Duration = Duration::from_secs(10 * 60);

/// A sign-in that is open in the browser.
#[derive(Debug)]
struct Pending {
    state: String,
    /// The page that asked, and gets the answer.
    origin: String,
    started: Instant,
}

/// The value of a parameter that is there exactly once.
fn only(url: &Url, name: &str) -> Option<String> {
    let mut found = url.query_pairs().filter(|(key, _)| key == name);
    let value = found.next()?.1.into_owned();
    found.next().is_none().then_some(value)
}

fn unreserved(text: &str, length: std::ops::RangeInclusive<usize>) -> bool {
    length.contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// Whether a navigation asks the sign-in service to come back to this app. Such
/// a page is never shown in a window, even when the rest of it is not right.
pub fn returns_here(url: &Url) -> bool {
    url.query_pairs()
        .any(|(key, value)| key == "redirect_uri" && value.starts_with("ledgermind:"))
}

/// The state of a request that is safe to open in the browser: the sign-in
/// page, over https (or on this computer), with PKCE.
fn requested_state(url: &Url) -> Option<String> {
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    let safe = url.scheme() == "https" || (url.scheme() == "http" && local);
    if !safe
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.path().ends_with("/oauth/authorize")
        || only(url, "redirect_uri")? != RETURN_LINK
        || only(url, "response_type")? != "code"
        || only(url, "code_challenge_method")? != "S256"
        || !unreserved(&only(url, "code_challenge")?, 43..=43)
    {
        return None;
    }
    only(url, "state").filter(|state| unreserved(state, 16..=200))
}

impl Pending {
    fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) > LIFETIME
    }

    /// Where the window goes for a link that answers this sign-in; `None` for
    /// every other link.
    fn answer(&self, link: &Url) -> Option<Url> {
        let ours = link.scheme() == "ledgermind"
            && link.host_str() == Some("auth")
            && link.path() == "/callback"
            && link.port().is_none()
            && link.username().is_empty()
            && link.password().is_none()
            && link.fragment().is_none();
        if !ours || only(link, "state")? != self.state {
            return None;
        }
        let has = |name: &str| link.query_pairs().any(|(key, _)| key == name);
        let (key, value) = match (has("code"), has("error")) {
            (true, false) => {
                let code = only(link, "code")?;
                let plain =
                    (1..=4096).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_graphic());
                ("code", plain.then_some(code)?)
            }
            (false, true) => {
                let error = only(link, "error")?;
                let known = (1..=64).contains(&error.len())
                    && error.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
                ("error", known.then_some(error)?)
            }
            _ => return None,
        };
        let mut page = Url::parse(&self.origin).ok()?.join("/auth/callback").ok()?;
        page.query_pairs_mut()
            .append_pair(key, &value)
            .append_pair("state", &self.state);
        Some(page)
    }
}

#[derive(Default)]
pub struct SignIn(Mutex<Option<Pending>>);

impl SignIn {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Pending>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take the waiting sign-in if the link answers it. A link that does not is
    /// ignored and the sign-in goes on waiting: otherwise any page could end it.
    fn take(&self, link: &Url, now: Instant) -> Option<Url> {
        let mut waiting = self.lock();
        if waiting.as_ref()?.expired(now) {
            *waiting = None;
            return None;
        }
        let page = waiting.as_ref()?.answer(link)?;
        *waiting = None;
        Some(page)
    }
}

/// The link, when this build registers it with the operating system. The open
/// source build does not: it has no sign-in service of its own, and must not
/// answer for the official app when both are installed.
pub fn link(app: &AppHandle) -> Option<&'static str> {
    app.config()
        .plugins
        .0
        .get("deep-link")
        .is_some_and(|config| !config.is_null())
        .then_some(RETURN_LINK)
}

/// Open a sign-in the window asked for in the system browser.
pub fn begin(app: &AppHandle, url: &Url, origin: &str) {
    let Some(state) = requested_state(url) else {
        eprintln!("a sign-in was not opened: the request is not one of this app's");
        return;
    };
    // A new one replaces one the person gave up on.
    *app.state::<SignIn>().lock() = Some(Pending {
        state,
        origin: origin.to_string(),
        started: Instant::now(),
    });
    if let Err(error) = open_browser(url) {
        eprintln!("could not open the browser: {error}");
    }
}

/// Links the operating system handed to the app.
pub fn receive(app: &AppHandle, links: &[Url]) {
    let now = Instant::now();
    let page = links
        .iter()
        .find_map(|link| app.state::<SignIn>().take(link, now));
    let (Some(page), Some(window)) = (page, app.get_webview_window("main")) else {
        return;
    };
    if let Err(error) = window.navigate(page) {
        eprintln!("could not finish the sign-in: {error}");
    }
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// The address is one argument, never part of a shell command.
fn open_browser(url: &Url) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(target_os = "windows") {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    let mut child = command
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = "5b7f0c1e-0a51-4a57-9d6b-2f3f4c1d7e10";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    fn request(change: impl Fn(&str, &str) -> Option<String>) -> Url {
        let mut request = url("https://auth.example.com/oauth/authorize");
        for (key, value) in [
            ("response_type", "code"),
            ("client_id", "desktop"),
            ("redirect_uri", RETURN_LINK),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("state", STATE),
        ] {
            if let Some(value) = change(key, value) {
                request.query_pairs_mut().append_pair(key, &value);
            }
        }
        request
    }

    fn as_is(_: &str, value: &str) -> Option<String> {
        Some(value.to_string())
    }

    fn waiting(started: Instant) -> SignIn {
        SignIn(Mutex::new(Some(Pending {
            state: STATE.to_string(),
            origin: "http://127.0.0.1:51234".to_string(),
            started,
        })))
    }

    #[test]
    fn only_a_complete_pkce_request_is_opened() {
        assert_eq!(requested_state(&request(as_is)).as_deref(), Some(STATE));
        for (broken, value) in [
            ("response_type", Some("token")),
            ("redirect_uri", Some("ledgermind://auth/callback/x")),
            ("code_challenge", Some("short")),
            ("code_challenge", None),
            ("code_challenge_method", Some("plain")),
            ("code_challenge_method", None),
            ("state", Some("1")),
            ("state", None),
        ] {
            let request = request(|key, normal| {
                if key == broken {
                    value.map(str::to_string)
                } else {
                    Some(normal.to_string())
                }
            });
            assert_eq!(requested_state(&request), None, "{broken} {value:?}");
        }
        // Said twice, the service and this check could read different ones.
        let mut twice = request(as_is);
        twice.query_pairs_mut().append_pair("state", STATE);
        assert_eq!(requested_state(&twice), None);
    }

    #[test]
    fn the_browser_only_ever_gets_a_sign_in_page() {
        let query = request(as_is).query().unwrap().to_string();
        let at = |start: &str| requested_state(&url(&format!("{start}?{query}"))).is_some();
        assert!(at("http://127.0.0.1:8001/oauth/authorize"));
        assert!(at("https://example.com/realm/oauth/authorize"));
        for odd in [
            "http://auth.example.com/oauth/authorize",
            "https://auth.example.com/other",
            "https://user:pw@auth.example.com/oauth/authorize",
            "file:///oauth/authorize",
        ] {
            assert!(!at(odd), "{odd}");
        }
    }

    #[test]
    fn a_request_to_come_back_here_never_loads_in_the_window() {
        assert!(returns_here(&request(as_is)));
        assert!(returns_here(&url(
            "http://bad.example/?redirect_uri=ledgermind%3A%2F%2Fauth"
        )));
        assert!(!returns_here(&url(
            "https://auth.example.com/oauth/authorize?redirect_uri=https%3A%2F%2Fapp.example.com"
        )));
    }

    #[test]
    fn the_expected_answer_goes_to_the_page_that_asked_once() {
        let now = Instant::now();
        let sign_in = waiting(now);
        let link = url(&format!("{RETURN_LINK}?code=a%2Fb&state={STATE}&iss=x"));
        let page = sign_in.take(&link, now).unwrap();
        assert_eq!(
            page.origin().ascii_serialization(),
            "http://127.0.0.1:51234"
        );
        assert_eq!(page.path(), "/auth/callback");
        let pairs: Vec<_> = page.query_pairs().into_owned().collect();
        assert_eq!(
            pairs,
            [
                ("code".to_string(), "a/b".to_string()),
                ("state".to_string(), STATE.to_string()),
            ],
            "nothing else in the link is passed on"
        );
        assert!(sign_in.take(&link, now).is_none(), "used once");
    }

    #[test]
    fn a_refusal_is_an_answer_too() {
        let now = Instant::now();
        let link = url(&format!("{RETURN_LINK}?error=access_denied&state={STATE}"));
        let page = waiting(now).take(&link, now).unwrap();
        assert_eq!(
            page.query(),
            Some(format!("error=access_denied&state={STATE}").as_str())
        );
    }

    #[test]
    fn every_other_link_is_ignored_and_the_sign_in_goes_on_waiting() {
        let now = Instant::now();
        let sign_in = waiting(now);
        for odd in [
            format!("{RETURN_LINK}?code=abc&state=another-state-altogether"),
            format!("{RETURN_LINK}?code=abc"),
            format!("{RETURN_LINK}?state={STATE}"),
            format!("{RETURN_LINK}?code=abc&state={STATE}&state={STATE}"),
            format!("{RETURN_LINK}?code=abc&code=def&state={STATE}"),
            format!("{RETURN_LINK}?code=abc&error=x&state={STATE}"),
            format!("{RETURN_LINK}?code=&state={STATE}"),
            format!("{RETURN_LINK}?code=a%20b&state={STATE}"),
            format!("{RETURN_LINK}?error=%3Cb%3E&state={STATE}"),
            format!("{RETURN_LINK}?code=abc&state={STATE}#x"),
            format!("{RETURN_LINK}/more?code=abc&state={STATE}"),
            format!("ledgermind://auth:1/callback?code=abc&state={STATE}"),
            format!("ledgermind://workspaces/switch/local-1?code=abc&state={STATE}"),
            format!("https://auth/callback?code=abc&state={STATE}"),
        ] {
            assert!(sign_in.take(&url(&odd), now).is_none(), "{odd}");
        }
        let link = url(&format!("{RETURN_LINK}?code=abc&state={STATE}"));
        assert!(sign_in.take(&link, now).is_some());
    }

    #[test]
    fn a_late_answer_is_no_answer_and_without_a_sign_in_there_is_none() {
        let started = Instant::now();
        let link = url(&format!("{RETURN_LINK}?code=abc&state={STATE}"));
        let sign_in = waiting(started);
        let late = started + LIFETIME + Duration::from_secs(1);
        assert!(sign_in.take(&link, late).is_none());
        assert!(sign_in.take(&link, started).is_none(), "it is forgotten");
        assert!(SignIn::default().take(&link, started).is_none());
    }
}
