//! Deterministic evidence identities (§9.3/§9.4).
//!
//! Every persisted id derives from content + scope: callers never supply
//! uuids. Same inputs → same id → re-assertion dedupes onto the existing
//! row. Hash inputs are length-prefixed so field concatenation can never
//! collide across boundaries, and a domain tag keeps identities from
//! crossing kinds.

use uuid::Uuid;

use crate::finance::commands::digest;

fn hash_parts(tag: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut buf = Vec::with_capacity(128);
    buf.extend_from_slice(&(tag.len() as u64).to_le_bytes());
    buf.extend_from_slice(tag.as_bytes());
    for part in parts {
        buf.extend_from_slice(&(part.len() as u64).to_le_bytes());
        buf.extend_from_slice(part);
    }
    digest::sha256(&buf)
}

fn uuid_from(bytes: [u8; 32]) -> Uuid {
    let mut raw = [0u8; 16];
    raw.copy_from_slice(&bytes[..16]);
    Uuid::from_bytes(raw)
}

/// `evidence_id` := H(entity, checksum, document_type, book) — identical
/// content in the same scope lands on the same object (§9.3 dedupe); the
/// same content in a different entity/book is a different object.
pub fn evidence_identity(
    entity_id: &Uuid,
    checksum_sha256: &str,
    document_type: &str,
    book_id: Option<&Uuid>,
) -> Uuid {
    uuid_from(hash_parts(
        "evidence-object/v1",
        &[
            entity_id.as_bytes().as_slice(),
            checksum_sha256.as_bytes(),
            document_type.as_bytes(),
            book_id.map(|b| b.as_bytes().as_slice()).unwrap_or(&[]),
        ],
    ))
}

/// `version_id` := H(evidence, version_no, content checksum).
pub fn version_identity(evidence_id: &Uuid, version_no: i32, checksum: &str) -> Uuid {
    uuid_from(hash_parts(
        "evidence-version/v1",
        &[
            evidence_id.as_bytes().as_slice(),
            &version_no.to_le_bytes(),
            checksum.as_bytes(),
        ],
    ))
}

/// `link_id` := H(evidence, kind, target) — the edge identity (§9.4). A
/// COMMAND_EFFECT edge binds the ordinal via `effect_index`.
pub fn link_identity(
    evidence_id: &Uuid,
    link_kind: &str,
    target_kind: &str,
    target_id: &Uuid,
    effect_index: Option<i32>,
) -> Uuid {
    uuid_from(hash_parts(
        "evidence-link/v1",
        &[
            evidence_id.as_bytes().as_slice(),
            link_kind.as_bytes(),
            target_kind.as_bytes(),
            target_id.as_bytes().as_slice(),
            &effect_index.unwrap_or(-1).to_le_bytes(),
        ],
    ))
}

/// `run_id` := H(version, parser signature, output signature) — the same
/// parser producing the same output on the same version dedupes; a parser
/// bump or new output is a new run (§9.6).
pub fn run_identity(
    evidence_version_id: &Uuid,
    parser_name: &str,
    parser_version: &str,
    model_name: Option<&str>,
    model_version: Option<&str>,
    status: &str,
    output_signature: &str,
) -> Uuid {
    uuid_from(hash_parts(
        "extraction-run/v1",
        &[
            evidence_version_id.as_bytes().as_slice(),
            parser_name.as_bytes(),
            parser_version.as_bytes(),
            model_name.unwrap_or("").as_bytes(),
            model_version.unwrap_or("").as_bytes(),
            status.as_bytes(),
            output_signature.as_bytes(),
        ],
    ))
}

/// Canonical output signature for an extraction run — canonical JSON of
/// (extracted_fields, field_confidences, source_refs, warnings).
pub fn extraction_signature(input: &serde_json::Value) -> String {
    digest::sha256_hex(&digest::canonical_json(input))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_id_is_deterministic_and_scope_bound() {
        let entity = Uuid::new_v4();
        let book = Uuid::new_v4();
        let checksum = "a".repeat(64);
        let a = evidence_identity(&entity, &checksum, "SOURCE_DOCUMENT", Some(&book));
        let again = evidence_identity(&entity, &checksum, "SOURCE_DOCUMENT", Some(&book));
        assert_eq!(a, again);
        // Every identity input perturbs the result.
        assert_ne!(
            a,
            evidence_identity(&Uuid::new_v4(), &checksum, "SOURCE_DOCUMENT", Some(&book))
        );
        assert_ne!(
            a,
            evidence_identity(&entity, &"b".repeat(64), "SOURCE_DOCUMENT", Some(&book))
        );
        assert_ne!(
            a,
            evidence_identity(&entity, &checksum, "COMPUTED_ARTIFACT", Some(&book))
        );
        assert_ne!(
            a,
            evidence_identity(&entity, &checksum, "SOURCE_DOCUMENT", None)
        );
    }

    #[test]
    fn link_id_binds_the_effect_ordinal() {
        let ev = Uuid::new_v4();
        let target = Uuid::new_v4();
        let base = link_identity(&ev, "SUPPORTING", "COMMAND_EFFECT", &target, Some(0));
        assert_ne!(
            base,
            link_identity(&ev, "SUPPORTING", "COMMAND_EFFECT", &target, Some(1))
        );
        assert_ne!(
            base,
            link_identity(&ev, "APPROVED_BY", "COMMAND_EFFECT", &target, Some(0))
        );
        assert_ne!(
            base,
            link_identity(&ev, "SUPPORTING", "COMMAND_RECEIPT", &target, None)
        );
    }

    #[test]
    fn run_id_binds_parser_and_output() {
        let version = Uuid::new_v4();
        let sig = extraction_signature(&serde_json::json!({"fields": {"a": 1}}));
        let a = run_identity(&version, "pdf-v1", "1.0", None, None, "COMPLETED", &sig);
        assert_ne!(
            a,
            run_identity(&version, "pdf-v1", "1.1", None, None, "COMPLETED", &sig)
        );
        let other = extraction_signature(&serde_json::json!({"fields": {"a": 2}}));
        assert_ne!(
            a,
            run_identity(&version, "pdf-v1", "1.0", None, None, "COMPLETED", &other)
        );
    }

    #[test]
    fn length_prefixing_blocks_boundary_collisions() {
        // "ab"+"c" vs "a"+"bc" must not collide.
        let mut buf1 = Vec::new();
        let mut buf2 = Vec::new();
        // Recreate the hash_parts framing directly.
        for part in ["ab", "c"] {
            buf1.extend_from_slice(&(part.len() as u64).to_le_bytes());
            buf1.extend_from_slice(part.as_bytes());
        }
        for part in ["a", "bc"] {
            buf2.extend_from_slice(&(part.len() as u64).to_le_bytes());
            buf2.extend_from_slice(part.as_bytes());
        }
        assert_ne!(digest::sha256(&buf1), digest::sha256(&buf2));
    }
}
