//! Spec/result shapes for the corrections lane (§6.7 + §11.3–§11.5).
//!
//! Every correction is an appended fact: reversal events, linked money
//! events, and the `settlement_corrections` registry row — never an edit
//! to an existing settlement/allocation/payment row.

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;
use crate::finance::receivables::types as ar_types;

use crate::finance::settlements::types::{
    PaymentChannel, PaymentTarget, ProviderSource, SettlementSide,
};

/// Command vocabulary (§8.1).
pub mod command {
    /// Apply a credit note / debit note settlement residual to open items.
    pub const CREDIT_APPLY: &str = "corrections.credit.apply";
    /// Refund an original money event — unapplied residual first,
    /// explicit allocation claw-back for the rest.
    pub const REFUND_APPLY: &str = "corrections.refund.apply";
    /// Reverse a whole recorded money event: every standing allocation
    /// reopens, the residual mirrors back to funding.
    pub const PAYMENT_REVERSE: &str = "corrections.payment.reverse";
    /// Reverse + re-record under one idempotency identity.
    pub const PAYMENT_CORRECT: &str = "corrections.payment.correct";
    /// Void-integrated unwind — a voided note's consumed allocations
    /// reverse and its settlement closes REVERSED.
    pub const CREDIT_UNWIND: &str = "corrections.credit.unwind";
}

/// A note settlement pointer. The side is explicit — it is chosen by the
/// caller and drives the capability gate before the header read.
#[derive(Debug, Clone)]
pub enum CreditSource {
    /// AR credit note (`commercial_headers_v2` header id).
    ArCreditNote { header_id: Uuid },
    /// AP debit note (vendor credit) header id.
    ApDebitNote { header_id: Uuid },
}

/// `corrections.credit.apply` input — apply a note settlement's residual
/// to open items through the lane's locked allocation path.
#[derive(Debug, Clone)]
pub struct CreditApplySpec {
    /// Which note settlement to draw down.
    pub source: CreditSource,
    /// Posting book — items and the settlement must agree with it.
    pub book_id: Uuid,
    /// Allocation targets — amounts count against the residual under lock.
    pub targets: Vec<PaymentTarget>,
}

/// `corrections.refund.apply` input — a refund is a separate money event
/// linked to the original, never an edit and never a negative allocation.
/// Unapplied residual is consumed first; `clawback_allocations` names the
/// explicit standing allocations to reverse when the residual can't cover
/// the refund (whole allocations only — partial claw-back is a
/// re-application of the difference, not a slice of a fact).
#[derive(Debug, Clone)]
pub struct RefundApplySpec {
    /// The original RECEIPT/PAYMENT record.
    pub original_payment_id: Uuid,
    /// Posting book.
    pub book_id: Uuid,
    /// Caller-facing identity of the linked money event.
    pub source_ref: String,
    /// Refund amount — must stay within residual + clawed-back cover.
    pub amount: Decimal,
    /// Posting date of the money event and its journal.
    pub accounting_date: AccountingDate,
    /// P09 evidence object for provider-confirmed corrections.
    pub evidence_id: Option<Uuid>,
    /// Provider-source identity — a re-delivered webhook replays the same
    /// recorded event instead of double-booking.
    pub provider_source: Option<ProviderSource>,
    /// Audit reason.
    pub reason: Option<String>,
    /// AR only: book a CHARGEBACK (bank/provider clawback) — always raises
    /// a review WorkItem. A PAYMENT original can never chargeback.
    pub chargeback: bool,
    /// Explicit standing allocations to reverse before the money event —
    /// each `payments::reverse` reclass to advance under the §11.3 lock
    /// order. They must belong to the original's settlement.
    pub clawback_allocations: Vec<Uuid>,
}

/// `corrections.payment.reverse` input — reverse a whole recorded money
/// event: every standing allocation reopens via the lane `reverse`
/// primitive, the freed + parked residual mirrors back to funding, and
/// both the record and its settlement close `REVERSED`.
#[derive(Debug, Clone)]
pub struct PaymentReverseSpec {
    /// The RECEIPT/PAYMENT record to reverse (linked money events —
    /// REFUND/CHARGEBACK — are themselves terminal and cannot reverse).
    pub payment_id: Uuid,
    /// Posting book — must match the record's.
    pub book_id: Uuid,
    /// Posting date of the compensating journal.
    pub accounting_date: AccountingDate,
    /// Audit reason.
    pub reason: Option<String>,
    /// P09 evidence object reference.
    pub evidence_id: Option<Uuid>,
}

