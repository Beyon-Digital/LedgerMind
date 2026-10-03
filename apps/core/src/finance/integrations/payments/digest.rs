//! `finance::integrations::payments::digest` — deterministic identities
//! (handoff §7.4 / K01 precedent). Every claimed row id derives from a
//! sha256 over its identity fields; re-deliveries land on the same row
//! and dedupe through the table UNIQUEs — never through regenerated ids.
//!
//! Uses the kernel sha256/canonical_json helpers; the module stays
//! serde-free (container tests have no `serde` dep).

use uuid::Uuid;

use crate::finance::commands::digest::{canonical_json, sha256, sha256_hex};

/// Deterministic UUID v5-equivalent over `ns:name` — same input bytes,
/// same id (the K01/K03 convention).
fn id(ns: &str, name: &str) -> Uuid {
    let h = sha256(format!("{ns}|{name}").as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&h[..16]);
    // Version/variant bits — mark it as a name-derived id.
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    Uuid::from_bytes(b)
}

fn hex(data: &[u8]) -> String {
    sha256_hex(&String::from_utf8_lossy(data))
}

/// `provider_connections` row id — `(entity, provider, connection_key)`.
pub fn connection_id(entity_id: &Uuid, provider: &str, connection_key: &str) -> Uuid {
    id(
        "psp-connection",
        &format!("{entity_id}:{provider}:{connection_key}"),
    )
}

/// `provider_dispatches` row id — one dispatch per (entity, intent).
pub fn dispatch_id(entity_id: &Uuid, intent_id: &Uuid) -> Uuid {
    id("psp-dispatch", &format!("{entity_id}:{intent_id}"))
}

/// `provider_events` row id — `(entity, connection, provider_event_id)`.
pub fn provider_event_row_id(
    entity_id: &Uuid,
    connection_id: &Uuid,
    provider_event_id: &str,
) -> Uuid {
    id(
        "psp-event",
        &format!("{entity_id}:{connection_id}:{provider_event_id}"),
    )
}

/// `provider_settlement_reports` row id.
pub fn report_row_id(
    entity_id: &Uuid,
    connection_id: &Uuid,
    provider_report_id: &str,
) -> Uuid {
    id(
        "psp-settlement-report",
        &format!("{entity_id}:{connection_id}:{provider_report_id}"),
    )
}

/// `provider_settlement_lines` row id — `(report, row_index)`.
pub fn line_row_id(report_row_id: &Uuid, row_index: i64) -> Uuid {
    id(
        "psp-settlement-line",
        &format!("{report_row_id}:{row_index}"),
    )
}

/// Material digest for a normalized settlement line — re-deliveries
/// carrying different bytes under the same `provider_ref` conflict.
pub fn line_material(entry: &serde_json::Value) -> String {
    sha256_hex(&format!("psp-line|{}", canonical_json(entry)))
}

/// sha256 hex of an arbitrary byte string — used for report content.
pub fn sha256_bytes_hex(data: &[u8]) -> String {
    hex(data)
}

/// Webhook signature for the `sha256-ts-v1` verifier:
/// `hex(sha256("{secret}.{timestamp}.{raw_body}"))`.
pub fn webhook_signature(secret: &str, timestamp: i64, raw: &str) -> String {
    sha256_hex(&format!("{secret}.{timestamp}.{raw}"))
}

/// Command idempotency keys — deterministic so a replayed command hits
/// the P06 claim, never re-executes.
pub mod command_key {
    use uuid::Uuid;

    pub fn connection_open(entity: &Uuid, provider: &str, key: &str) -> String {
        format!("psp-conn-open:{entity}:{provider}:{key}")
    }
    pub fn request_activation(connection: &Uuid) -> String {
        format!("psp-conn-actreq:{connection}")
    }
    pub fn activate(connection: &Uuid) -> String {
        format!("psp-conn-activate:{connection}")
    }
    pub fn dispatch(intent: &Uuid) -> String {
        format!("psp-dispatch:{intent}")
    }
    pub fn webhook(connection: &Uuid, event: &str) -> String {
        format!("psp-webhook:{connection}:{event}")
    }
    pub fn reconcile(dispatch: &Uuid) -> String {
        format!("psp-reconcile:{dispatch}")
    }
    pub fn attest(dispatch: &Uuid, attestation: &str) -> String {
        format!("psp-attest:{dispatch}:{attestation}")
    }
    pub fn pull(connection: &Uuid, report: &str) -> String {
        format!("psp-pull:{connection}:{report}")
    }
    pub fn land(report: &Uuid) -> String {
        format!("psp-land:{report}")
    }
}

/// Dedupe keys for parked WorkItems — one open item per parked subject.
pub mod work_item_key {
    use uuid::Uuid;

    pub fn activation_required(connection: &Uuid) -> String {
        format!("psp-connection-activation:{connection}")
    }
    pub fn webhook_unregistered(provider: &str, connection_key: &str, event: &str) -> String {
        format!("psp-webhook-unregistered:{provider}:{connection_key}:{event}")
    }
    pub fn webhook_unverifiable(connection: &Uuid, event: &str) -> String {
        format!("psp-webhook-unverifiable:{connection}:{event}")
    }
    pub fn unknown_dispatch(connection: &Uuid, event: &str) -> String {
        format!("psp-event-unknown-dispatch:{connection}:{event}")
    }
    pub fn material_mismatch(dispatch: &Uuid, event: &str) -> String {
        format!("psp-event-material-mismatch:{dispatch}:{event}")
    }
    pub fn dispatch_failed(dispatch: &Uuid) -> String {
        format!("psp-dispatch-failed:{dispatch}")
    }
    pub fn dispatch_outcome_unknown(dispatch: &Uuid) -> String {
        format!("psp-dispatch-outcome-unknown:{dispatch}")
    }
    pub fn dispatch_refunded(dispatch: &Uuid) -> String {
        format!("psp-dispatch-refunded:{dispatch}")
    }
    pub fn dispatch_chargeback(dispatch: &Uuid) -> String {
        format!("psp-dispatch-chargeback:{dispatch}")
    }
    pub fn report_conflict(report: &Uuid) -> String {
        format!("psp-settlement-conflict:{report}")
    }
    pub fn line_conflict(report: &Uuid, provider_ref: &str) -> String {
        format!("psp-settlement-line-conflict:{report}:{provider_ref}")
    }
}
