//! The issue-time posting adapter: builds the deterministic
//! `journal.post` plan from the shared calculator output and commits it
//! through the posting bridge (`crate::finance::posting::bridge::run`)
//! inside the issue transaction. No ledger table is touched directly —
//! the bridge owns accounts resolution, dimension checks, period
//! guards, and the `ledger::command::commit` call.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::Value;
use uuid::Uuid;

use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::posting;
use crate::render::format_money;

use super::calc::{CalculatedDocument, ChargeBasis, TaxComponentCalc};
use super::error::DocumentError;
use super::rowutil as ru;
use super::stamp::LineTaxStamp;
use super::types::*;

/// Resolve `chart_of_accounts.account_number` by id (the plan speaks in
/// account numbers — the bridge re-resolves them into account ids).
async fn account_number_of(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<String, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let row =
        row.ok_or_else(|| DocumentError::dependency(format!("account_missing:{account_id}")))?;
    ru::req_str(&row, "account_number")
}

/// A resolved role → account number (fail-closed on unmapped roles).
pub(crate) async fn role_account_number(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    role: AccountRole,
    currency: &str,
) -> Result<String, DocumentError> {
    let id = account_roles::resolve_account(tx, *book_id, role, Some(currency))
        .await
        .map_err(|e| DocumentError::dependency(format!("{}:{}", e.code(), e.reason())))?
        .ok_or_else(|| {
            DocumentError::dependency(format!("role_unmapped:{}:{}", role.as_str(), currency))
        })?;
    account_number_of(tx, &id).await
}

/// Resolve one line's target account: explicit `account_id` wins, else
/// the book's default role mapping for the document's side.
pub async fn resolve_line_account_number(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    line: &DocumentLine,
    side: DocumentSide,
    currency: &str,
) -> Result<String, DocumentError> {
    if let Some(id) = line.account_id {
        return account_number_of(tx, &id).await;
    }
    let role = match side {
        DocumentSide::Receivable => AccountRole::RevenueDefault,
        DocumentSide::Payable => AccountRole::ExpenseDefault,
    };
    role_account_number(tx, book_id, role, currency).await
}

/// The journal's counterpart-control account (AR_CONTROL for the
/// receivable side, AP_CONTROL for payable).
pub async fn control_account_number(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    side: DocumentSide,
    currency: &str,
) -> Result<String, DocumentError> {
    let role = match side {
        DocumentSide::Receivable => AccountRole::ArControl,
        DocumentSide::Payable => AccountRole::ApControl,
    };
    role_account_number(tx, book_id, role, currency).await
}

pub(crate) fn journal_line(account_number: &str, debit: &Decimal, credit: &Decimal) -> Value {
    serde_json::json!({
        "account_number": account_number,
        "debit": format_money(debit),
        "credit": format_money(credit),
    })
}

/// Whether a tax line reverses earlier tax instead of adding to it. The
/// explicit marker wins; a line posted before the marker existed is
/// inferred from its posting side: output tax reverses when it is debited,
/// input tax when it is credited. The tax report and the void mirror both
/// read the marker through this one rule.
pub fn effective_reverses(
    direction: &str,
    debit: &Decimal,
    credit: &Decimal,
    marker: Option<bool>,
) -> bool {
    marker.unwrap_or(match direction {
        "OUTPUT" => *debit > Decimal::ZERO,
        "INPUT" => *credit > Decimal::ZERO,
        _ => false,
    })
}

