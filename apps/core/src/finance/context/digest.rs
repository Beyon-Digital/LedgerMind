//! Canonical dimension-set digest (handoff §5.2) — sha2 lives here alone so
//! the rest of the module tree compiles in test crates without it (the
//! container suite swaps in a same-signature stand-in for its include).

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// One `(dimension_code, value_code)` pair from caller input.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MemberSpec {
    pub dimension_code: String,
    pub value_code: String,
}

/// Canonical digest over sorted members — stable across ordering and
/// label renames. `ds1` is the digest-format version tag.
///
/// ```text
/// digest = sha256("ds1|" + join("", sorted "dim:value|")) as hex
/// ```
///
/// Members sort by `(dimension_code, value_code)`; duplicate pairs collapse
/// (sets are membership, not multiplicity).
pub fn canonical_set_digest(members: &[MemberSpec]) -> String {
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for m in members {
        seen.entry(m.dimension_code.as_str())
            .or_insert(m.value_code.as_str());
    }
    let mut h = Sha256::new();
    h.update(b"ds1|");
    for (dim, val) in &seen {
        h.update(dim.as_bytes());
        h.update(b":");
        h.update(val.as_bytes());
        h.update(b"|");
    }
    to_hex(&h.finalize())
}

/// Lowercase hex — avoids a `hex` crate dependency for one encoder.
fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}
