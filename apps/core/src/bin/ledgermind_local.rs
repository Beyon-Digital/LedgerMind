//! `ledgermind-local` — the headless local server binary.
//!
//! Boots the embedded-Postgres data plane under the user's data dir and
//! serves the full LedgerMind perimeter plus the local routes on
//! `127.0.0.1` (default port 8480, `LEDGERMIND_LOCAL_PORT` to override):
//!
//! ```text
//! ledgermind-local                 # serve with platform data dir
//! ledgermind-local --data-dir PATH # explicit data root
//! ledgermind-local --port 9090     # explicit port (0 = pick free)
//! ```

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

fn main() {
    if let Some(code) = core_lib::document_process::maybe_run_worker() {
        std::process::exit(code);
    }
    run();
}

#[tokio::main]
async fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "core=info,ledgermind_local=info".into()),
        )
        .init();

    let mut options = core_lib::local::LocalOptions::default();
    // A managed parent (the desktop shell) writes this launch's secret as the
    // first line of stdin; the same pipe's EOF later stops the runtime.
    if std::env::var(core_lib::local::launch::LAUNCH_STDIN_ENV).as_deref() == Ok("1") {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() || line.trim().is_empty() {
            eprintln!("no launch secret arrived on stdin");
            std::process::exit(2);
        }
        options.launch_secret = Some(line.trim().to_string());
        // The second line is the keychain key for saved sign-ins.
        if std::env::var(core_lib::local::tokens::KEY_STDIN_ENV).as_deref() == Ok("1") {
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line).is_ok() && !line.trim().is_empty() {
                options.session_key = Some(line.trim().to_string());
            }
        }
    }
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => {
                options.data_dir = args.next().map(PathBuf::from);
            }
            "--web-dir" => {
                options.web_dir = args.next().map(PathBuf::from);
            }
            "--port" => {
                options.port = args.next().and_then(|p| p.parse().ok());
            }
            "--version" | "-V" => {
                println!("ledgermind-local {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--help" | "-h" => {
                println!(
                    "ledgermind-local — run LedgerMind fully on this machine\n\n\
                     OPTIONS\n  --data-dir PATH   Persistent data root (embedded postgres + media)\n  \
                     --web-dir PATH    Prebuilt web bundle (default: beside the binary)\n  \
                     --port N          Loopback port (default 8480, 0 = pick a free one)\n\n\
                     ENV\n  LEDGERMIND_DATA_DIR, LEDGERMIND_LOCAL_PORT, LEDGERMIND_WEB_DIR,\n  \
                     LEDGERMIND_CLOUD_* (hosted inference), LEDGERMIND_AUTH_* (cloud sign-in)\n\n\
                     Session tokens need the launch secret, published to <data>/launch-secret."
                );
                return;
            }
            other => {
                eprintln!("unknown argument: {other} (try --help)");
                std::process::exit(2);
            }
        }
    }

    // Crash-proofing: leave a breadcrumb for the next boot + crash report.
    static STARTED: AtomicBool = AtomicBool::new(false);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("ledgermind-local panicked: {info}");
        if STARTED.load(Ordering::SeqCst) {
            eprintln!("the local data dir is left intact — restart is safe");
        }
        default_hook(info);
    }));

    if let Err(e) = core_lib::local::run_server(&options).await {
        STARTED.store(true, Ordering::SeqCst);
        eprintln!("ledgermind-local failed: {e}");
        std::process::exit(1);
    }
}