/// `corrections.payment.correct` input — reversal + re-record under one
/// idempotency identity. Every moved amount lands explicit: the corrected
/// record's own allocations + its unapplied residual — nothing strands.
#[derive(Debug, Clone)]
pub struct PaymentCorrectSpec {
    /// The RECEIPT/PAYMENT being corrected.
    pub original_payment_id: Uuid,
    /// Posting book.
    pub book_id: Uuid,
    /// Posting date for the reversal mirror AND the corrected record —
    /// corrections post at the correction date, never re-dated.
    pub accounting_date: AccountingDate,
    /// Required audit reason.
    pub reason: String,
    /// P09 evidence object reference.
    pub evidence_id: Option<Uuid>,
    /// The corrected record's own caller-facing reference — must differ
    /// from the original's (the same natural key can never name both).
    pub corrected_source_ref: String,
    /// Corrected amount.
    pub corrected_amount: Decimal,
    /// Corrected party (wrong-party corrections move the money across
    /// parties).
    pub corrected_party_id: Uuid,
    /// Corrected funding account.
    pub corrected_funding_account_id: Uuid,
    /// Corrected channel.
    pub corrected_channel: PaymentChannel,
    /// Corrected allocation targets — whatever isn't targeted lands
    /// unapplied on the corrected settlement (explicit, never stranded).
    pub corrected_targets: Vec<PaymentTarget>,
    /// AP only: re-pin the payee on the corrected record; `None` carries
    /// the original's pin.
    pub corrected_beneficiary_id: Option<Uuid>,
}

/// `corrections.credit.unwind` input — void integration: after a note is
/// voided, reverse every allocation its settlement consumed and close the
/// settlement `REVERSED`. The void journal already carried the accounting
/// mirror, so unwind posts nothing — allocation facts are the truth.
#[derive(Debug, Clone)]
pub struct CreditUnwindSpec {
    /// The voided note's settlement source.
    pub source: CreditSource,
    /// Posting book — must match the note's.
    pub book_id: Uuid,
    /// Date stamped on the reversal allocation events.
    pub accounting_date: AccountingDate,
    /// Audit reason.
    pub reason: Option<String>,
}

/// One allocation a reversal reopened — the compensating facts.
#[derive(Debug, Clone)]
/// Drive bundle for reversing every standing allocation of one
/// settlement — reversal, correction and unwind paths all share it so
/// the §11.3 stable-order drive stays identical everywhere.
pub struct StandingDrive {
    /// Settlement side the fact lives on.
    pub side: SettlementSide,
    /// The settlement whose standing allocations are reversed.
    pub settlement_id: Uuid,
    /// Posting book stamped on the reversal facts.
    pub book_id: Uuid,
    /// Accounting date stamped on the reversal facts.
    pub accounting_date: AccountingDate,
}

pub struct ReversedAllocation {
    /// The original APPLY event id.
    pub allocation_id: Uuid,
    /// The appended REVERSAL event id.
    pub reversal_id: Uuid,
    /// Reopened open item.
    pub open_item_id: Uuid,
    /// Reversed amount.
    pub amount: Decimal,
    /// The reclass journal (settlement-linked payments only).
    pub journal_id: Option<Uuid>,
}

/// One claw-back reversal inside `corrections.refund.apply`.
#[derive(Debug, Clone)]
pub struct ClawbackFact {
    /// The reversed APPLY allocation.
    pub allocation_id: Uuid,
    /// The appended REVERSAL event id.
    pub reversal_id: Uuid,
    /// Reopened open item.
    pub open_item_id: Uuid,
    /// Amount freed back to residual.
    pub amount: Decimal,
    /// Item open amount after the reversal.
    pub item_open_amount: Decimal,
}

/// Allocation targets converted for the lane spec (`ar_`/`ap_` shape).
pub fn ar_targets(targets: &[PaymentTarget]) -> Vec<ar_types::ApplyTarget> {
    targets
        .iter()
        .map(|t| ar_types::ApplyTarget {
            open_item_id: t.open_item_id,
            amount: t.amount,
        })
        .collect()
}
