//! Types for commercial master data — serde-free row mirrors plus the
//! typed command inputs the service layer validates before writing. Rust
//! field types mirror the DB column types (`VARCHAR(n)` → `String`,
//! `NUMERIC` → `String` decimal text parsed by the SQL layer, `TIMESTAMPTZ`
//! → `DateTime<Utc>`, `UUID` → `Uuid`).

use chrono::{DateTime, Utc};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

/// One row of `parties` — the single counterpart anchor (§10.1). A real
/// organization is never forced into exactly one role; `party_roles`
/// carries the many-role membership.
#[derive(Debug, Clone, PartialEq)]
pub struct Party {
    pub party_id: Uuid,
    pub entity_id: Uuid,
    pub display_name: String,
    pub party_kind: PartyKind,
    pub external_ref: Option<String>,
    pub status: PartyStatus,
    pub notes: String,
    /// Default terms for new documents (`payment_terms` of the same entity).
    pub default_payment_terms_id: Option<Uuid>,
    /// Credit limit as exact decimal text (`NUMERIC(28,4)::text`).
    pub credit_limit: Option<String>,
    /// Default document currency, three upper-case letters.
    pub default_currency: Option<String>,
    pub tax_treatment: Option<TaxTreatment>,
    pub created_command_id: Uuid,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// `parties.party_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyKind {
    Organization,
    Person,
}

impl PartyKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PartyKind::Organization => "ORGANIZATION",
            PartyKind::Person => "PERSON",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ORGANIZATION" => Some(PartyKind::Organization),
            "PERSON" => Some(PartyKind::Person),
            _ => None,
        }
    }
}

/// `parties.tax_treatment`: how the counterparty is registered for tax. The
/// fact tax determination (Phase 5c) reads; this lane only stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxTreatment {
    Registered,
    Unregistered,
    Composition,
    Sez,
    Overseas,
}

impl TaxTreatment {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaxTreatment::Registered => "REGISTERED",
            TaxTreatment::Unregistered => "UNREGISTERED",
            TaxTreatment::Composition => "COMPOSITION",
            TaxTreatment::Sez => "SEZ",
            TaxTreatment::Overseas => "OVERSEAS",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "REGISTERED" => Some(TaxTreatment::Registered),
            "UNREGISTERED" => Some(TaxTreatment::Unregistered),
            "COMPOSITION" => Some(TaxTreatment::Composition),
            "SEZ" => Some(TaxTreatment::Sez),
            "OVERSEAS" => Some(TaxTreatment::Overseas),
            _ => None,
        }
    }
}

/// `parties.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyStatus {
    Active,
    Inactive,
}

impl PartyStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            PartyStatus::Active => "ACTIVE",
            PartyStatus::Inactive => "INACTIVE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(PartyStatus::Active),
            "INACTIVE" => Some(PartyStatus::Inactive),
            _ => None,
        }
    }
}

/// The recognized party roles (§10.1: customer/vendor/payee — an org is
/// never exactly one; a closed role is history, a reopen is a new row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyRoleKind {
    Customer,
    Vendor,
    Payee,
}

impl PartyRoleKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PartyRoleKind::Customer => "CUSTOMER",
            PartyRoleKind::Vendor => "VENDOR",
            PartyRoleKind::Payee => "PAYEE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CUSTOMER" => Some(PartyRoleKind::Customer),
            "VENDOR" => Some(PartyRoleKind::Vendor),
            "PAYEE" => Some(PartyRoleKind::Payee),
            _ => None,
        }
    }
}

/// One row of `party_roles`.
#[derive(Debug, Clone, PartialEq)]
pub struct PartyRole {
    pub party_role_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub role: PartyRoleKind,
    pub opened_command_id: Uuid,
    pub closed_command_id: Option<Uuid>,
    pub opened_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

/// `party_addresses.address_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressKind {
    Registered,
    Billing,
    Shipping,
    RemitTo,
    Other,
}

impl AddressKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AddressKind::Registered => "REGISTERED",
            AddressKind::Billing => "BILLING",
            AddressKind::Shipping => "SHIPPING",
            AddressKind::RemitTo => "REMIT_TO",
            AddressKind::Other => "OTHER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "REGISTERED" => Some(AddressKind::Registered),
            "BILLING" => Some(AddressKind::Billing),
            "SHIPPING" => Some(AddressKind::Shipping),
            "REMIT_TO" => Some(AddressKind::RemitTo),
            "OTHER" => Some(AddressKind::Other),
            _ => None,
        }
    }
}

