//! Evidence kernel row/value types (handoff §9).
//!
//! `EvidenceObject`/`EvidenceVersion`/`EvidenceLink`/`ExtractionRun` mirror
//! the tenant tables byte-for-byte; ids are deterministic derivations
//! (digest.rs), never caller-supplied. The typed vocabularies
//! (`LinkKind`, `TargetKind`, `RetentionClass`, …) are closed at storage
//! level and decode-checked on read — an unknown token is a retryable
//! storage error, never a silent coerce.

use chrono::{DateTime, Utc};

use uuid::Uuid;

use super::error::EvidenceError;

/// Where the bytes entered from (§9.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginChannel {
    Api,
    Web,
    Email,
    BatchImport,
    Async,
}

impl OriginChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Api => "API",
            Self::Web => "WEB",
            Self::Email => "EMAIL",
            Self::BatchImport => "BATCH_IMPORT",
            Self::Async => "ASYNC",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "API" => Ok(Self::Api),
            "WEB" => Ok(Self::Web),
            "EMAIL" => Ok(Self::Email),
            "BATCH_IMPORT" => Ok(Self::BatchImport),
            "ASYNC" => Ok(Self::Async),
            _ => Err(EvidenceError::forbidden("origin_channel_unknown")),
        }
    }
}

/// Retention classification (§9.5). TRANSIENT objects are eligible for
/// minimization once unlinked; STANDARD/ACCOUNTING are retained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionClass {
    Standard,
    Accounting,
    Transient,
}

impl RetentionClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standard => "STANDARD",
            Self::Accounting => "ACCOUNTING",
            Self::Transient => "TRANSIENT",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "STANDARD" => Ok(Self::Standard),
            "ACCOUNTING" => Ok(Self::Accounting),
            "TRANSIENT" => Ok(Self::Transient),
            _ => Err(EvidenceError::forbidden("retention_class_unknown")),
        }
    }
}

/// Malware/content scan verdict carried on the object (§9.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanStatus {
    Pending,
    Clean,
    Rejected,
    Failed,
}

impl ScanStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Clean => "CLEAN",
            Self::Rejected => "REJECTED",
            Self::Failed => "FAILED",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "PENDING" => Ok(Self::Pending),
            "CLEAN" => Ok(Self::Clean),
            "REJECTED" => Ok(Self::Rejected),
            "FAILED" => Ok(Self::Failed),
            _ => Err(EvidenceError::retryable("scan_status_decode")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncryptionStatus {
    Unknown,
    Encrypted,
    Unencrypted,
}

impl EncryptionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unknown => "UNKNOWN",
            Self::Encrypted => "ENCRYPTED",
            Self::Unencrypted => "UNENCRYPTED",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "UNKNOWN" => Ok(Self::Unknown),
            "ENCRYPTED" => Ok(Self::Encrypted),
            "UNENCRYPTED" => Ok(Self::Unencrypted),
            _ => Err(EvidenceError::retryable("encryption_status_decode")),
        }
    }
}

/// The typed provenance edges (§9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// The evidence justifies the target (source doc for a posting).
    Supporting,
    /// The evidence was produced from the target (computed artifact).
    DerivedFrom,
    /// A human/policy approval bound to the target.
    ApprovedBy,
    /// This evidence supersedes the target evidence (never a mutation).
    Supersedes,
}

impl LinkKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Supporting => "SUPPORTING",
            Self::DerivedFrom => "DERIVED_FROM",
            Self::ApprovedBy => "APPROVED_BY",
            Self::Supersedes => "SUPERSEDES",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "SUPPORTING" => Ok(Self::Supporting),
            "DERIVED_FROM" => Ok(Self::DerivedFrom),
            "APPROVED_BY" => Ok(Self::ApprovedBy),
            "SUPERSEDES" => Ok(Self::Supersedes),
            _ => Err(EvidenceError::forbidden("link_kind_unknown")),
        }
    }
}

/// What an edge can point at (§9.4 target vocabulary). All kinds are
/// tenant-resolvable; `authorization_claim` targets live catalog-side and
/// are deferred to the claims integration (registration.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetKind {
    CommandReceipt,
    /// `target_id` is the receipt's `command_id`; `detail.effect_index`
    /// picks the row inside `command_effects` (which has no uuid key).
    CommandEffect,
    /// A journal entry aggregate id (events/projected_ledger_entries —
    /// tenant-scope existence is the scope proof).
    JournalEntry,
    MediaObject,
    EvidenceObject,
}

