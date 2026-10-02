//! P02 — the No-Docker failure gate.
//!
//! Handoff §1.1: mandatory financial integration jobs FAIL loudly when the
//! engine is unavailable — a skipped suite is BLOCKED, not PASS. The only
//! opt-out is the explicit `SKIP_DOCKER_TESTS` env, reserved for local
//! non-evidence runs.

mod common;
mod finance_harness;

use finance_harness::docker::{docker_probe, gate_decision, GateDecision};

/// The pure gate-decision truth table.
#[test]
fn gate_decision_truth_table() {
    // Engine up, no opt-out → run.
    assert!(matches!(
        gate_decision(true, false),
        GateDecision::Run
    ));
    // Engine down, no opt-out → FAIL (never silent-skip).
    assert!(matches!(
        gate_decision(false, false),
        GateDecision::Fail
    ));
    // Explicit opt-out dominates either way → Skip (annotated as BLOCKED).
    assert!(matches!(
        gate_decision(true, true),
        GateDecision::Skip
    ));
    assert!(matches!(
        gate_decision(false, true),
        GateDecision::Skip
    ));
}

/// The probe itself hits the real engine — mandatory financial jobs run only
/// where `docker info` succeeds. This test asserts the probe agrees with the
/// environment it will gate on (the verification contract runs `docker info`
/// in the same environment).
#[test]
fn probe_reflects_engine() {
    let via_cli = std::process::Command::new("docker")
        .arg("info")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert_eq!(
        docker_probe(),
        via_cli,
        "probe must agree with `docker info`"
    );
    assert!(
        docker_probe(),
        "FINANCE-HARNESS-BLOCKED: `docker info` failed — mandatory financial \
         integration proofs cannot run without Docker (handoff §1.1)"
    );
}
