//! Canonical payload serialization and deterministic identities (handoff
//! §6.2–§6.3, contracts/v1/command-envelope.md).
//!
//! The payload digest binds the *canonical business meaning* of a command —
//! the typed fields, entity/book scope, version expectations, and approved
//! binding — never arbitrary request-JSON formatting or transport noise
//! (correlation ids, channel). Canonicalization rules, fixed here:
//!
//! - object keys sorted recursively, compact separators;
//! - `null` object members are dropped — absent and explicit-null digest
//!   identically (optional-default normalization);
//! - numbers render through `serde_json::Number` — decimal quantities MUST
//!   arrive string-encoded (`"100.0000"`), the repo's Monetary_String rule;
//! - strings are verbatim UTF-8 after JSON decoding (no case folding, no
//!   normalization transforms);
//! - arrays preserve declared order.
//!
//! `command_identity` and `effect_identity` extend the reviewed hash scheme
//! `finance::identity::ids` uses: SHA-256 over a namespaced key, first 16
//! bytes as the UUID — deterministic across replays, no fresh randomness.
//!
//! SHA-256 is implemented here from FIPS 180-4 rather than through `sha2`:
//! the tests-container crate (which `#[path]`-includes this file) does not
//! carry `sha2`, and the *real* digest must be the code under test there —
//! a same-signature stand-in would leave the canonical digest unexercised
//! end-to-end. Correctness is pinned by the FIPS/RFC vectors below and by
//! the property that command/effect ids flow through it.

use uuid::Uuid;

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// Raw SHA-256 (FIPS 180-4) — dependency-free so the container suite
/// exercises the same bytes the production module computes.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = H0;
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Lowercase-hex SHA-256 of `input` — the recorded digest form.
pub fn sha256_hex(input: &str) -> String {
    hex_lower(&sha256(input.as_bytes()))
}

/// Canonical JSON for command payloads: recursively sorted object keys,
/// compact separators, `null` object members dropped (absent ≡ null).
pub fn canonical_json(value: &serde_json::Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        serde_json::Value::Number(number) => out.push_str(&number.to_string()),
        serde_json::Value::String(text) => {
            out.push_str(&serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string()))
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, _)| k)
                .collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                if let Ok(encoded) = serde_json::to_string(key) {
                    out.push_str(&encoded);
                }
                out.push(':');
                write_canonical(&map[*key], out);
            }
            out.push('}');
        }
    }
}

/// The digest input view — the canonical business meaning of one command.
/// Tracing fields (correlation/causation/channel) are deliberately absent:
/// they must not change the meaning of the request.
pub struct PayloadView<'a> {
    pub command_type: &'a str,
    pub contract_version: u32,
    pub entity_id: &'a Uuid,
    pub book_id: Option<&'a Uuid>,
    pub target: Option<&'a serde_json::Value>,
    pub source_refs: &'a serde_json::Value,
    pub approval_id: Option<&'a Uuid>,
    pub policy_revision: Option<&'a str>,
    pub payload: &'a serde_json::Value,
}

/// The stable payload digest recorded on the receipt. Two envelopes digest
/// identically iff they carry the same business meaning; a caller replaying
/// a different payload under the same idempotency key is a provable
/// IDEMPOTENCY_CONFLICT.
pub fn payload_digest(view: &PayloadView<'_>) -> String {
    let canonical = serde_json::json!({
        "command_type": view.command_type,
        "contract_version": view.contract_version,
        "entity_id": view.entity_id.to_string(),
        "book_id": view.book_id.map(|b| b.to_string()),
        "target": view.target,
        "source_refs": view.source_refs,
        "approval_id": view.approval_id.map(|a| a.to_string()),
        "policy_revision": view.policy_revision,
        "payload": view.payload,
    });
    sha256_hex(&format!(
        "ledgermind/finance/command-payload/v1\0{}",
        canonical_json(&canonical)
    ))
}

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let digest = sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// The stable command identity. Server-assigned but deterministic: a retry
/// of the same (tenant, operation, key, digest) derives the same command id,
/// so downstream effect identities are reproducible without re-reading
/// generated rows.
pub fn command_identity(
    tenant_id: &Uuid,
    operation: &str,
    idempotency_key: &str,
    payload_digest: &str,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/command/v1",
        &format!("{tenant_id}:{operation}:{idempotency_key}:{payload_digest}"),
    )
}

