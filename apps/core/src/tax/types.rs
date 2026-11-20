//! Taxation domain objects — exact-decimal, Monetary_String boundary.
//!
//! A [`TaxCode`] carries one or more rate components (e.g. CGST+SGST splits).
//! `rate` is a non-negative decimal PERCENT string (`"18"` ⇒ 18% ⇒ factor
//! 0.18). Components marked `compound` apply on the running subtotal (base +
//! prior component taxes); non-compound components apply on the base only.

use serde::{Deserialize, Serialize};

/// Whether a taxed amount is stated pre-tax (exclusive) or tax-included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaxMode {
    /// The given amount is the net base; tax is added on top.
    Exclusive,
    /// The given amount is the gross; tax is extracted out of it.
    Inclusive,
}

/// Reporting direction for a tax posting: `OUTPUT` (tax collected on sales /
/// owed to the authority) or `INPUT` (recoverable tax paid on purchases).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaxDirection {
    Output,
    Input,
}

impl TaxDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaxDirection::Output => "OUTPUT",
            TaxDirection::Input => "INPUT",
        }
    }

    pub fn parse(value: &str) -> Option<TaxDirection> {
        match value.trim().to_uppercase().as_str() {
            "OUTPUT" => Some(TaxDirection::Output),
            "INPUT" => Some(TaxDirection::Input),
            _ => None,
        }
    }
}

/// One named percentage component inside a tax code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxComponentSpec {
    pub name: String,
    /// Decimal percent string, e.g. `"9"` for 9% — parsed to `rate/100`.
    pub rate: String,
    /// Ledger account receiving this component's postings.
    pub account_number: String,
    /// Ledger account that receives the component when it is applied in the
    /// `INPUT` direction (recoverable tax on purchases). Absent for codes
    /// whose pack declares no input role: the component then posts to
    /// `account_number` in both directions, as it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_account_number: Option<String>,
    /// Ledger account debited with the self-assessed amount, opposite
    /// `account_number`, when the code is a reverse-charge code: the
    /// recipient owes the tax (credit `account_number`) and, when it is
    /// creditable, claims it (debit this account). Absent for every
    /// supplier-charged code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_account_number: Option<String>,
    /// When true the component applies on (base + prior component taxes).
    #[serde(default)]
    pub compound: bool,
}

/// Create input for a tax code (Req 3.1 body shape). `id` and `is_active`
/// are server-managed and not part of the request contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxCodeSpec {
    pub code: String,
    pub name: String,
    pub jurisdiction: String,
    /// `true` ⇒ amounts are tax-inclusive by default.
    pub inclusive: bool,
    pub components: Vec<TaxComponentSpec>,
    /// First day (`YYYY-MM-DD`) the code is in force — unset = always.
    #[serde(default)]
    pub effective_from: Option<String>,
    /// Last day (`YYYY-MM-DD`) the code is in force — unset = open-ended.
    #[serde(default)]
    pub effective_to: Option<String>,
}

impl TaxCodeSpec {
    /// Materialize the persisted row — new codes start active.
    pub fn into_code(self) -> TaxCode {
        TaxCode {
            id: None,
            code: self.code,
            name: self.name,
            jurisdiction: self.jurisdiction,
            inclusive: self.inclusive,
            components: self.components,
            is_active: true,
            pack_id: None,
            pack_version: None,
            registration_id: None,
            effective_from: self.effective_from,
            effective_to: self.effective_to,
        }
    }
}

/// A persisted tax code (row of `tax_codes`; `components` rides as JSONB).
/// The `pack_*`/`registration_id` provenance fields are populated only for
/// codes materialized by a tax-pack registration — hand-authored codes carry
/// `None`/`NULL`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaxCode {
    pub id: Option<String>,
    pub code: String,
    pub name: String,
    pub jurisdiction: String,
    /// Default mode for computations: `true` ⇒ amounts are tax-inclusive.
    pub inclusive: bool,
    pub components: Vec<TaxComponentSpec>,
    pub is_active: bool,
    /// Originating pack id (e.g. `in-gst`) — `None` for hand-authored codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_id: Option<String>,
    /// The pack descriptor version this code was materialized from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_version: Option<String>,
    /// The tenant registration that materialized the code (uuid text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration_id: Option<String>,
    /// First in-force day (`YYYY-MM-DD`) carried over from the pack template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_from: Option<String>,
    /// Last in-force day (`YYYY-MM-DD`); `None` = open-ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_to: Option<String>,
}

/// Who charges the tax on a code's lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChargeBasis {
    /// The supplier charges it and is paid it (every ordinary code).
    Supplier,
    /// The recipient assesses it on itself and the supplier is never paid it.
    ReverseCharge,
}

impl ChargeBasis {
    /// The stored token: `SUPPLIER` or `REVERSE_CHARGE`.
    pub fn as_str(&self) -> &'static str {
        match self {
            ChargeBasis::Supplier => "SUPPLIER",
            ChargeBasis::ReverseCharge => "REVERSE_CHARGE",
        }
    }
}

impl TaxCode {
    /// How the code's tax is charged: `ReverseCharge` when any component
    /// names an offset account, else `Supplier`. Derived from the components,
    /// so no column records it.
    pub fn charge_basis(&self) -> ChargeBasis {
        if self
            .components
            .iter()
            .any(|c| c.offset_account_number.is_some())
        {
            ChargeBasis::ReverseCharge
        } else {
            ChargeBasis::Supplier
        }
    }

    /// The code as applied in the `INPUT` direction: every component that
    /// declares an input account posts there instead of to its own account.
    /// Components without one keep their account (the single control-account
    /// model), and no rate, name or flag changes, so amounts are identical.
    pub fn with_input_accounts(mut self) -> TaxCode {
        for c in &mut self.components {
            if let Some(input) = c.input_account_number.take() {
                c.account_number = input;
            }
        }
        self
    }
}

/// One computed component amount.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaxComponentAmount {
    pub name: String,
    /// The percent rate string, verbatim.
    pub rate: String,
    pub account_number: String,
    /// Exact component tax — Monetary_String (`round4` half-even).
    pub tax_amount: String,
}

/// The full computation result; every field a Monetary_String.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaxComputation {
    pub code: String,
    /// `EXCLUSIVE` | `INCLUSIVE` — the mode actually applied.
    pub mode: String,
    /// Net base before tax.
    pub base_amount: String,
    /// Sum of component taxes.
    pub tax_amount: String,
    /// `base + Σ components` — equals the given amount in inclusive mode.
    pub gross_amount: String,
    pub components: Vec<TaxComponentAmount>,
}