/// One row of `party_addresses`.
#[derive(Debug, Clone, PartialEq)]
pub struct PartyAddress {
    pub address_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub address_kind: AddressKind,
    pub line1: String,
    pub line2: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country_code: String,
    pub is_primary: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// `party_contact_channels.channel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    Email,
    Phone,
    Other,
}

impl ChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ChannelKind::Email => "EMAIL",
            ChannelKind::Phone => "PHONE",
            ChannelKind::Other => "OTHER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "EMAIL" => Some(ChannelKind::Email),
            "PHONE" => Some(ChannelKind::Phone),
            "OTHER" => Some(ChannelKind::Other),
            _ => None,
        }
    }
}

/// One row of `party_contact_channels`.
#[derive(Debug, Clone, PartialEq)]
pub struct PartyContactChannel {
    pub contact_channel_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub channel: ChannelKind,
    pub channel_value: String,
    pub is_primary: bool,
    pub verified: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// One row of `party_tax_identities`.
#[derive(Debug, Clone, PartialEq)]
pub struct PartyTaxIdentity {
    pub tax_identity_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub jurisdiction: String,
    pub identity_type: String,
    pub identity_value: String,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// One row of `payment_terms`.
#[derive(Debug, Clone, PartialEq)]
pub struct PaymentTerms {
    pub payment_terms_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub label: String,
    pub due_days: i32,
    /// s6 decimal text (e.g. "2.000000") — NUMERIC(9,6).
    pub discount_percent: Option<String>,
    pub discount_days: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// `beneficiary_details.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeneficiaryStatus {
    Active,
    Retired,
}

impl BeneficiaryStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            BeneficiaryStatus::Active => "ACTIVE",
            BeneficiaryStatus::Retired => "RETIRED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(BeneficiaryStatus::Active),
            "RETIRED" => Some(BeneficiaryStatus::Retired),
            _ => None,
        }
    }
}

/// One row of `beneficiary_details`. The security contract (§19.2):
/// `account_display` is the masked form ONLY; `secret_ref` is an opaque
/// vault/payment-token reference — raw bank detail never lands here;
/// `detail_hash` binds the current revision's stored set.
#[derive(Debug, Clone, PartialEq)]
pub struct BeneficiaryDetail {
    pub beneficiary_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub label: String,
    pub currency: String,
    pub account_display: String,
    pub secret_ref: String,
    pub detail_hash: String,
    pub status: BeneficiaryStatus,
    pub current_revision: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// One row of `beneficiary_revisions` — append-only chain; every change
/// to the protected detail writes one link (§25 C01).
#[derive(Debug, Clone, PartialEq)]
pub struct BeneficiaryRevision {
    pub beneficiary_revision_id: Uuid,
    pub entity_id: Uuid,
    pub beneficiary_id: Uuid,
    pub revision: i64,
    pub changed_fields: Vec<String>,
    pub previous_detail_hash: Option<String>,
    pub detail_hash: String,
    pub reason: Option<String>,
    pub evidence_id: Option<Uuid>,
    pub approvals_invalidated: i32,
    pub command_id: Uuid,
    pub actor_kind: String,
    pub actor_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// `units_of_measure.dimension`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UomDimension {
    Count,
    Mass,
    Time,
    Volume,
    Length,
    Other,
}

impl UomDimension {
    pub fn as_str(&self) -> &'static str {
        match self {
            UomDimension::Count => "COUNT",
            UomDimension::Mass => "MASS",
            UomDimension::Time => "TIME",
            UomDimension::Volume => "VOLUME",
            UomDimension::Length => "LENGTH",
            UomDimension::Other => "OTHER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "COUNT" => Some(UomDimension::Count),
            "MASS" => Some(UomDimension::Mass),
            "TIME" => Some(UomDimension::Time),
            "VOLUME" => Some(UomDimension::Volume),
            "LENGTH" => Some(UomDimension::Length),
            "OTHER" => Some(UomDimension::Other),
            _ => None,
        }
    }
}

/// One row of `catalog_items`.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogItem {
    pub catalog_item_id: Uuid,
    pub entity_id: Uuid,
    pub sku: String,
    pub label: String,
    pub description: String,
    pub item_kind: CatalogItemKind,
    pub uom_code: Option<String>,
    pub status: CatalogItemStatus,
    /// HSN (goods) or SAC (services): 4, 6 or 8 digits.
    pub hsn_sac: Option<String>,
    /// Lowercase slug the tax packs' determination rules match on.
    pub tax_category: Option<String>,
    /// The stock item this item is tracked as (`inv_items`), if any.
    pub inv_item_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// `catalog_items.item_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogItemKind {
    Good,
    Service,
}