/// The `tax` object on one journal tax line: the keys
/// `tax::service::expand_taxed_entry` writes for a taxed journal (code,
/// component, direction, base, `line_seq`, rate, jurisdiction, registration,
/// code id, pack and version) plus the determination provenance (`supply`,
/// `place_of_supply`, `tax_source`) and an explicit `reverses` marker. A key
/// whose fact does not exist is left out.
///
/// `self_assessed` marks a reverse-charge leg with
/// `"charge_basis": "REVERSE_CHARGE"`. A supplier-charged line carries no such
/// key, so its object is exactly what it was before reverse charge existed.
#[allow(clippy::too_many_arguments)]
fn tax_line_meta(
    direction: &str,
    code: &str,
    component: &TaxComponentCalc,
    base_amount: &Decimal,
    line_seq: i32,
    stamp: &LineTaxStamp,
    reverses: bool,
    self_assessed: bool,
) -> Value {
    let mut meta = serde_json::json!({
        "code": code,
        "component": component.name,
        "direction": direction,
        "base_amount": format_money(base_amount),
        "line_seq": line_seq,
        "rate": component.rate,
        "reverses": reverses,
    });
    for (key, value) in [
        ("jurisdiction", stamp.jurisdiction.as_deref()),
        ("registration_id", stamp.registration_id.as_deref()),
        ("code_id", stamp.tax_code_id.as_deref()),
        ("pack_id", stamp.pack_id.as_deref()),
        ("pack_version", stamp.pack_version.as_deref()),
        ("supply", stamp.supply.as_deref()),
        ("place_of_supply", stamp.place_of_supply.as_deref()),
        ("tax_source", stamp.tax_source.map(|s| s.as_str())),
    ] {
        if let Some(value) = value {
            meta[key] = value.into();
        }
    }
    if let Some(credit) = stamp.credit.as_ref().filter(|_| direction == "INPUT") {
        meta["itc_eligibility"] = credit.token().into();
    }
    if self_assessed {
        meta["charge_basis"] = ChargeBasis::ReverseCharge.as_str().into();
    }
    meta
}

/// One journal line of a tax component, before its metadata.
#[derive(Debug, Clone, PartialEq)]
struct TaxLeg {
    account: String,
    debit: Decimal,
    credit: Decimal,
    /// `INPUT` or `OUTPUT`, as the tax report reads it.
    direction: &'static str,
}

/// The single line of a supplier-charged component: the tax sits on the same
/// side as the document's net (credit on a sale, debit on a purchase), and a
/// credit or debit note mirrors it.
fn supplier_leg(
    side: DocumentSide,
    forward: bool,
    account: String,
    amount: Decimal,
    direction: &'static str,
) -> TaxLeg {
    let credit_side = matches!(side, DocumentSide::Receivable) == forward;
    let (debit, credit) = if credit_side {
        (Decimal::ZERO, amount)
    } else {
        (amount, Decimal::ZERO)
    };
    TaxLeg {
        account,
        debit,
        credit,
        direction,
    }
}

/// The pair of lines of a reverse-charge component on a purchase: the
/// recipient assesses the tax on itself, so the input side (`offset`, the
/// credit it may claim) is debited and the reverse-charge payable is credited
/// by the same amount. The pair nets to zero and never touches accounts
/// payable. A debit note mirrors both.
fn reverse_charge_legs(
    forward: bool,
    offset: String,
    payable: String,
    amount: Decimal,
) -> [TaxLeg; 2] {
    let (first, second) = if forward {
        ((amount, Decimal::ZERO), (Decimal::ZERO, amount))
    } else {
        ((Decimal::ZERO, amount), (amount, Decimal::ZERO))
    };
    [
        TaxLeg {
            account: offset,
            debit: first.0,
            credit: first.1,
            direction: "INPUT",
        },
        TaxLeg {
            account: payable,
            debit: second.0,
            credit: second.1,
            direction: "OUTPUT",
        },
    ]
}