impl TargetKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CommandReceipt => "COMMAND_RECEIPT",
            Self::CommandEffect => "COMMAND_EFFECT",
            Self::JournalEntry => "JOURNAL_ENTRY",
            Self::MediaObject => "MEDIA_OBJECT",
            Self::EvidenceObject => "EVIDENCE_OBJECT",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "COMMAND_RECEIPT" => Ok(Self::CommandReceipt),
            "COMMAND_EFFECT" => Ok(Self::CommandEffect),
            "JOURNAL_ENTRY" => Ok(Self::JournalEntry),
            "MEDIA_OBJECT" => Ok(Self::MediaObject),
            "EVIDENCE_OBJECT" => Ok(Self::EvidenceObject),
            _ => Err(EvidenceError::forbidden("target_kind_unknown")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStatus {
    Asserted,
    Verified,
}

impl LinkStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Asserted => "ASSERTED",
            Self::Verified => "VERIFIED",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "ASSERTED" => Ok(Self::Asserted),
            "VERIFIED" => Ok(Self::Verified),
            _ => Err(EvidenceError::retryable("link_status_decode")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractionStatus {
    Completed,
    Partial,
    Failed,
}

impl ExtractionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Completed => "COMPLETED",
            Self::Partial => "PARTIAL",
            Self::Failed => "FAILED",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "COMPLETED" => Ok(Self::Completed),
            "PARTIAL" => Ok(Self::Partial),
            "FAILED" => Ok(Self::Failed),
            _ => Err(EvidenceError::retryable("extraction_status_decode")),
        }
    }
}

/// The single review decision on an extraction run (§9.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    Confirmed,
    Corrected,
    Rejected,
}

impl ReviewDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Confirmed => "CONFIRMED",
            Self::Corrected => "CORRECTED",
            Self::Rejected => "REJECTED",
        }
    }

    pub fn parse(s: &str) -> Result<Self, EvidenceError> {
        match s {
            "CONFIRMED" => Ok(Self::Confirmed),
            "CORRECTED" => Ok(Self::Corrected),
            "REJECTED" => Ok(Self::Rejected),
            _ => Err(EvidenceError::retryable("review_decision_decode")),
        }
    }
}

/// Traversal direction for `provenance` queries (§9.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceDirection {
    /// Evidence that justifies this node, plus what that evidence derives
    /// from / supersedes — walking backwards up the chain.
    Ancestors,
    /// What this evidence flows into — its targets and their consumers.
    Descendants,
}

// ---------------------------------------------------------------------------
// Row mirrors

/// One `evidence_objects` row (§9.3) — the write-once anchor.
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceObject {
    pub evidence_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub document_type: String,
    pub origin_channel: OriginChannel,
    pub received_at: DateTime<Utc>,
    pub retention_class: RetentionClass,
    pub source_media_object_id: Option<Uuid>,
    pub source_bucket: String,
    pub source_object_key: String,
    pub checksum_sha256: String,
    pub source_owner_kind: String,
    pub source_owner_id: Uuid,
    pub encryption_status: EncryptionStatus,
    pub scan_status: ScanStatus,
    pub detail: serde_json::Value,
    pub legal_hold: bool,
    pub redacted_at: Option<DateTime<Utc>>,
    pub redaction_reason: Option<String>,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub row_version: i32,
}

impl EvidenceObject {
    /// The redaction tombstone — once set the object's bytes are withheld
    /// from resolvers (the row and its links stay for the audit trail).
    pub fn is_redacted(&self) -> bool {
        self.redacted_at.is_some()
    }
}