impl CatalogItemKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CatalogItemKind::Good => "GOOD",
            CatalogItemKind::Service => "SERVICE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "GOOD" => Some(CatalogItemKind::Good),
            "SERVICE" => Some(CatalogItemKind::Service),
            _ => None,
        }
    }
}

/// `catalog_items.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogItemStatus {
    Active,
    Inactive,
}

impl CatalogItemStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            CatalogItemStatus::Active => "ACTIVE",
            CatalogItemStatus::Inactive => "INACTIVE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(CatalogItemStatus::Active),
            "INACTIVE" => Some(CatalogItemStatus::Inactive),
            _ => None,
        }
    }
}

/// One row of `prices` — `unit_price` is s8 decimal text (NUMERIC(28,8)).
#[derive(Debug, Clone, PartialEq)]
pub struct Price {
    pub price_id: Uuid,
    pub entity_id: Uuid,
    pub catalog_item_id: Uuid,
    pub price_list: String,
    pub currency: String,
    pub unit_price: String,
    pub valid_from: String,
    pub valid_to: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// The account roles a document/payment lane can resolve explicitly —
/// the ONLY way financial semantics attach to accounts (no name
/// heuristics, §25 C01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountRole {
    ArControl,
    ApControl,
    CustomerAdvance,
    VendorAdvance,
    RevenueDefault,
    ExpenseDefault,
    TaxPayable,
    TaxReceivable,
    BankFees,
    Suspense,
    /// Stock on hand (inventory spec 1.5). The FX and intercompany roles
    /// stay string constants in their own lanes.
    Inventory,
    Cogs,
    StockAdjustment,
    /// Goods received not invoiced.
    Grni,
}

impl AccountRole {
    /// The roles the inventory setup screens prefill, in display order.
    pub const STOCK_ROLES: [AccountRole; 4] = [
        AccountRole::Inventory,
        AccountRole::Cogs,
        AccountRole::StockAdjustment,
        AccountRole::Grni,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            AccountRole::ArControl => "AR_CONTROL",
            AccountRole::ApControl => "AP_CONTROL",
            AccountRole::CustomerAdvance => "CUSTOMER_ADVANCE",
            AccountRole::VendorAdvance => "VENDOR_ADVANCE",
            AccountRole::RevenueDefault => "REVENUE_DEFAULT",
            AccountRole::ExpenseDefault => "EXPENSE_DEFAULT",
            AccountRole::TaxPayable => "TAX_PAYABLE",
            AccountRole::TaxReceivable => "TAX_RECEIVABLE",
            AccountRole::BankFees => "BANK_FEES",
            AccountRole::Suspense => "SUSPENSE",
            AccountRole::Inventory => "INVENTORY",
            AccountRole::Cogs => "COGS",
            AccountRole::StockAdjustment => "STOCK_ADJUSTMENT",
            AccountRole::Grni => "GRNI",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "AR_CONTROL" => Some(AccountRole::ArControl),
            "AP_CONTROL" => Some(AccountRole::ApControl),
            "CUSTOMER_ADVANCE" => Some(AccountRole::CustomerAdvance),
            "VENDOR_ADVANCE" => Some(AccountRole::VendorAdvance),
            "REVENUE_DEFAULT" => Some(AccountRole::RevenueDefault),
            "EXPENSE_DEFAULT" => Some(AccountRole::ExpenseDefault),
            "TAX_PAYABLE" => Some(AccountRole::TaxPayable),
            "TAX_RECEIVABLE" => Some(AccountRole::TaxReceivable),
            "BANK_FEES" => Some(AccountRole::BankFees),
            "SUSPENSE" => Some(AccountRole::Suspense),
            "INVENTORY" => Some(AccountRole::Inventory),
            "COGS" => Some(AccountRole::Cogs),
            "STOCK_ADJUSTMENT" => Some(AccountRole::StockAdjustment),
            "GRNI" => Some(AccountRole::Grni),
            _ => None,
        }
    }
}

/// One row of `account_role_mappings`. `currency` absent = the
/// all-currencies default row for (book, role).
#[derive(Debug, Clone, PartialEq)]
pub struct AccountRoleMapping {
    pub account_role_mapping_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub account_role: AccountRole,
    pub account_id: Uuid,
    pub currency: Option<String>,
    pub priority: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub row_version: i64,
}

