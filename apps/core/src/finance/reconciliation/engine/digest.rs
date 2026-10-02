//! Content-derived digests (handoff §12.2: "stable candidate IDs:
//! deterministic content-derived, sha256 namespace-truncation like
//! `finance/*/digest.rs`, not random").
//!
//! Two digests:
//! - [`subject_residual_digest`] — binds one subject's (ref, residual,
//!   version) tuple. Validation recomputes it so a candidate can never be
//!   accepted against a drifted subject, and K03's transaction can lock on
//!   it.
//! - [`candidate_id`] — binds (rule, policy identity, sorted member content
//!   incl. allocated amounts, observed versions and residuals). Same inputs
//!   → same id, order-independent by construction (members sort by
//!   canonical ref inside the preimage).
//!
//! Both reuse `commands::digest::sha256` — the dep-free kernel impl — with
//! namespaced `tag + "\0" + payload` preimages, same convention as
//! `commands::digest` and `evidence::digest`.

use super::candidates::MatchCandidate;
use super::types::ReconciliationSubject;
use crate::finance::commands::digest;

/// Domain namespace for candidate digests — never collides with command or
/// evidence digests.
const CANDIDATE_TAG: &str = "ledgermind/finance/recon/candidate/v1";
/// Domain namespace for per-subject residual locks.
const SUBJECT_TAG: &str = "ledgermind/finance/recon/subject/v1";
/// Domain namespace for the whole-set model digest.
const MODEL_TAG: &str = "ledgermind/finance/recon/model/v1";

/// Digest of a subject's lockable content: canonical ref, residual amount,
/// currency, source version.
pub fn subject_residual_digest(subject: &ReconciliationSubject) -> String {
    let preimage = format!(
        "{}|{}|{}|{}",
        subject.subject_ref().canonical(),
        subject.residual().amount(),
        subject.residual().currency().as_str(),
        subject.source_version(),
    );
    digest::sha256_hex(&format!("{SUBJECT_TAG}\0{preimage}"))
}

/// A candidate's stable id — full 64-hex sha256 over the namespaced
/// preimage of rule + policy + sorted member content. Deterministic and
/// order-independent: members are pre-sorted by canonical ref before the
/// candidate is built.
pub fn candidate_id(candidate: &MatchCandidate) -> String {
    let mut members = String::new();
    for a in candidate.allocations() {
        members.push_str(&format!(
            "{}|{}|{}|{}|{}|{};",
            a.side().code(),
            a.subject_ref().canonical(),
            a.amount().amount(),
            a.amount().currency().as_str(),
            a.observed_version(),
            a.observed_residual().amount(),
        ));
    }
    let preimage = format!(
        "{}|{}|{}|{}",
        candidate.rule().code(),
        candidate.policy_id(),
        candidate.policy_version(),
        members,
    );
    digest::sha256_hex(&format!("{CANDIDATE_TAG}\0{preimage}"))
}

/// Digest of an entire generated candidate set — one value a caller can
/// compare across runs (determinism check) without diffing members.
pub fn model_digest(candidate_ids: &std::collections::BTreeSet<String>) -> String {
    let mut preimage = String::new();
    for id in candidate_ids {
        preimage.push_str(id);
        preimage.push(';');
    }
    digest::sha256_hex(&format!("{MODEL_TAG}\0{preimage}"))
}