/// One `evidence_versions` row — one content version of an object.
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceVersion {
    pub version_id: Uuid,
    pub evidence_id: Uuid,
    pub entity_id: Uuid,
    pub version_no: i32,
    pub content_checksum: String,
    pub size_bytes: Option<i64>,
    pub media_object_id: Option<Uuid>,
    pub parser_name: Option<String>,
    pub parser_version: Option<String>,
    pub detail: serde_json::Value,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// One `evidence_links` row — a typed, append-only provenance edge.
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceLink {
    pub link_id: Uuid,
    pub evidence_id: Uuid,
    pub entity_id: Uuid,
    pub link_kind: LinkKind,
    pub target_kind: TargetKind,
    pub target_id: Uuid,
    /// For `CommandEffect` targets — the row's ordinal in `command_effects`.
    pub effect_index: Option<i32>,
    pub status: LinkStatus,
    pub asserted_by_kind: String,
    pub asserted_by_id: Uuid,
    pub verified_by_kind: Option<String>,
    pub verified_by_id: Option<Uuid>,
    pub verified_at: Option<DateTime<Utc>>,
    pub detail: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// One `extraction_runs` row (§9.6) — parser/model output for a version.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractionRun {
    pub run_id: Uuid,
    pub evidence_id: Uuid,
    pub evidence_version_id: Uuid,
    pub entity_id: Uuid,
    pub parser_name: String,
    pub parser_version: String,
    pub model_name: Option<String>,
    pub model_version: Option<String>,
    pub status: ExtractionStatus,
    /// The parser's output, preserved verbatim — corrections never touch it.
    pub extracted_fields: serde_json::Value,
    pub field_confidences: serde_json::Value,
    pub source_refs: serde_json::Value,
    pub warnings: serde_json::Value,
    /// Human corrections land here via the single review transition.
    pub corrected_fields: Option<serde_json::Value>,
    pub review_decision: Option<ReviewDecision>,
    pub reviewed_by_kind: Option<String>,
    pub reviewed_by_id: Option<Uuid>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub created_at: DateTime<Utc>,
}

impl ExtractionRun {
    /// §9.6: low-confidence extraction must be confirmed before use. A run
    /// with any field confidence below the review threshold — or a PARTIAL
    /// status — requires review; CONFIRMED/REJECTED runs are settled.
    pub fn requires_confirmation(&self) -> bool {
        if self.review_decision.is_some() {
            return false;
        }
        if self.status != ExtractionStatus::Completed {
            return true;
        }
        self.field_confidences
            .as_object()
            .map(|m| {
                m.values().any(|v| {
                    v.as_f64()
                        .map(|c| c < EXTRACTION_REVIEW_CONFIDENCE_THRESHOLD)
                        .unwrap_or(true)
                })
            })
            .unwrap_or(true)
    }
}

/// Field confidence below this threshold flags a run for review (§9.6).
pub const EXTRACTION_REVIEW_CONFIDENCE_THRESHOLD: f64 = 0.8;

// ---------------------------------------------------------------------------
// Inputs (UoW payloads) + outcomes

/// `evidence.register` payload — one new object with its first version.
/// Scope fields (`entity_id`, `created_by`) are never caller input: they
/// come from the resolved context inside the UoW.
#[derive(Debug, Clone)]
pub struct RecordDocumentInput {
    pub document_type: String,
    pub origin_channel: OriginChannel,
    /// When the document was received; defaults to NOW() server-side.
    pub received_at: Option<DateTime<Utc>>,
    pub retention_class: RetentionClass,
    /// Book pin; defaults to the context's bound book, may be entity-wide.
    pub book_id: Option<Uuid>,
    pub source_media_object_id: Option<Uuid>,
    pub source_bucket: String,
    pub source_object_key: String,
    /// Lowercase hex SHA-256 of the content — the dedupe identity input.
    pub checksum_sha256: String,
    pub encryption_status: EncryptionStatus,
    pub detail: serde_json::Value,
    /// First version's size + optional vault pointer.
    pub size_bytes: Option<i64>,
    pub version_media_object_id: Option<Uuid>,
}

/// Result of `objects::record` / the `evidence.register` command.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordOutcome {
    pub object: EvidenceObject,
    pub version: EvidenceVersion,
    /// `true` when identical content already existed — the existing row is
    /// returned and nothing new was written (dedupe-on-content, §9.3).
    pub deduplicated: bool,
}

/// `evidence.append_version` payload.
#[derive(Debug, Clone)]
pub struct AppendVersionInput {
    pub evidence_id: Uuid,
    pub content_checksum: String,
    pub size_bytes: Option<i64>,
    pub media_object_id: Option<Uuid>,
    pub parser_name: Option<String>,
    pub parser_version: Option<String>,
    pub detail: serde_json::Value,
}