/// One row of `legacy_contact_map` — the append-only deterministic claim
/// making every legacy `contacts.id` resolvable to a `party_id` forever
/// (P11's `migration_event_map` pattern).
#[derive(Debug, Clone, PartialEq)]
pub struct LegacyContactMap {
    pub legacy_contact_id: Uuid,
    pub entity_id: Uuid,
    pub party_id: Uuid,
    pub mapped_by: MapOrigin,
    pub mapped_command_id: Uuid,
    pub mapped_at: DateTime<Utc>,
    pub detail: serde_json::Value,
}

/// `legacy_contact_map.mapped_by`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapOrigin {
    Explicit,
    Import,
}

impl MapOrigin {
    pub fn as_str(&self) -> &'static str {
        match self {
            MapOrigin::Explicit => "EXPLICIT",
            MapOrigin::Import => "IMPORT",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "EXPLICIT" => Some(MapOrigin::Explicit),
            "IMPORT" => Some(MapOrigin::Import),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Command inputs (service-layer spec structs)
// ---------------------------------------------------------------------------

/// An address upserted alongside a party create/update. `address_key`
/// is the caller-supplied stable key — replays update rather than
/// duplicate (e.g. the caller's own address id or kind tag).
#[derive(Debug, Clone)]
pub struct AddressInput {
    /// When set, the address with this id (of this party) is updated in
    /// place instead of a new row being written.
    pub address_id: Option<Uuid>,
    pub address_key: String,
    pub address_kind: AddressKind,
    pub line1: String,
    pub line2: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country_code: String,
    pub is_primary: bool,
}

/// A contact channel upserted alongside a party create/update.
#[derive(Debug, Clone)]
pub struct ChannelInput {
    /// When set, the channel with this id (of this party) is updated in place.
    pub channel_id: Option<Uuid>,
    pub channel_key: String,
    pub channel: ChannelKind,
    pub channel_value: String,
    pub is_primary: bool,
}

/// A tax identity upserted alongside a party create/update. Keyed by
/// (jurisdiction, identity_type) — the table's UNIQUE pair.
#[derive(Debug, Clone)]
pub struct TaxIdentityInput {
    pub jurisdiction: String,
    pub identity_type: String,
    pub identity_value: String,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
}

/// `commercial.party.create` input.
#[derive(Debug, Clone)]
pub struct PartyCreateSpec {
    pub display_name: String,
    pub party_kind: PartyKind,
    /// Optional caller business key — `UNIQUE(entity_id, external_ref)`
    /// makes repeat creates with the same ref an idempotent adopt.
    pub external_ref: Option<String>,
    pub notes: String,
    pub default_payment_terms_id: Option<Uuid>,
    /// Exact decimal text, non-negative, at most four fractional digits.
    pub credit_limit: Option<String>,
    pub default_currency: Option<String>,
    pub tax_treatment: Option<TaxTreatment>,
    /// Create even though another live party holds one of the tax numbers.
    pub acknowledge_duplicates: bool,
    /// Roles opened at creation — at least one required (a role-less
    /// party is a caller bug, not domain data).
    pub roles: Vec<PartyRoleKind>,
    pub addresses: Vec<AddressInput>,
    pub channels: Vec<ChannelInput>,
    pub tax_identities: Vec<TaxIdentityInput>,
}

/// `commercial.party.update` input — all fields optional; `None` leaves
/// the stored value. `expected_version` is the optimistic-concurrency
/// gate on `parties.row_version` (lost update → `VERSION_CONFLICT`).
#[derive(Debug, Clone)]
pub struct PartyUpdateSpec {
    pub party_id: Uuid,
    pub expected_version: i64,
    pub display_name: Option<String>,
    pub status: Option<PartyStatus>,
    pub notes: Option<String>,
    pub default_payment_terms_id: Option<Uuid>,
    pub credit_limit: Option<String>,
    pub default_currency: Option<String>,
    pub tax_treatment: Option<TaxTreatment>,
    /// Fields to set back to NULL; naming a field that is also set is refused.
    pub clear_fields: Vec<PartyClearField>,
    pub remove_address_ids: Vec<Uuid>,
    pub remove_channel_ids: Vec<Uuid>,
    pub remove_tax_identities: Vec<TaxIdentityKey>,
    /// Save even though another live party holds one of the tax numbers.
    pub acknowledge_duplicates: bool,
    /// Roles to open (closed or never-opened → new `party_roles` row;
    /// already-live → no-op).
    pub open_roles: Vec<PartyRoleKind>,
    /// Roles to close (live row transitions to closed; already-closed
    /// or never-opened → no-op).
    pub close_roles: Vec<PartyRoleKind>,
    pub addresses: Vec<AddressInput>,
    pub channels: Vec<ChannelInput>,
    pub tax_identities: Vec<TaxIdentityInput>,
}

/// A field `commercial.party.update` empties (sets back to NULL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyClearField {
    CreditLimit,
    DefaultCurrency,
    TaxTreatment,
    DefaultPaymentTerms,
}

impl PartyClearField {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "credit_limit" => Some(PartyClearField::CreditLimit),
            "default_currency" => Some(PartyClearField::DefaultCurrency),
            "tax_treatment" => Some(PartyClearField::TaxTreatment),
            "default_payment_terms" => Some(PartyClearField::DefaultPaymentTerms),
            _ => None,
        }
    }
}