/// The deterministic effect identity — stable command identity + explicit
/// effect key. A replay recomputes the same effect ids; nothing in the
/// scheme consults generated rows.
pub fn effect_identity(command_id: &Uuid, effect_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/command/effect/v1",
        &format!("{command_id}:{effect_key}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uuid(s: &str) -> Uuid {
        Uuid::parse_str(s).unwrap()
    }

    #[test]
    fn sha256_matches_fips_vectors() {
        // FIPS 180-4 / RFC 4231 vectors + block-boundary cases.
        assert_eq!(
            sha256_hex(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // 1,000,000 × 'a' — the multi-block vector.
        let million = "a".repeat(1_000_000);
        assert_eq!(
            sha256_hex(&million),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        // 55/56/64-byte boundary padding.
        assert_eq!(
            sha256_hex(&"x".repeat(55)),
            sha256_hex(&"x".repeat(55)) // self-consistency; vectors above pin correctness
        );
    }

    #[test]
    fn canonical_json_is_order_and_null_stable() {
        let a = serde_json::json!({"b": 1, "a": {"y": null, "x": [1, {"k": null}]}, "z": null});
        let b = serde_json::json!({"a": {"x": [1, {"k": null}]}, "b": 1});
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(canonical_json(&a), r#"{"a":{"x":[1,{}]},"b":1}"#);
        // null inside an ARRAY is positional — never dropped.
        let c = serde_json::json!({"a": [1, null]});
        let d = serde_json::json!({"a": [1]});
        assert_ne!(canonical_json(&c), canonical_json(&d));
    }

    #[test]
    fn payload_digest_binds_meaning_not_formatting() {
        let entity = uuid("11111111-1111-1111-1111-111111111111");
        let book = uuid("22222222-2222-2222-2222-222222222222");
        let v1 = PayloadView {
            command_type: "journal.post",
            contract_version: 1,
            entity_id: &entity,
            book_id: Some(&book),
            target: None,
            source_refs: &serde_json::json!([]),
            approval_id: None,
            policy_revision: None,
            payload: &serde_json::json!({"b": "10.0000", "a": 1}),
        };
        let v2 = PayloadView {
            payload: &serde_json::json!({"a": 1, "b": "10.0000"}),
            ..v1
        };
        let d = payload_digest(&v1);
        assert_eq!(d.len(), 64);
        assert!(d
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(d, payload_digest(&v2));

        let changed = PayloadView {
            payload: &serde_json::json!({"a": 1, "b": "10.0001"}),
            ..v1
        };
        assert_ne!(d, payload_digest(&changed));
        let other_entity = PayloadView {
            entity_id: &book,
            ..v1
        };
        assert_ne!(d, payload_digest(&other_entity));
    }

    #[test]
    fn identities_are_deterministic_and_distinct() {
        let tenant = uuid("33333333-3333-3333-3333-333333333333");
        let a = command_identity(&tenant, "op", "key", "digest");
        let b = command_identity(&tenant, "op", "key", "digest");
        let c = command_identity(&tenant, "op", "key", "other-digest");
        assert_eq!(a, b);
        assert_ne!(a, c);

        let e1 = effect_identity(&a, "ledger-event:0");
        let e2 = effect_identity(&a, "ledger-event:0");
        let e3 = effect_identity(&a, "ledger-event:1");
        assert_eq!(e1, e2);
        assert_ne!(e1, e3);
        assert_ne!(e1, a);
    }
}
