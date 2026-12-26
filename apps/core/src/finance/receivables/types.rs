//! Receivables domain rows, enums, and command specs (handoff §11).
//!
//! `ar_open_items` carries the materialized balance (`open_amount`,
//! `allocated_total`) which is *derived* — `ar_allocation_events` is the
//! append-only truth. The open item's `event_seq` counter feeds both the
//! allocation `seq` and the lifecycle journal `seq`, so every change to
//! an item appears once in a single ordered stream.
//!
//! Serde-free by convention: command payloads are `serde_json::json!`
//! values; specs are plain Rust structs (the module is `#[path]`-included
//! into the container suite with the same bytes it will ship wired).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

// ---------------------------------------------------------------------------
// Enums (VARCHAR + CHECK at DDL level, mirroring the documents lane)
// ---------------------------------------------------------------------------

/// Open-item money lifecycle. `Settled`/`WrittenOff` may reopen on a
/// reversal; a `Voided` close is terminal because the origin document
/// can never come back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenItemLifecycle {
    Open,
    Settled,
    WrittenOff,
    Closed,
}

impl OpenItemLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Settled => "SETTLED",
            Self::WrittenOff => "WRITTEN_OFF",
            Self::Closed => "CLOSED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(Self::Open),
            "SETTLED" => Some(Self::Settled),
            "WRITTEN_OFF" => Some(Self::WrittenOff),
            "CLOSED" => Some(Self::Closed),
            _ => None,
        }
    }
}

/// Collections axis, independent of the money lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisputeState {
    None,
    Disputed,
    Resolved,
}

impl DisputeState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Disputed => "DISPUTED",
            Self::Resolved => "RESOLVED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "NONE" => Some(Self::None),
            "DISPUTED" => Some(Self::Disputed),
            "RESOLVED" => Some(Self::Resolved),
            _ => None,
        }
    }
}

/// Why an open item reached `Closed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseKind {
    /// Explicit close of a fully-allocated item.
    Manual,
    /// The origin document was voided; the residual was absorbed.
    Voided,
}

impl CloseKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Manual => "MANUAL",
            Self::Voided => "VOIDED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MANUAL" => Some(Self::Manual),
            "VOIDED" => Some(Self::Voided),
            _ => None,
        }
    }
}

/// What a settlement source represents (§11.3 settlement kind).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementKind {
    /// Declared cash arrival; its money journal belongs to the payments
    /// lane (C05). C03 records the declaration + allocation fact only.
    Receipt,
    /// An issued credit note applying against open items through the
    /// same typed lifecycle.
    CreditNote,
    /// The absorption record a write-off command creates internally.
    WriteOff,
    /// The absorption record a voided document's close creates.
    VoidAbsorb,
    /// Income tax the customer withheld from a receipt; it ends with the
    /// receipt.
    Withholding,
}

impl SettlementKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Receipt => "RECEIPT",
            Self::CreditNote => "CREDIT_NOTE",
            Self::WriteOff => "WRITE_OFF",
            Self::VoidAbsorb => "VOID_ABSORB",
            Self::Withholding => "WITHHOLDING",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RECEIPT" => Some(Self::Receipt),
            "CREDIT_NOTE" => Some(Self::CreditNote),
            "WRITE_OFF" => Some(Self::WriteOff),
            "VOID_ABSORB" => Some(Self::VoidAbsorb),
            "WITHHOLDING" => Some(Self::Withholding),
            _ => None,
        }
    }
}

/// Settlement source lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementLifecycle {
    Open,
    Exhausted,
    /// Whole source cancelled (e.g. a voided credit note); residual
    /// releases back through reversals, never edits.
    Reversed,
}

impl SettlementLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Exhausted => "EXHAUSTED",
            Self::Reversed => "REVERSED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(Self::Open),
            "EXHAUSTED" => Some(Self::Exhausted),
            "REVERSED" => Some(Self::Reversed),
            _ => None,
        }
    }
}

/// Allocation event direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocationKind {
    Apply,
    Reversal,
}

impl AllocationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Apply => "APPLY",
            Self::Reversal => "REVERSAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "APPLY" => Some(Self::Apply),
            "REVERSAL" => Some(Self::Reversal),
            _ => None,
        }
    }
}

/// Open-item lifecycle journal entry kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemEventKind {
    Materialized,
    Allocated,
    Unallocated,
    Disputed,
    DisputeResolved,
    PromiseSet,
    WrittenOff,
    Closed,
    Reopened,
}

impl ItemEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Materialized => "MATERIALIZED",
            Self::Allocated => "ALLOCATED",
            Self::Unallocated => "UNALLOCATED",
            Self::Disputed => "DISPUTED",
            Self::DisputeResolved => "DISPUTE_RESOLVED",
            Self::PromiseSet => "PROMISE_SET",
            Self::WrittenOff => "WRITTEN_OFF",
            Self::Closed => "CLOSED",
            Self::Reopened => "REOPENED",
        }
    }
}

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