/// Build the `journal.post` line set for a posting document.
///
/// Per-kind layout (§10.5):
/// - `INVOICE`: DR AR control (gross); CR per-account net (revenue);
///   CR per (line, component) tax on the component's account, OUTPUT meta.
/// - `CREDIT_NOTE`: mirror — CR AR control; DR revenue nets; DR tax
///   components (OUTPUT).
/// - `BILL`: DR per-account net (expense); DR per (line, component) tax,
///   INPUT meta; CR AP control (gross).
/// - `DEBIT_NOTE`: mirror — DR AP control; CR expense nets; CR tax
///   components (INPUT).
///
/// A zero tax/gross is still represented: a document with no tax
/// produces no tax lines; an all-zero gross produces a 0.0000 control
/// line (balanced, still a real journal).
///
/// `stamps` is parallel to `lines`: each tax line carries its document
/// line's provenance, and every one marks explicitly whether it reverses
/// earlier tax (credit and debit notes do, forward documents do not).
pub async fn build_issue_plan(
    tx: &DatabaseTransaction,
    book_id: &Uuid,
    kind: DocumentKind,
    calc: &CalculatedDocument,
    lines: &[DocumentLine],
    stamps: &[LineTaxStamp],
    currency: &str,
) -> Result<Vec<Value>, DocumentError> {
    debug_assert_eq!(calc.lines.len(), lines.len());
    debug_assert_eq!(stamps.len(), lines.len());
    let side = kind.side();
    let control = control_account_number(tx, book_id, side, currency).await?;
    let forward = matches!(kind, DocumentKind::Invoice | DocumentKind::Bill);
    let tax_direction = side.tax_direction();
    let tax_fallback_role = match side {
        DocumentSide::Receivable => AccountRole::TaxPayable,
        DocumentSide::Payable => AccountRole::TaxReceivable,
    };

    // Net amounts grouped per (account, dimension set) — merging across
    // dimension sets would post dimensionless journals and lose the
    // reporting axis (revenue/expense side, sorted for determinism).
    let mut nets: BTreeMap<(String, Option<Uuid>), Decimal> = BTreeMap::new();
    let mut line_accounts = Vec::with_capacity(lines.len());
    for (cl, dl) in calc.lines.iter().zip(lines.iter()) {
        let account = resolve_line_account_number(tx, book_id, dl, side, currency).await?;
        let entry = nets
            .entry((account.clone(), dl.dimension_set_id))
            .or_insert(Decimal::ZERO);
        *entry += cl.net;
        line_accounts.push(account);
    }

    let mut plan: Vec<Value> = Vec::new();

    // Control side (single line at document gross).
    let (ctrl_dr, ctrl_cr) = if forward {
        match side {
            DocumentSide::Receivable => (calc.gross_total, Decimal::ZERO),
            DocumentSide::Payable => (Decimal::ZERO, calc.gross_total),
        }
    } else {
        match side {
            DocumentSide::Receivable => (Decimal::ZERO, calc.gross_total),
            DocumentSide::Payable => (calc.gross_total, Decimal::ZERO),
        }
    };
    plan.push(journal_line(&control, &ctrl_dr, &ctrl_cr));

    // Net-side lines grouped by (account, dimension set).
    for ((account, dimension_set_id), net) in &nets {
        let (dr, cr) = if forward {
            match side {
                DocumentSide::Receivable => (Decimal::ZERO, *net),
                DocumentSide::Payable => (*net, Decimal::ZERO),
            }
        } else {
            match side {
                DocumentSide::Receivable => (*net, Decimal::ZERO),
                DocumentSide::Payable => (Decimal::ZERO, *net),
            }
        };
        let mut line = journal_line(account, &dr, &cr);
        if let Some(dim) = dimension_set_id {
            line["dimension_set_id"] = dim.to_string().into();
        }
        plan.push(line);
    }

    // One tax line per (document line, component) — `line_seq` ties the
    // posting back to the taxed document line (projections persist it as
    // `taxed_line_seq`).
    //
    // A reverse-charge line posts a pair per component instead: debit the
    // input side, credit the reverse-charge payable. The control line above
    // is the supplier gross, which never held that tax.
    //
    // Input tax that is not a credit is debited to the line's own account
    // instead of an input account, so it becomes part of the cost.
    for (((cl, dl), stamp), line_account) in calc
        .lines
        .iter()
        .zip(lines.iter())
        .zip(stamps.iter())
        .zip(line_accounts.iter())
    {
        let to_cost = stamp.credit.as_ref().is_some_and(|c| !c.creditable());
        let tax_code = dl.tax_code.clone().unwrap_or_default();
        let reverse_charge = cl.charge_basis == ChargeBasis::ReverseCharge;
        if reverse_charge && matches!(side, DocumentSide::Receivable) {
            // A reverse-charge purchase code has no meaning on a sale: there
            // is no payable to assess, and the receivable would be short.
            return Err(DocumentError::forbidden(format!(
                "reverse_charge_on_sale:{}",
                dl.ordinal
            )));
        }
        for comp in &cl.components {
            let fallback = if reverse_charge {
                AccountRole::TaxPayable
            } else {
                tax_fallback_role
            };
            let account = if comp.account_number.is_empty() {
                role_account_number(tx, book_id, fallback, currency).await?
            } else {
                comp.account_number.clone()
            };
            let legs = if reverse_charge {
                let offset = match comp.offset_account_number.as_deref() {
                    Some(offset) if !offset.is_empty() => offset.to_string(),
                    _ => {
                        role_account_number(tx, book_id, AccountRole::TaxReceivable, currency)
                            .await?
                    }
                };
                reverse_charge_legs(forward, offset, account, comp.tax_amount).to_vec()
            } else {
                vec![supplier_leg(
                    side,
                    forward,
                    account,
                    comp.tax_amount,
                    tax_direction,
                )]
            };
            for leg in legs {
                let account = if to_cost && leg.direction == "INPUT" {
                    line_account
                } else {
                    &leg.account
                };
                let mut line = journal_line(account, &leg.debit, &leg.credit);
                if let Some(dim) = dl.dimension_set_id {
                    line["dimension_set_id"] = dim.to_string().into();
                }
                line["currency"] = currency.into();
                // `net` is the exclusive taxable base — for inclusive codes
                // `tax_base` still carries the tax-inclusive amount, which
                // would overstate the base on taxable-base reports.
                line["tax"] = tax_line_meta(
                    leg.direction,
                    &tax_code,
                    comp,
                    &cl.net,
                    dl.ordinal,
                    stamp,
                    !forward,
                    reverse_charge,
                );
                plan.push(line);
            }
        }
    }
    Ok(plan)
}

