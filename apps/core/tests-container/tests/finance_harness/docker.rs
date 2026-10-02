//! Mandatory-Docker gate for financial integration proofs.
//!
//! Handoff §1.1: "Some container tests can skip when Docker is missing. A
//! green exit with skipped DB proofs is BLOCKED, not PASS." The finance
//! harness is the verification substrate for every mandatory financial
//! integration job that follows (P05, P06, …): it must fail loudly when the
//! engine is absent rather than report a false green.
//!
//! `SKIP_DOCKER_TESTS` remains the repo-wide developer opt-out for local,
//! non-evidence runs — honored here but marked on stderr with a
//! `FINANCE-HARNESS-SKIPPED … BLOCKED` line so the result can never be
//! mistaken for an executed proof.

/// What the gate resolved for one test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerGate {
    /// `docker info` succeeded — run the real-DB proof.
    Ready,
    /// `SKIP_DOCKER_TESTS` was set — caller must return early; the suite
    /// records itself as BLOCKED, never as executed.
    Skipped,
}

/// Pure gate decision (unit-testable without an engine).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateDecision {
    /// Engine present, no opt-out — execute.
    Run,
    /// Developer opt-out present — skip loudly.
    Skip,
    /// Mandatory job but no engine — fail hard.
    Fail,
}

/// Gate truth table: skip only when explicitly requested; missing engine is
/// a hard failure for mandatory jobs, never a silent pass.
pub fn gate_decision(docker_ok: bool, skip_env_set: bool) -> GateDecision {
    if skip_env_set {
        GateDecision::Skip
    } else if docker_ok {
        GateDecision::Run
    } else {
        GateDecision::Fail
    }
}

/// `docker info` probe. Cheap (sub-second); run once per test at entry.
pub fn docker_probe() -> bool {
    std::process::Command::new("docker")
        .arg("info")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Call at the top of every `finance_harness_*` test:
///
/// ```ignore
/// let Some(h) = finance_harness::fixtures::FinanceHarness::boot("test_name").await
/// else { return };
/// ```
///
/// or directly:
///
/// ```ignore
/// let DockerGate::Ready = require_docker("test_name").await else { return };
/// ```
///
/// Panics when the engine is missing without an explicit opt-out — the
/// mandated failure mode for mandatory financial integration jobs.
pub async fn require_docker(test_name: &str) -> DockerGate {
    let skip_env_set = std::env::var("SKIP_DOCKER_TESTS").is_ok();
    match gate_decision(docker_probe(), skip_env_set) {
        GateDecision::Run => DockerGate::Ready,
        GateDecision::Skip => {
            eprintln!(
                "FINANCE-HARNESS-SKIPPED {test_name}: SKIP_DOCKER_TESTS set — a \
                 skipped finance integration suite is BLOCKED, not PASS \
                 (handoff §1.1, §22.3)"
            );
            DockerGate::Skipped
        }
        GateDecision::Fail => panic!(
            "FINANCE-HARNESS-BLOCKED {test_name}: `docker info` failed — mandatory \
             financial integration proofs cannot run without Docker and a skipped \
             suite is BLOCKED, not PASS (handoff §1.1). Restore the engine, or set \
             SKIP_DOCKER_TESTS for a local non-evidence run only."
        ),
    }
}