/// `evidence.link` payload — assert one typed edge.
#[derive(Debug, Clone)]
pub struct LinkInput {
    pub evidence_id: Uuid,
    pub link_kind: LinkKind,
    pub target_kind: TargetKind,
    pub target_id: Uuid,
    /// Required iff `target_kind == CommandEffect`.
    pub effect_index: Option<i32>,
    pub detail: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkOutcome {
    pub link: EvidenceLink,
    /// `true` when the identical edge already existed (re-assertion dedupe).
    pub deduplicated: bool,
}

/// `evidence.verify_link` payload — the ASSERTED→VERIFIED transition.
#[derive(Debug, Clone)]
pub struct VerifyLinkInput {
    pub link_id: Uuid,
}

/// `extraction.record` payload.
#[derive(Debug, Clone)]
pub struct RecordExtractionInput {
    pub evidence_version_id: Uuid,
    pub parser_name: String,
    pub parser_version: String,
    pub model_name: Option<String>,
    pub model_version: Option<String>,
    pub status: ExtractionStatus,
    pub extracted_fields: serde_json::Value,
    pub field_confidences: serde_json::Value,
    pub source_refs: serde_json::Value,
    pub warnings: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtractionOutcome {
    pub run: ExtractionRun,
    /// `true` when an identical run signature already existed.
    pub deduplicated: bool,
}

/// `extraction.review` payload — the single-shot human review (§9.6).
#[derive(Debug, Clone)]
pub struct ReviewExtractionInput {
    pub run_id: Uuid,
    pub decision: ReviewDecision,
    /// Required iff `decision == Corrected`; stored separately — the
    /// `extracted_fields` column is never touched by review.
    pub corrected_fields: Option<serde_json::Value>,
}

/// `evidence.set_hold` payload — toggle the legal-hold flag (§9.5).
#[derive(Debug, Clone)]
pub struct SetHoldInput {
    pub evidence_id: Uuid,
    pub legal_hold: bool,
    /// Optimistic-concurrency token — the `row_version` the caller saw.
    pub expected_version: i32,
}

/// `evidence.redact` payload — apply the redaction tombstone (§9.5).
#[derive(Debug, Clone)]
pub struct RedactInput {
    pub evidence_id: Uuid,
    pub reason: String,
    pub expected_version: i32,
}

// ---------------------------------------------------------------------------
// Query shapes (§9.7)

/// A safe context reference — the resolved, scope-checked form of a
/// (kind, id) pair handed to a caller (§9.8).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedContextRef {
    pub kind: TargetKind,
    pub id: Uuid,
    /// Human-citable handle, e.g. `cmd:1b3f9a2c` / `evd:9aa07c44`.
    pub citation: String,
    /// Compact facts — enough to display without another fetch.
    pub facts: serde_json::Value,
    /// Version pinning (evidence refs) — the resolved version label.
    pub version_label: Option<String>,
    /// Byte-retrieval handle (`media:{bucket}/{key}`) — withheld for
    /// redacted evidence and never populated for non-media kinds.
    pub retrieval_handle: Option<String>,
}

/// One edge on a `for_target` page — the link plus the resolved evidence.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkEdge {
    pub link: EvidenceLink,
    pub evidence: EvidenceObject,
}

/// Keyset page of edges pointing at a target (§9.7).
#[derive(Debug, Clone, PartialEq)]
pub struct LinkEdgePage {
    pub edges: Vec<LinkEdge>,
    pub next_cursor: Option<String>,
}

/// Keyset page of edges asserted by an evidence object.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkPage {
    pub links: Vec<EvidenceLink>,
    pub next_cursor: Option<String>,
}

/// Keyset page of objects (entity-wide listing).
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectPage {
    pub objects: Vec<EvidenceObject>,
    pub next_cursor: Option<String>,
}

/// One node of a provenance chain (§9.7) — the edge traversed and what it
/// revealed at the other end: an in-scope evidence object, or a resolved
/// context ref for non-evidence targets. Exactly one of the two is set.
#[derive(Debug, Clone, PartialEq)]
pub struct ProvenanceNode {
    /// Depth from the queried root (1 = direct edge to/from it).
    pub depth: u32,
    pub link: EvidenceLink,
    pub evidence: Option<EvidenceObject>,
    pub target: Option<ResolvedContextRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProvenanceChain {
    pub nodes: Vec<ProvenanceNode>,
    /// `true` when depth/count caps cut the walk short.
    pub truncated: bool,
}

/// §9.5 deletion/minimization posture for one object.
#[derive(Debug, Clone, PartialEq)]
pub struct DeletionEligibility {
    /// `true` only when nothing legally binds the bytes.
    pub eligible: bool,
    /// Why the row must be kept (`legal_hold`, `retention_class:*`,
    /// `linked_edges`), or why it may go.
    pub disposition: String,
}

// ---------------------------------------------------------------------------
// Token validation

/// `document_type` and similar free vocabulary: UPPER_SNAKE, bounded.
pub fn valid_document_type(raw: &str) -> Result<(), EvidenceError> {
    if raw.is_empty()
        || raw.len() > 64
        || !raw
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        || !raw.chars().next().unwrap().is_ascii_uppercase()
    {
        return Err(EvidenceError::forbidden("document_type_grammar"));
    }
    Ok(())
}

/// Parser/model names: bounded printable token.
pub fn valid_component_name(raw: &str) -> Result<(), EvidenceError> {
    if raw.is_empty()
        || raw.len() > 128
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@'))
    {
        return Err(EvidenceError::forbidden("component_name_grammar"));
    }
    Ok(())
}

/// SHA-256 hex token: exactly 64 lowercase hex chars.
pub fn valid_sha256_hex(raw: &str) -> Result<(), EvidenceError> {
    if raw.len() != 64
        || !raw
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    {
        return Err(EvidenceError::forbidden("checksum_grammar"));
    }
    Ok(())
}

/// Vault locator fields.
pub fn valid_locator(raw: &str, max: usize, token: &str) -> Result<(), EvidenceError> {
    if raw.is_empty() || raw.len() > max || raw.chars().any(|c| c.is_control()) {
        return Err(EvidenceError::forbidden(token));
    }
    Ok(())
}