/// The key of a tax identity row: (jurisdiction, type).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxIdentityKey {
    pub jurisdiction: String,
    pub identity_type: String,
}

/// `commercial.party.merge` input: fold `source` into `target`. Both versions
/// gate the write (lost update -> `VERSION_CONFLICT`).
#[derive(Debug, Clone)]
pub struct PartyMergeSpec {
    pub source_party_id: Uuid,
    pub target_party_id: Uuid,
    pub expected_source_version: i64,
    pub expected_target_version: i64,
}

/// A live party that looks like another: why, and enough to show and merge it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateMatch {
    pub party_id: Uuid,
    pub display_name: String,
    pub status: PartyStatus,
    /// Subset of `tax_id`, `email`, `name`.
    pub reasons: Vec<&'static str>,
    pub email: Option<String>,
    pub tax_id: Option<String>,
    pub row_version: i64,
}

/// `commercial.beneficiary.register` input — the bank-detail set is
/// already masked at the caller; `secret_ref` is an opaque vault or
/// payment-token reference. `account_display` MUST carry masking ('*')
/// or the command is rejected `FORBIDDEN unmasked_account_detail`.
#[derive(Debug, Clone)]
pub struct BeneficiarySpec {
    pub party_id: Uuid,
    pub label: String,
    pub currency: String,
    pub account_display: String,
    pub secret_ref: String,
    pub evidence_id: Option<Uuid>,
}

/// `commercial.beneficiary.revise` input — every material change writes
/// one `beneficiary_revisions` link and bumps `current_revision`; a
/// bank-detail change (`secret_ref`/`account_display`) emits the
/// invalidation surface over pending approvals bound to this
/// beneficiary (approver WorkItems resolved `beneficiary_moved` +
/// `payment.reapproval_required` items created — never editing approval
/// rows directly). `expected_revision` gates optimistic concurrency.
#[derive(Debug, Clone)]
pub struct BeneficiaryRevisionSpec {
    pub beneficiary_id: Uuid,
    pub expected_revision: i64,
    pub label: Option<String>,
    pub currency: Option<String>,
    pub account_display: Option<String>,
    pub secret_ref: Option<String>,
    /// `Some(Retired)` retires the beneficiary (a revision too —
    /// pending approvals bound to it are invalidated).
    pub status: Option<BeneficiaryStatus>,
    pub reason: Option<String>,
    pub evidence_id: Option<Uuid>,
}

/// `commercial.contact.map` input — bind a legacy `contacts.id` to an
/// existing party. Append-only; a different party under the same
/// contact id is `IDEMPOTENCY_CONFLICT` — contact ids stay resolvable
/// forever and the binding never changes once claimed.
#[derive(Debug, Clone)]
pub struct ContactMapSpec {
    pub legacy_contact_id: Uuid,
    pub party_id: Uuid,
}

/// `commercial.contacts.import` input — a bounded batch over unmapped
/// `contacts` rows (`FOR UPDATE SKIP LOCKED`, ≤ `limit`). Every contact
/// claims a `legacy_contact_map` row (deterministic party id) and gets
/// a party + role + channel rows; same-name existing parties produce a
/// `party.duplicate_suspect` WorkItem — never an automatic merge.
#[derive(Debug, Clone)]
pub struct ImportSpec {
    pub limit: i32,
}

/// `commercial.terms.upsert` input — keyed by `code`; re-upsert under
/// the same code with different material bumps `row_version`.
#[derive(Debug, Clone)]
pub struct TermsSpec {
    pub code: String,
    pub label: String,
    pub due_days: i32,
    /// s6 decimal text (NUMERIC(9,6)) — e.g. "2.5".
    pub discount_percent: Option<String>,
    pub discount_days: Option<i32>,
}