/// The `tax` object of a mirrored line: the original's attribution, with
/// `reverses` set to the negation of the original's effective marker (the
/// explicit key, else the posting-side inference of [`effective_reverses`]),
/// so a mirror always nets the original to zero. `debit` and `credit` are
/// the ORIGINAL line's amounts. Anything that is not a tax object is
/// copied untouched.
fn mirrored_tax(mut tax: Value, debit: &Decimal, credit: &Decimal) -> Value {
    let Some(object) = tax.as_object_mut() else {
        return tax;
    };
    let direction = object
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let marker = object.get("reverses").and_then(Value::as_bool);
    let original = effective_reverses(&direction, debit, credit, marker);
    object.insert("reverses".to_string(), Value::Bool(!original));
    tax
}

/// Load the issued journal's lines to mirror them for a void — the
/// reversal replays the original posting with debit/credit swapped,
/// preserving every account/tax attribution. The original journal is not
/// touched; each mirrored tax line gets the opposite `reverses` marker.
pub async fn load_journal_mirror(
    tx: &DatabaseTransaction,
    journal_id: &Uuid,
) -> Result<Vec<Value>, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT account_number, debit_amount::text, credit_amount::text, \
                    currency::text, tax_snapshot::text \
             FROM book_journal_lines WHERE journal_id = $1::uuid \
             ORDER BY ordinal",
            vec![journal_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let dr: Decimal = ru::req_str(r, "debit_amount")?
            .parse()
            .map_err(|_| DocumentError::dependency("mirror_debit_decode"))?;
        let cr: Decimal = ru::req_str(r, "credit_amount")?
            .parse()
            .map_err(|_| DocumentError::dependency("mirror_credit_decode"))?;
        let mut line = journal_line(&ru::req_str(r, "account_number")?, &cr, &dr);
        if let Some(cur) = ru::opt_str(r, "currency")? {
            line["currency"] = cur.into();
        }
        if let Some(tax) = ru::opt_json(r, "tax_snapshot")? {
            line["tax"] = mirrored_tax(tax, &dr, &cr);
        }
        out.push(line);
    }
    Ok(out)
}

