//! Row mirrors and typed vocabulary for `finance::extensions`.
//!
//! No serde derives — the module hand-encodes its command payloads and
//! read views through `serde_json::json!` (the container suite exercises
//! the module over `#[path]`-include without a serde dependency).

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use uuid::Uuid;

/// Command-type constants (contract_version = 1).
pub mod command {
    /// Register a pack manifest (+ its country-pack config rows).
    pub const PACKS_REGISTER: &str = "extensions.packs.register";
    /// Append effective-dated config rows to a registered pack.
    pub const CONFIG_APPEND: &str = "extensions.config.append";
    /// Stamp reviewer/version metadata onto existing config rows.
    pub const CONFIG_REVIEW: &str = "extensions.config.review";
    /// Reviewed activation event — gates compatibility, effective dates,
    /// per-row review, and the capability level × scope policy.
    pub const PACKS_ACTIVATE: &str = "extensions.packs.activate";
    /// Suspend an activated pack — removes it from advertisement.
    pub const PACKS_SUSPEND: &str = "extensions.packs.suspend";
}

/// The contract version every X05 command declares and every manifest's
/// `compatibility` range is checked against (contracts/v1).
pub const CONTRACT_V1: u32 = 1;

/// Trust tiers (§15.5). These are the ONLY extension kinds — the enum
/// has no `NativeCode`, `SqlScript`, `ThirdParty`, or `DynamicLibrary`
/// variant, so arbitrary code/SQL under application DB credentials is
/// architecturally impossible to express, let alone activate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionKind {
    /// A domain module compiled into the binary; the manifest only
    /// *describes* an entry already present in the compile-time
    /// `TRUSTED_MODULES` allowlist.
    TrustedModule,
    /// A data-only jurisdiction pack — effective-dated config rows,
    /// source references, reviewer metadata; never code.
    CountryPack,
}

impl ExtensionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TrustedModule => "TRUSTED_MODULE",
            Self::CountryPack => "COUNTRY_PACK",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "TRUSTED_MODULE" => Some(Self::TrustedModule),
            "COUNTRY_PACK" => Some(Self::CountryPack),
            _ => None,
        }
    }
}

/// Capability gradation (§15.5): what a declared capability IS. Ordered —
/// `SubmissionAdapter` and `OfficialSubmission` are submission-class and
/// activate only in SANDBOX until a provider+jurisdiction review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilityLevel {
    /// Calculation support only (rates, amounts, local validation).
    CalculationSupport,
    /// Prepares a return/file artifact for human submission.
    ReturnPreparation,
    /// Can submit to a provider/jurisdiction endpoint — sandbox only
    /// until provider+jurisdiction review.
    SubmissionAdapter,
    /// The submission format/path is the officially accepted one —
    /// declared, never granted without provider+jurisdiction review.
    OfficialSubmission,
}

impl CapabilityLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CalculationSupport => "CALCULATION_SUPPORT",
            Self::ReturnPreparation => "RETURN_PREPARATION",
            Self::SubmissionAdapter => "SUBMISSION_ADAPTER",
            Self::OfficialSubmission => "OFFICIAL_SUBMISSION",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "CALCULATION_SUPPORT" => Some(Self::CalculationSupport),
            "RETURN_PREPARATION" => Some(Self::ReturnPreparation),
            "SUBMISSION_ADAPTER" => Some(Self::SubmissionAdapter),
            "OFFICIAL_SUBMISSION" => Some(Self::OfficialSubmission),
            _ => None,
        }
    }

    /// Submission-class levels require a provider+jurisdiction review
    /// before PRODUCTION activation.
    pub fn is_submission_class(&self) -> bool {
        matches!(self, Self::SubmissionAdapter | Self::OfficialSubmission)
    }
}

/// Where an activation grants effect — and the environment a capability
/// query advertises for. PRODUCTION activation covers SANDBOX queries;
/// SANDBOX activation never advertises into PRODUCTION.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationScope {
    Sandbox,
    Production,
}

impl ActivationScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sandbox => "SANDBOX",
            Self::Production => "PRODUCTION",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "SANDBOX" => Some(Self::Sandbox),
            "PRODUCTION" => Some(Self::Production),
            _ => None,
        }
    }

    /// Whether a pack activated under `self` advertises into a query for
    /// environment `env` (production-activated also covers sandbox).
    pub fn covers(&self, env: ActivationScope) -> bool {
        match env {
            ActivationScope::Sandbox => true,
            ActivationScope::Production => matches!(self, ActivationScope::Production),
        }
    }
}

/// Pack registry lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackState {
    Registered,
    Activated,
    Suspended,
}