/// `commercial.catalog.upsert` input — keyed by `sku`; optional unit
/// and one optional price land in the same command.
#[derive(Debug, Clone)]
pub struct CatalogItemSpec {
    pub sku: String,
    pub label: String,
    pub description: String,
    pub item_kind: CatalogItemKind,
    /// Optional unit-of-measure code — upserted (ensured) when provided.
    pub uom: Option<UomInput>,
    /// Optional price row — upserted under (item, list, currency,
    /// valid_from) when provided.
    pub price: Option<PriceInput>,
    /// `None` leaves the stored value, `Some("")` clears it, `Some(code)` sets
    /// it (4, 6 or 8 digits).
    pub hsn_sac: Option<String>,
    /// `None` leaves the stored value, `Some("")` clears it, `Some(slug)` sets it.
    pub tax_category: Option<String>,
}

/// `commercial.catalog.link_stock` input: link (or, with `None`, unlink) the
/// stock item a catalog item is tracked as.
#[derive(Debug, Clone)]
pub struct CatalogLinkSpec {
    pub catalog_item_id: Uuid,
    pub inv_item_id: Option<Uuid>,
    pub expected_version: i64,
}

/// `commercial.catalog.classify` input: an item's HSN/SAC code and tax category
/// together, bound to the version the caller saw. An empty string clears the
/// value. `confidence` (decimal text, 0 to 1) and `rationale` come only from an
/// approved model proposal.
#[derive(Debug, Clone)]
pub struct CatalogClassifySpec {
    pub catalog_item_id: Uuid,
    pub expected_version: i64,
    pub hsn_sac: String,
    pub tax_category: String,
    pub confidence: Option<String>,
    pub rationale: Option<String>,
}

/// A unit-of-measure ensure alongside a catalog upsert.
#[derive(Debug, Clone)]
pub struct UomInput {
    pub code: String,
    pub label: String,
    pub dimension: UomDimension,
    /// s8 decimal text (NUMERIC(28,8)) — default 1.
    pub base_ratio: Option<String>,
}

/// A price upsert alongside a catalog upsert.
#[derive(Debug, Clone)]
pub struct PriceInput {
    pub price_list: String,
    pub currency: String,
    /// s8 decimal text (NUMERIC(28,8)).
    pub unit_price: String,
    pub valid_from: String,
    pub valid_to: Option<String>,
}

/// `commercial.account_role.map` input — map an explicit
/// `chart_of_accounts` row onto an account role for one book. `currency`
/// absent = the all-currencies default. This is the ONLY attach point
/// for financial semantics — nothing infers AR/AP from account names.
#[derive(Debug, Clone)]
pub struct AccountRoleSpec {
    pub book_id: Uuid,
    pub account_role: AccountRole,
    pub account_id: Uuid,
    pub currency: Option<String>,
    pub priority: Option<i32>,
}

/// Outcome bundle for `contacts.import` — what the receipt result
/// carries (`scanned`/`mapped`/`duplicates_flagged` counts).
#[derive(Debug, Clone)]
pub struct ImportReport {
    pub scanned: i64,
    pub mapped: i64,
    pub duplicates_flagged: i64,
}

/// The WorkItem vocabulary this lane emits (§8/§16 surface).
pub const WORK_ITEM_PARTY_DUPLICATE: &str = "party.duplicate_suspect";
/// Payment-attention WorkItem emitted when a bound beneficiary revision
/// moves — the actionable half of the invalidation surface.
pub const WORK_ITEM_PAYMENT_REAPPROVAL: &str = "payment.reapproval_required";
/// Queue for master-data review items.
pub const QUEUE_MASTER_DATA: &str = "master-data";
/// Queue for payment-attention items.
pub const QUEUE_PAYMENTS: &str = "payments";
/// WorkItem source_kind naming this lane's party rows.
pub const SOURCE_PARTIES: &str = "parties";
/// WorkItem source_kind for beneficiary revisions (the invalidating event).
pub const SOURCE_BENEFICIARY_REVISIONS: &str = "beneficiary_revisions";
/// WorkItem source_kind the approval lane writes under.
pub const SOURCE_APPROVALS: &str = "approvals";
/// Resolution recorded on approver WorkItems when a bound beneficiary
/// revision moves — mirrors the `verify_binding` stale reason.
pub const RESOLUTION_BENEFICIARY_MOVED: &str = "beneficiary_moved";