/// Commit a `journal.post` through the posting bridge inside the caller's
/// transaction. The synthetic envelope carries this command's
/// `command_id` so journal/event ids derive deterministically from the
/// issuing/voiding command (replay names the same rows).
pub async fn commit_journal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: Uuid,
    accounting_date: &crate::finance::context::AccountingDate,
    description: &str,
    lines: Vec<Value>,
    journal_key: &str,
) -> Result<(Uuid, String), DocumentError> {
    let payload = serde_json::json!({
        "book_id": book_id.to_string(),
        "accounting_date": accounting_date.to_db_string(),
        "description": description,
        "lines": lines,
    });
    let envelope = CommandEnvelope {
        command_type: posting::JOURNAL_POST.to_string(),
        contract_version: 1,
        idempotency_key: format!("{}#{journal_key}", inv.envelope.idempotency_key),
        entity_id: inv.envelope.entity_id,
        book_id: Some(book_id),
        target: None,
        payload,
        source_refs: inv.envelope.source_refs.clone(),
        correlation_id: inv.envelope.correlation_id.clone(),
        causation_id: Some(inv.command_id.to_string()),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: Some(PostingScope {
            accounting_date: *accounting_date,
            book_ids: vec![book_id],
        }),
    };
    let digest = envelope.payload_digest();
    // A document command can commit several journal legs in one
    // transaction (cancel_replace voids + reissues) — each leg gets its
    // own deterministic journal-command identity so every derived row
    // id (journal, lines, ledger event) stays collision-free while a
    // replay still names the same rows.
    let journal_command_id = crate::finance::commands::digest::command_identity(
        &inv.context.tenant_id(),
        posting::JOURNAL_POST,
        &envelope.idempotency_key,
        &digest,
    );
    let journal_inv = Invocation {
        context: inv.context.clone(),
        envelope,
        command_id: journal_command_id,
        payload_digest: digest,
        claim: None,
    };
    let outcome = posting::bridge::run(tx, journal_inv)
        .await
        .map_err(DocumentError::from)?;
    let journal_id = crate::finance::commands::digest::effect_identity(
        &journal_command_id,
        posting::BOOK_JOURNAL_EFFECT_KEY,
    );
    let journal_number = outcome
        .result
        .get("journal_number")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Ok((journal_id, journal_number))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::commercial::documents::types::TaxSource;
    use proptest::prelude::*;

    fn component() -> TaxComponentCalc {
        TaxComponentCalc {
            name: "CGST".into(),
            rate: "9".into(),
            account_number: "2300".into(),
            offset_account_number: None,
            tax_amount: Decimal::new(900, 2),
        }
    }

    fn full_stamp() -> LineTaxStamp {
        LineTaxStamp {
            jurisdiction: Some("IN".into()),
            registration_id: Some("22222222-2222-2222-2222-222222222222".into()),
            tax_code_id: Some("11111111-1111-1111-1111-111111111111".into()),
            pack_id: Some("in-gst".into()),
            pack_version: Some("2026.1.0".into()),
            supply: Some("intra_state".into()),
            place_of_supply: Some("27".into()),
            hsn_sac: None,
            tax_category: None,
            tax_source: Some(TaxSource::NotDetermined),
            credit: None,
        }
    }

    #[test]
    fn only_an_input_leg_says_whether_its_tax_is_a_credit() {
        let mut stamp = full_stamp();
        stamp.credit = Some(super::super::input_credit::LineCredit {
            outcome: crate::tax::gst::ItcEligibility::Unreviewed,
            blocked: false,
            rule_key: None,
            reason: None,
            unevaluated: vec!["motor-vehicles".into()],
            overridden: false,
            override_reason: None,
        });
        let meta = |direction, stamp: &LineTaxStamp| {
            tax_line_meta(
                direction,
                "RCM18",
                &component(),
                &Decimal::new(10000, 2),
                1,
                stamp,
                false,
                true,
            )
        };
        assert_eq!(meta("INPUT", &stamp)["itc_eligibility"], "UNREVIEWED");
        assert!(meta("OUTPUT", &stamp).get("itc_eligibility").is_none());
        assert!(meta("INPUT", &full_stamp())
            .get("itc_eligibility")
            .is_none());
    }

    #[test]
    fn tax_meta_carries_the_expand_taxed_entry_keys_and_the_provenance() {
        let meta = tax_line_meta(
            "OUTPUT",
            "GST9",
            &component(),
            &Decimal::new(10000, 2),
            3,
            &full_stamp(),
            false,
            false,
        );
        assert_eq!(meta["code"], "GST9");
        assert_eq!(meta["component"], "CGST");
        assert_eq!(meta["direction"], "OUTPUT");
        assert_eq!(meta["base_amount"], "100.0000");
        assert_eq!(meta["line_seq"], 3);
        assert_eq!(meta["rate"], "9");
        assert_eq!(meta["jurisdiction"], "IN");
        assert_eq!(
            meta["registration_id"],
            "22222222-2222-2222-2222-222222222222"
        );
        assert_eq!(meta["code_id"], "11111111-1111-1111-1111-111111111111");
        assert_eq!(meta["pack_id"], "in-gst");
        assert_eq!(meta["pack_version"], "2026.1.0");
        assert_eq!(meta["supply"], "intra_state");
        assert_eq!(meta["place_of_supply"], "27");
        assert_eq!(meta["tax_source"], "NOT_DETERMINED");
        assert_eq!(meta["reverses"], false);
    }

    #[test]
    fn tax_meta_always_marks_reverses_and_omits_unknown_facts() {
        let meta = tax_line_meta(
            "INPUT",
            "VAT20",
            &component(),
            &Decimal::ZERO,
            1,
            &LineTaxStamp::default(),
            true,
            false,
        );
        assert_eq!(meta["reverses"], true);
        assert!(
            meta.get("charge_basis").is_none(),
            "a supplier-charged line carries no charge basis"
        );
        for absent in [
            "jurisdiction",
            "registration_id",
            "code_id",
            "pack_id",
            "pack_version",
            "supply",
            "place_of_supply",
            "tax_source",
        ] {
            assert!(meta.get(absent).is_none(), "{absent} must be omitted");
        }
    }

    #[test]
    fn a_reverse_charge_leg_is_marked_and_nothing_else_changes() {
        let plain = tax_line_meta(
            "INPUT",
            "RCM18",
            &component(),
            &Decimal::new(10000, 2),
            1,
            &full_stamp(),
            false,
            false,
        );
        let mut marked = tax_line_meta(
            "INPUT",
            "RCM18",
            &component(),
            &Decimal::new(10000, 2),
            1,
            &full_stamp(),
            false,
            true,
        );
        assert_eq!(marked["charge_basis"], "REVERSE_CHARGE");
        marked.as_object_mut().unwrap().remove("charge_basis");
        assert_eq!(marked, plain);
    }

    /// The four supplier-charged layouts are the ones the plan always posted.
    #[test]
    fn a_supplier_charged_component_sits_on_the_nets_side() {
        let amount = Decimal::new(900, 2);
        let leg = |side, forward| supplier_leg(side, forward, "2300".into(), amount, "X");
        let (dr, cr) = (
            |l: &TaxLeg| (l.debit, l.credit) == (amount, Decimal::ZERO),
            |l: &TaxLeg| (l.debit, l.credit) == (Decimal::ZERO, amount),
        );
        assert!(
            cr(&leg(DocumentSide::Receivable, true)),
            "invoice credits tax"
        );
        assert!(dr(&leg(DocumentSide::Payable, true)), "bill debits tax");
        assert!(
            dr(&leg(DocumentSide::Receivable, false)),
            "credit note debits"
        );
        assert!(cr(&leg(DocumentSide::Payable, false)), "debit note credits");
    }

    #[test]
    fn a_reverse_charge_component_debits_input_and_credits_its_payable() {
        let amount = Decimal::new(900, 2);
        let [input, payable] = reverse_charge_legs(true, "1410".into(), "2115".into(), amount);
        assert_eq!(
            (
                input.account.as_str(),
                input.debit,
                input.credit,
                input.direction
            ),
            ("1410", amount, Decimal::ZERO, "INPUT")
        );
        assert_eq!(
            (
                payable.account.as_str(),
                payable.debit,
                payable.credit,
                payable.direction
            ),
            ("2115", Decimal::ZERO, amount, "OUTPUT")
        );

        // A debit note mirrors both sides.
        let [input, payable] = reverse_charge_legs(false, "1410".into(), "2115".into(), amount);
        assert_eq!((input.debit, input.credit), (Decimal::ZERO, amount));
        assert_eq!((payable.debit, payable.credit), (amount, Decimal::ZERO));
    }

    proptest! {
        /// A reverse-charge pair never changes what a journal owes anyone:
        /// its debits equal its credits for any amount, forward or mirrored.
        #[test]
        fn a_reverse_charge_pair_always_nets_to_zero(units in 0i64..=10_000_000_000, forward in any::<bool>()) {
            let amount = Decimal::new(units, 4);
            let legs = reverse_charge_legs(forward, "1410".into(), "2115".into(), amount);
            let debit: Decimal = legs.iter().map(|l| l.debit).sum();
            let credit: Decimal = legs.iter().map(|l| l.credit).sum();
            prop_assert_eq!(debit, credit);
            prop_assert_eq!(debit, amount);
        }
    }

    #[test]
    fn effective_reverses_prefers_the_marker_then_the_posting_side() {
        let (one, zero) = (Decimal::ONE, Decimal::ZERO);
        assert!(effective_reverses("OUTPUT", &one, &zero, None));
        assert!(!effective_reverses("OUTPUT", &zero, &one, None));
        assert!(effective_reverses("INPUT", &zero, &one, None));
        assert!(!effective_reverses("INPUT", &one, &zero, None));
        assert!(!effective_reverses("OUTPUT", &zero, &zero, None));
        assert!(!effective_reverses("OUTPUT", &one, &zero, Some(false)));
        assert!(effective_reverses("INPUT", &one, &zero, Some(true)));
    }

    #[test]
    fn a_pre_phase_credit_note_mirrors_to_a_forward_line() {
        // A credit note posted before the marker existed: OUTPUT tax debited,
        // no `reverses` key, so it counted -X. Its void mirror is an OUTPUT
        // credit marked forward (+X); the pair nets to zero.
        let original = serde_json::json!({"code": "GST9", "direction": "OUTPUT"});
        let mirrored = mirrored_tax(original, &Decimal::new(900, 2), &Decimal::ZERO);
        assert_eq!(mirrored["reverses"], false);
        assert_eq!(mirrored["code"], "GST9");
    }

    #[test]
    fn mirroring_leaves_a_non_object_untouched() {
        let value = serde_json::json!("not-a-tax-object");
        assert_eq!(
            mirrored_tax(value.clone(), &Decimal::ONE, &Decimal::ZERO),
            value
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        /// A mirror always nets its original to zero: for every direction,
        /// posting side and marker (explicit or absent), the mirrored line
        /// (debit and credit swapped, marker rewritten) reverses exactly when
        /// the original does not.
        #[test]
        fn a_mirror_negates_the_original_marker(
            output in any::<bool>(),
            debit_side in any::<bool>(),
            amount in 0i64..1_000_000,
            marker in proptest::option::of(any::<bool>()),
        ) {
            let direction = if output { "OUTPUT" } else { "INPUT" };
            let amount = Decimal::new(amount, 4);
            let (debit, credit) = if debit_side {
                (amount, Decimal::ZERO)
            } else {
                (Decimal::ZERO, amount)
            };
            let mut original = serde_json::json!({"code": "X", "direction": direction});
            if let Some(m) = marker {
                original["reverses"] = m.into();
            }
            let before = effective_reverses(direction, &debit, &credit, marker);
            let mirrored = mirrored_tax(original, &debit, &credit);
            let after = effective_reverses(
                direction,
                &credit,
                &debit,
                mirrored["reverses"].as_bool(),
            );
            prop_assert_eq!(after, !before);
        }
    }
}