impl PackState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Registered => "REGISTERED",
            Self::Activated => "ACTIVATED",
            Self::Suspended => "SUSPENDED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "REGISTERED" => Some(Self::Registered),
            "ACTIVATED" => Some(Self::Activated),
            "SUSPENDED" => Some(Self::Suspended),
            _ => None,
        }
    }
}

/// Country-pack config-row kinds (§15.5): effective-dated
/// tax/reporting/numbering/payment-file configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigRowKind {
    TaxRate,
    ReturnForm,
    Numbering,
    PaymentFile,
    ReportingMap,
}

impl ConfigRowKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TaxRate => "TAX_RATE",
            Self::ReturnForm => "RETURN_FORM",
            Self::Numbering => "NUMBERING",
            Self::PaymentFile => "PAYMENT_FILE",
            Self::ReportingMap => "REPORTING_MAP",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "TAX_RATE" => Some(Self::TaxRate),
            "RETURN_FORM" => Some(Self::ReturnForm),
            "NUMBERING" => Some(Self::Numbering),
            "PAYMENT_FILE" => Some(Self::PaymentFile),
            "REPORTING_MAP" => Some(Self::ReportingMap),
            _ => None,
        }
    }
}

/// Activation event vocabulary (append-only `extension_activations`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationEvent {
    Registered,
    Activated,
    Suspended,
}

impl ActivationEvent {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Registered => "REGISTERED",
            Self::Activated => "ACTIVATED",
            Self::Suspended => "SUSPENDED",
        }
    }
}

// ---------------------------------------------------------------------------
// Typed manifest (the SDK surface) — produced by `manifest::parse_manifest`.
// ---------------------------------------------------------------------------

/// One declared capability inside a manifest.
#[derive(Debug, Clone)]
pub struct CapabilityDecl {
    /// Capability key (`tax.calculate.in`); unique within the manifest.
    pub key: String,
    /// What the capability IS (calculation vs preparation vs submission).
    pub level: CapabilityLevel,
    /// Declared command-effect kinds the capability may emit (ceiling).
    pub effect_types: Vec<String>,
    /// Perimeter scope names the capability executes through.
    pub required_scopes: Vec<String>,
    /// JSON Schema descriptors for the capability's input/output.
    pub input_schema: Value,
    pub output_schema: Value,
    /// Named accounting-policy adapters the capability binds to.
    pub accounting_adapters: Vec<String>,
}

/// Bounded execution limits a pack must stay inside (§20).
#[derive(Debug, Clone)]
pub struct ResourceLimits {
    pub max_rows_per_read: i32,
    pub max_payload_bytes: i32,
    pub max_eval_ms: i64,
}

/// One provenance citation (`{label, uri, accessed_on}`).
#[derive(Debug, Clone)]
pub struct SourceRef {
    pub label: String,
    pub uri: String,
    /// YYYY-MM-DD.
    pub accessed_on: String,
}

/// Compatibility range — `min_contract_version <= running <=
/// max_contract_version` against `CONTRACT_V1`.
#[derive(Debug, Clone, Copy)]
pub struct CompatRange {
    pub min_contract_version: u32,
    pub max_contract_version: u32,
}

/// An effective-dated country-pack config row as authored input.
#[derive(Debug, Clone)]
pub struct ConfigRowSpec {
    pub row_key: String,
    pub row_kind: ConfigRowKind,
    pub jurisdiction: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    /// The config payload — data only; money/rates inside are decimal
    /// strings, never binary floats (consumers parse via Decimal).
    pub payload: Value,
    /// Required provenance citation for this row.
    pub source_ref: String,
    /// Present = the row is reviewed at write time (the writer principal
    /// is the reviewer; absent = unreviewed, blocks activation).
    pub reviewed_version: Option<String>,
}

/// A reference to one persisted config row (`config.review` input).
#[derive(Debug, Clone)]
pub struct ConfigRowRef {
    pub row_key: String,
    pub effective_from: NaiveDate,
}

/// The typed, validated manifest — the versioned contract a pack is
/// registered under (§15.5 field set).
#[derive(Debug, Clone)]
pub struct ExtensionManifest {
    /// Manifest schema version — currently always 1.
    pub manifest_version: u32,
    pub pack_id: String,
    pub kind: ExtensionKind,
    pub version: String,
    pub display_name: String,
    /// Jurisdiction (ISO-3166 alpha-2 or `XX-YY` subdivision) — required
    /// for COUNTRY_PACK.
    pub jurisdiction: Option<String>,
    /// Compile-time trusted-module entry — required for TRUSTED_MODULE.
    pub module_entry: Option<String>,
    pub capabilities: Vec<CapabilityDecl>,
    /// Table names the pack owns — always empty for COUNTRY_PACK.
    pub schema_ownership: Vec<String>,
    /// Declared migration ids — always empty for COUNTRY_PACK.
    pub migration_ownership: Vec<String>,
    pub resources: ResourceLimits,
    /// Named deterministic proofs the pack carries.
    pub tests: Vec<String>,
    pub source_refs: Vec<SourceRef>,
    pub compatibility: CompatRange,
    /// Country-pack config rows (empty for TRUSTED_MODULE).
    pub config_rows: Vec<ConfigRowSpec>,
}

