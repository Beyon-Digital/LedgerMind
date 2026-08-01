//! What the crate must and must not expose (Requirements 1.8, 1.9).
//!
//! Two obligations are pinned here, both of them *absences*, which is why they
//! need explicit tests: nothing else in the suite would notice if a gRPC
//! listener appeared on the default build, or if the frozen proto contract
//! drifted by a byte.
//!
//! # On testing an absence without testing nothing
//!
//! "No listener is bound" is trivially satisfiable by a test that observes
//! nothing at all, so the listener assertions here are built around an
//! instrument whose sensitivity is itself verified:
//!
//! 1. [`the_listener_probe_detects_a_listener_and_its_absence`] binds a real
//!    socket, confirms the probe reports it, releases the socket, and confirms
//!    the probe stops reporting it. The instrument therefore demonstrably
//!    distinguishes the two states.
//! 2. [`the_default_build_binds_no_ledger_grpc_listener`] then applies that same
//!    instrument to [`finops_ledger::LEDGER_GRPC_PORT`] after building and
//!    *exercising* the default ledger, and additionally binds the port itself —
//!    which can only succeed if nothing else holds it.
//!
//! `crates/finops-ledger/src/grpc.rs` carries the mirror-image control: with the
//! feature enabled, the same probe against a running server reports `true`.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use finops_ledger::{CommitCommand, CommitOutcome, InProcessLedger, LEDGER_GRPC_PORT, LedgerCore};
use sha2::{Digest, Sha256};

/// SHA-256 of `crates/finops-ledger/proto/ledger.proto`, taken from the Legacy
/// `apps/ledger/proto/ledger.proto` at the commit this port was cut from.
///
/// This digest is the baseline. It survives the removal of `apps/ledger` in the
/// cutover phase, which the cross-check below does not.
const LEDGER_PROTO_SHA256: &str =
    "86c70930108afb0a7bcb56014ff3bb9a82613c87d619157517251cb0ef657c29";

/// Byte length of the same file. Redundant with the digest by design: a length
/// mismatch names *what* changed far more legibly than a hex diff does.
const LEDGER_PROTO_LEN: usize = 1_144;

/// How long the probe waits for a connection before calling the port silent.
///
/// Generous relative to a loopback connect, which either completes or is
/// refused in microseconds.
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn workspace_root() -> PathBuf {
    crate_root()
        .parent()
        .and_then(Path::parent)
        .expect("finops-ledger must be located under <workspace>/crates")
        .to_path_buf()
}

/// Whether anything accepts a TCP connection on `127.0.0.1:port`.
fn something_is_listening_on(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        PROBE_TIMEOUT,
    )
    .is_ok()
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn the_listener_probe_detects_a_listener_and_its_absence() {
    // Calibration for the assertion that follows. Without this, "nothing is
    // listening" would rest on an instrument that might simply never report
    // anything.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("an ephemeral port binds");
    let port = listener
        .local_addr()
        .expect("a bound listener has a local address")
        .port();

    assert!(
        something_is_listening_on(port),
        "the probe must detect a socket that is genuinely bound"
    );

    drop(listener);

    assert!(
        !something_is_listening_on(port),
        "the probe must stop detecting the socket once it is released"
    );
}

#[tokio::test]
async fn the_default_build_binds_no_ledger_grpc_listener() {
    // Build the ledger the way the unified backend does, and put it to work:
    // the claim is that *using* the ledger opens no port, which a test that
    // merely constructed it would not establish.
    let ledger: Arc<dyn LedgerCore> = Arc::new(InProcessLedger::new());

    let outcome = ledger
        .commit(CommitCommand {
            expected_version: 41,
            ..CommitCommand::default()
        })
        .await;
    assert_eq!(outcome, CommitOutcome::accepted(42));
    assert!(ledger.rebuild("tenant-1", "agg-1").await.complete);

    assert!(
        !something_is_listening_on(LEDGER_GRPC_PORT),
        "the default build must leave port {LEDGER_GRPC_PORT} silent"
    );

    // The stronger form of the same claim: the port is not merely refusing
    // connections, it is unclaimed. A listener held by this process — the
    // failure mode being guarded against — would make this bind fail.
    let bound = TcpListener::bind((Ipv4Addr::UNSPECIFIED, LEDGER_GRPC_PORT));
    assert!(
        bound.is_ok(),
        "port {LEDGER_GRPC_PORT} must be unclaimed on the default build, but binding it failed: {:?}",
        bound.err()
    );
}

#[test]
fn the_default_feature_set_excludes_grpc() {
    // Read from the manifest rather than from `cfg!(feature = "grpc")`, which
    // would only describe how this test binary happens to have been compiled
    // and would contradict itself under `--features grpc`. The manifest is the
    // artefact Requirement 1.9 actually constrains.
    let manifest = fs::read_to_string(crate_root().join("Cargo.toml"))
        .expect("the crate manifest must be readable");
    let features = manifest
        .split("\n[")
        .find(|section| section.starts_with("features]"))
        .expect("the manifest must declare a [features] section");

    let default_set = features
        .lines()
        .find(|line| line.trim_start().starts_with("default"))
        .expect("the manifest must declare a default feature set explicitly");

    assert_eq!(
        default_set.trim(),
        "default = []",
        "the default feature set must stay empty"
    );
    assert!(
        features.contains("grpc = ["),
        "the grpc feature must still be declared, just not defaulted"
    );
}

#[test]
fn the_proto_contract_matches_its_pinned_baseline() {
    let proto = fs::read(crate_root().join("proto").join("ledger.proto"))
        .expect("the crate must carry proto/ledger.proto");

    assert_eq!(
        proto.len(),
        LEDGER_PROTO_LEN,
        "proto/ledger.proto changed length; the wire contract is frozen"
    );
    assert_eq!(
        hex_digest(&proto),
        LEDGER_PROTO_SHA256,
        "proto/ledger.proto no longer matches its pinned digest; the wire contract is frozen"
    );
}

#[test]
fn the_proto_contract_is_byte_identical_to_the_legacy_copy() {
    // A transitional cross-check: it holds only while `apps/ledger` is still in
    // the tree (it is removed in the cutover task), which is precisely the
    // window in which the two copies could silently diverge. The digest test
    // above is the baseline that outlives it, so this skipping cleanly once the
    // Legacy tree is gone loses no coverage.
    let legacy = workspace_root()
        .join("apps")
        .join("ledger")
        .join("proto")
        .join("ledger.proto");
    let Ok(legacy_bytes) = fs::read(&legacy) else {
        return;
    };

    let ported = fs::read(crate_root().join("proto").join("ledger.proto"))
        .expect("the crate must carry proto/ledger.proto");

    assert_eq!(
        hex_digest(&ported),
        hex_digest(&legacy_bytes),
        "the ported proto must be byte-identical to {}",
        legacy.display()
    );
}
