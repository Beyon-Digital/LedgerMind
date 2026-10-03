//! Deterministic identities for the reconciliation service — the same
//! namespace-truncation discipline as `banking::digest` (K01) and
//! `settlements::digest` (C05): every durable identity derives from
//! caller-stable content, never clocks or RNG.

use uuid::Uuid;

use crate::finance::commands::digest::{sha256, sha256_hex};

const NS_SESSION: &str = "ledgermind/finance/recon/session/v1";
const NS_MATCH: &str = "ledgermind/finance/recon/match/v1";
const NS_ADJUSTMENT: &str = "ledgermind/finance/recon/adjustment/v1";
const NS_SESSION_EVENT: &str = "ledgermind/finance/recon/session-event/v1";
const NS_MATCH_EVENT: &str = "ledgermind/finance/recon/match-event/v1";
const NS_ADJUSTMENT_INTENT: &str = "ledgermind/finance/recon/adjustment-intent/v1";

fn derive_uuid(ns: &str, key: &str) -> Uuid {
    let hash = sha256(format!("{ns}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    Uuid::from_bytes(bytes)
}

/// A session's identity binds the entity + account + statement window —
/// re-opening the same window for the same account names the same row
/// (the material check then distinguishes replay from conflict).
pub fn session_identity(
    entity_id: &Uuid,
    bank_account_id: &Uuid,
    window_start: &str,
    window_end: &str,
) -> Uuid {
    derive_uuid(
        NS_SESSION,
        &format!("{entity_id}:{bank_account_id}:{window_start}:{window_end}"),
    )
}

/// A match's identity binds the session + engine candidate id — the
/// (session, candidate) pair can only ever name one proposal.
pub fn match_identity(session_id: &Uuid, candidate_id: &str) -> Uuid {
    derive_uuid(NS_MATCH, &format!("{session_id}:{candidate_id}"))
}

/// An adjustment's identity binds (entity, bank line, classification) —
/// the UNIQUE dedupe key — so a replay names the same row.
pub fn adjustment_identity(entity_id: &Uuid, bank_line_id: &Uuid, classification: &str) -> Uuid {
    derive_uuid(
        NS_ADJUSTMENT,
        &format!("{entity_id}:{bank_line_id}:{classification}"),
    )
}

/// Spine event identities — stable under replay.
pub fn session_event_identity(session_id: &Uuid, seq: i64) -> Uuid {
    derive_uuid(NS_SESSION_EVENT, &format!("{session_id}:{seq}"))
}

/// Spine event identities — stable under replay.
pub fn match_event_identity(match_id: &Uuid, seq: i64) -> Uuid {
    derive_uuid(NS_MATCH_EVENT, &format!("{match_id}:{seq}"))
}

/// The intent digest an approval request binds for an adjustment — the
/// caller computes the same value over the declared adjustment material;
/// `verify_binding` compares it before the journal commits.
pub fn adjustment_intent_digest(
    session_id: &Uuid,
    bank_line_id: &Uuid,
    classification: &str,
    counterpart_account_id: &Uuid,
    amount: &str,
) -> String {
    sha256_hex(&format!(
        "{NS_ADJUSTMENT_INTENT}\0{session_id}:{bank_line_id}:{classification}:{counterpart_account_id}:{amount}"
    ))
}

/// The WorkItem dedupe key for a parked bank line.
pub fn parked_line_key(bank_line_id: &Uuid) -> String {
    format!("recon-park:{bank_line_id}")
}

/// Deterministic journal-key components for `commit_journal` — the replay
/// of a commit/adjustment names the same journal rows.
pub fn match_journal_key(match_id: &Uuid, bank_line_id: &Uuid) -> String {
    format!("recon:{match_id}:{bank_line_id}#journal")
}

/// Journal key for an adjustment posting.
pub fn adjustment_journal_key(adjustment_id: &Uuid) -> String {
    format!("recon-adj:{adjustment_id}#journal")
}

/// `payments.record` `source_ref` for a produced payment — bound to the
/// bank line's stable identity so the natural key is content-derived.
pub fn produced_source_ref(bank_line_id: &Uuid) -> String {
    format!("recon:{bank_line_id}")
}