/// One `ar_open_items` row.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenItem {
    pub open_item_id: Uuid,
    pub entity_id: Uuid,
    pub origin_header_id: Uuid,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub document_number: String,
    pub currency: String,
    pub original_amount: Decimal,
    pub posted_date: AccountingDate,
    pub due_date: AccountingDate,
    pub early_discount_percent: Option<Decimal>,
    pub early_discount_before: Option<AccountingDate>,
    pub control_account_id: Uuid,
    pub control_account_number: String,
    pub issue_journal_id: Uuid,
    pub snapshot_digest: String,
    pub lifecycle: OpenItemLifecycle,
    pub dispute_state: DisputeState,
    pub dispute_reason: Option<String>,
    pub dispute_work_item_id: Option<Uuid>,
    pub promised_date: Option<AccountingDate>,
    pub promise_note: Option<String>,
    pub allocated_total: Decimal,
    pub open_amount: Decimal,
    pub event_seq: i64,
    pub settled_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
    pub closed_command_id: Option<Uuid>,
    pub close_kind: Option<CloseKind>,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// One `ar_settlement_sources` row.
#[derive(Debug, Clone, PartialEq)]
pub struct SettlementSource {
    pub settlement_id: Uuid,
    pub entity_id: Uuid,
    pub kind: SettlementKind,
    pub source_ref: String,
    pub party_id: Uuid,
    pub book_id: Option<Uuid>,
    pub currency: String,
    pub declared_total: Decimal,
    pub allocated_total: Decimal,
    pub residual: Decimal,
    pub accounting_date: AccountingDate,
    pub journal_id: Option<Uuid>,
    pub lifecycle: SettlementLifecycle,
    pub created_command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

/// One `ar_allocation_events` row — the truth for every balance figure.
#[derive(Debug, Clone, PartialEq)]
pub struct AllocationEvent {
    pub allocation_id: Uuid,
    pub entity_id: Uuid,
    pub open_item_id: Uuid,
    pub settlement_id: Uuid,
    pub seq: i64,
    pub kind: AllocationKind,
    pub amount: Decimal,
    pub currency: String,
    pub accounting_date: AccountingDate,
    pub payment_id: Option<Uuid>,
    pub journal_id: Option<Uuid>,
    pub reverses_allocation_id: Option<Uuid>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// One `ar_open_item_events` row — the item's ordered lifecycle spine.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenItemEvent {
    pub event_id: Uuid,
    pub entity_id: Uuid,
    pub open_item_id: Uuid,
    pub seq: i64,
    pub kind: ItemEventKind,
    pub detail: serde_json::Value,
    pub allocation_id: Option<Uuid>,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

/// One `ar_document_conversions` row — the bounded quote→invoice link.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentConversion {
    pub conversion_id: Uuid,
    pub entity_id: Uuid,
    pub quote_header_id: Uuid,
    pub invoice_header_id: Uuid,
    pub command_id: Uuid,
    pub created_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

/// `receivables.open_item.materialize` input.
#[derive(Debug, Clone)]
pub struct MaterializeSpec {
    pub header_id: Uuid,
}

/// Which settlement counterpart an apply command draws from. RECEIPT
/// carries the declared arrival fact (money journal is C05's); a
/// CREDIT_NOTE resolves to the issued credit header lazily.
#[derive(Debug, Clone)]
pub enum SettlementSourceSpec {
    Receipt {
        source_ref: String,
        declared_total: Decimal,
        accounting_date: AccountingDate,
    },
    CreditNote {
        credit_header_id: Uuid,
    },
}

/// One target of an apply: allocate `amount` of the settlement's residual
/// onto `open_item_id`.
#[derive(Debug, Clone)]
pub struct ApplyTarget {
    pub open_item_id: Uuid,
    pub amount: Decimal,
}

/// `receivables.allocation.apply` input.
#[derive(Debug, Clone)]
pub struct ApplySpec {
    pub source: SettlementSourceSpec,
    pub targets: Vec<ApplyTarget>,
}

/// `receivables.allocation.reverse` input. `book_id`/`accounting_date`
/// declare the posting scope up front — reversing a write-off commits a
/// mirrored journal inside the same command.
#[derive(Debug, Clone)]
pub struct ReverseSpec {
    pub allocation_id: Uuid,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
}

/// `receivables.open_item.write_off` input — posts
/// `DR expense-default / CR AR control` for the residual and moves the
/// item to `WRITTEN_OFF`. `book_id` is declared for the posting scope
/// and must match the item's book.
#[derive(Debug, Clone)]
pub struct WriteOffSpec {
    pub open_item_id: Uuid,
    pub book_id: Uuid,
    pub accounting_date: AccountingDate,
    pub reason: String,
}

/// `receivables.open_item.dispute` input — raises a collections
/// WorkItem and marks the dispute axis.
#[derive(Debug, Clone)]
pub struct DisputeSpec {
    pub open_item_id: Uuid,
    pub reason: String,
    pub due_at: Option<DateTime<Utc>>,
}

/// `receivables.open_item.resolve_dispute` input — resolves the item's
/// dispute axis and its collections WorkItems in the same commit.
#[derive(Debug, Clone)]
pub struct ResolveDisputeSpec {
    pub open_item_id: Uuid,
    pub resolution: String,
}

/// `receivables.open_item.promise` input — records a promise-to-pay.
#[derive(Debug, Clone)]
pub struct PromiseSpec {
    pub open_item_id: Uuid,
    pub promised_date: AccountingDate,
    pub note: Option<String>,
}

/// `receivables.open_item.close` input — manual close only when the
/// residual is fully allocated; voided documents close through the
/// VOID_ABSORB path which materializes the residual absorption first.
#[derive(Debug, Clone)]
pub struct CloseSpec {
    pub open_item_id: Uuid,
    pub reason: String,
}

/// `receivables.quote.convert` input — drafts one invoice from an
/// issued quote; bounded to one conversion per quote.
#[derive(Debug, Clone)]
pub struct ConvertQuoteSpec {
    pub quote_header_id: Uuid,
}
