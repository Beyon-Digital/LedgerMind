//! Updates of the app itself. The address and the public key are in
//! `tauri.conf.json`; until the owner puts real ones there, this build never
//! asks and offers no menu item.

use std::{sync::atomic::Ordering, time::Duration};

use serde_json::Value;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_updater::UpdaterExt;

/// What stands in for the key and for the address's host until they are set.
const NO_KEY: &str = "REPLACE_WITH_UPDATE_PUBLIC_KEY";
const NO_HOST: &str = "updates.invalid";

/// Long enough for the books to open first.
const FIRST_CHECK: Duration = Duration::from_secs(30);

/// Whether the updater's configuration holds real values.
fn set_up(config: Option<&Value>) -> bool {
    let Some(config) = config else { return false };
    let key = config["pubkey"].as_str().unwrap_or_default().trim();
    let addresses = config["endpoints"].as_array().cloned().unwrap_or_default();
    !key.is_empty()
        && key != NO_KEY
        && !addresses.is_empty()
        && addresses.iter().all(|address| {
            address
                .as_str()
                .is_some_and(|a| a.starts_with("https://") && !a.contains(NO_HOST))
        })
}

pub fn configured(app: &AppHandle) -> bool {
    set_up(app.config().plugins.0.get("updater"))
}

/// Look once, a little after the start. Says nothing unless there is one.
pub fn watch(app: &AppHandle) {
    if cfg!(debug_assertions) || !configured(app) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        check(&app, false);
    });
}

/// `asked`: the person chose it from the menu, so every outcome is shown.
pub fn check(app: &AppHandle, asked: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let found = match app.updater() {
            Ok(updater) => updater.check().await,
            Err(error) => Err(error),
        };
        match found {
            Ok(Some(update)) => offer(app, update).await,
            Ok(None) if asked => say(&app, "LedgerMind is up to date."),
            Ok(None) => {}
            Err(error) => {
                eprintln!("could not look for updates: {error}");
                if asked {
                    say(&app, "Updates could not be checked. Try again later.");
                }
            }
        }
    });
}

fn say(app: &AppHandle, words: &str) {
    app.dialog().message(words).title("LedgerMind").show(|_| {});
}

async fn offer(app: AppHandle, update: tauri_plugin_updater::Update) {
    let asking = app.clone();
    let words = format!("LedgerMind {} is ready to install.", update.version);
    let wanted = tauri::async_runtime::spawn_blocking(move || {
        asking
            .dialog()
            .message(words)
            .title("LedgerMind")
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Update and restart".to_string(),
                "Later".to_string(),
            ))
            .blocking_show()
    })
    .await
    .unwrap_or(false);
    if !wanted {
        return;
    }
    // Downloaded and its signature checked before anything is closed.
    let package = match update.download(|_, _| {}, || {}).await {
        Ok(package) => package,
        Err(error) => {
            eprintln!("could not download the update: {error}");
            say(&app, "The update could not be downloaded. Try again later.");
            return;
        }
    };
    // Never in the middle of a backup or a restore.
    if app
        .state::<crate::books::Busy>()
        .0
        .swap(true, Ordering::SeqCst)
    {
        say(&app, "Finish the backup or restore first, then update.");
        return;
    }
    // On Windows the installer ends this process itself, so the database is
    // closed properly here and not in the exit handler.
    let closing = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || crate::runtime::stop(&closing)).await;
    if let Err(error) = update.install(package) {
        eprintln!("could not install the update: {error}");
    }
    // The new version, or this one again if it could not be installed.
    app.request_restart();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn placeholders_mean_no_updates() {
        assert!(!set_up(None));
        assert!(!set_up(Some(&json!({}))));
        let address = "https://updates.example.com/latest.json";
        for (key, endpoints) in [
            (NO_KEY, json!([address])),
            ("", json!([address])),
            ("dW50cnVzdGVk", json!([])),
            (
                "dW50cnVzdGVk",
                json!(["https://updates.invalid/latest.json"]),
            ),
            (
                "dW50cnVzdGVk",
                json!(["http://updates.example.com/latest.json"]),
            ),
        ] {
            let config = json!({"pubkey": key, "endpoints": endpoints});
            assert!(!set_up(Some(&config)), "{config}");
        }
        let config = json!({"pubkey": "dW50cnVzdGVk", "endpoints": [address]});
        assert!(set_up(Some(&config)));
    }

    #[test]
    fn the_shipped_configuration_is_valid_and_off_until_it_is_filled_in() {
        let shipped: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = &shipped["plugins"]["updater"];
        let key = updater["pubkey"].as_str().unwrap();
        assert_eq!(set_up(Some(updater)), key != NO_KEY);
    }
}