// ---------------------------------------------------------------------------
// Row mirrors.
// ---------------------------------------------------------------------------

/// `extension_packs` row.
#[derive(Debug, Clone)]
pub struct PackRow {
    pub pack_id: String,
    pub pack_version: String,
    pub kind: ExtensionKind,
    pub jurisdiction: Option<String>,
    pub display_name: String,
    pub manifest: Value,
    pub manifest_hash: String,
    pub state: PackState,
    pub activated_scope: Option<ActivationScope>,
    pub compat_min: i32,
    pub compat_max: i32,
    pub reviewed_by: Option<String>,
    pub reviewed_version: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub evidence_ref: Option<String>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub row_version: i64,
}

/// `extension_pack_config_rows` row.
#[derive(Debug, Clone)]
pub struct ConfigRow {
    pub pack_id: String,
    pub pack_version: String,
    pub row_key: String,
    pub effective_from: NaiveDate,
    pub row_kind: ConfigRowKind,
    pub jurisdiction: String,
    pub effective_to: Option<NaiveDate>,
    pub payload: Value,
    pub source_ref: String,
    pub reviewed_by: Option<String>,
    pub reviewed_version: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// `extension_activations` row (append-only reviewed event).
#[derive(Debug, Clone)]
pub struct ActivationRow {
    pub activation_id: Uuid,
    pub pack_id: String,
    pub pack_version: String,
    pub event: ActivationEvent,
    pub scope: Option<ActivationScope>,
    pub as_of: Option<NaiveDate>,
    pub level_ceiling: Option<CapabilityLevel>,
    pub reviewed_by: Option<String>,
    pub reviewed_version: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub evidence_ref: Option<String>,
    pub detail: String,
    pub command_id: Uuid,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Command specs + read views (service API types).
// ---------------------------------------------------------------------------

/// `extensions.packs.register` — the manifest as a JSON value (validated
/// closed-schema by `manifest::parse_manifest`).
#[derive(Debug, Clone)]
pub struct RegisterSpec {
    pub manifest: Value,
}

/// `extensions.config.append` — add effective-dated rows to a registered
/// pack (data-only evolution; never code).
#[derive(Debug, Clone)]
pub struct AppendConfigSpec {
    pub pack_id: String,
    pub pack_version: String,
    pub rows: Vec<ConfigRowSpec>,
}

/// `extensions.config.review` — the reviewed event on config rows:
/// stamps reviewer principal + version onto the named rows.
#[derive(Debug, Clone)]
pub struct ReviewConfigSpec {
    pub pack_id: String,
    pub pack_version: String,
    pub rows: Vec<ConfigRowRef>,
    pub reviewed_version: String,
}

/// Provider + jurisdiction review evidence — required to grant
/// PRODUCTION scope to a submission-class capability (§15.5).
#[derive(Debug, Clone)]
pub struct ProviderReviewSpec {
    /// Must equal the pack's jurisdiction.
    pub jurisdiction: String,
    /// The review must be an affirmative acceptance.
    pub accepted: bool,
    /// The artifact/schema version the provider review covered.
    pub reviewer_version: String,
    pub detail: Option<String>,
}

/// `extensions.packs.activate` — activation is a reviewed event.
#[derive(Debug, Clone)]
pub struct ActivateSpec {
    pub pack_id: String,
    pub pack_version: String,
    /// `SANDBOX` or `PRODUCTION`.
    pub scope: ActivationScope,
    /// The date the pack is activated for — every declared config-row
    /// kind must have at least one reviewed row covering `as_of`.
    pub as_of: NaiveDate,
    /// Must equal the manifest's `version` (the reviewer signs off on
    /// exactly this version).
    pub reviewed_version: String,
    /// Optional P09 evidence-object reference for the review.
    pub evidence_ref: Option<String>,
    /// Provider+jurisdiction review — required when any declared
    /// capability is submission-class and scope is PRODUCTION.
    pub provider_review: Option<ProviderReviewSpec>,
}

/// `extensions.packs.suspend`.
#[derive(Debug, Clone)]
pub struct SuspendSpec {
    pub pack_id: String,
    pub pack_version: String,
    pub reason: String,
}
