//! One document as a customer sees it, built from the frozen snapshot and facts
//! and nothing else. The PDF, the customer page and the email all read this, so
//! they cannot disagree. It holds no internal identifier.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::Value;

use super::{printed, text};
use crate::finance::commands::error::CommandError;
use crate::finance::commercial::documents::gst_facts::is_outward_reverse_charge;
use crate::render::{format_money, format_money_printed};

/// The sender or the customer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Contact {
    pub name: String,
    /// The registered name, when it is not the name used on documents.
    pub legal_name: Option<String>,
    pub address_lines: Vec<String>,
    pub tax_id_label: Option<String>,
    pub tax_id: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

/// Where to pay by bank transfer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Bank {
    pub account_name: Option<String>,
    pub account_number: String,
    pub bank_name: Option<String>,
    pub branch: Option<String>,
    pub routing_label: String,
    pub routing_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub description: String,
    pub hsn_sac: Option<String>,
    pub quantity: String,
    pub unit: Option<String>,
    pub unit_price: String,
    pub discount: Option<String>,
    pub tax_rate: Option<String>,
    pub amount: String,
}

/// An amount with its name, such as `CGST 9%`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Named {
    pub label: String,
    pub amount: String,
}

/// One HSN or SAC and rate of a GST document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaxGroup {
    pub hsn_sac: Option<String>,
    pub taxable: String,
    pub taxes: Vec<Named>,
}

/// What a credit note refers to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Original {
    pub number: String,
    pub issue_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentView {
    /// `INVOICE`, `QUOTE` or `CREDIT_NOTE`.
    pub kind: String,
    pub title: String,
    pub number: String,
    pub issue_date: String,
    /// When payment is due, or how long a quote is valid.
    pub due_date: Option<String>,
    pub currency: String,
    pub seller: Contact,
    pub buyer: Contact,
    pub place_of_supply: Option<String>,
    pub original: Option<Original>,
    pub reason: Option<String>,
    pub lines: Vec<Line>,
    pub prices_include_tax: bool,
    pub subtotal: String,
    /// The taxes charged, then any income tax collected with the invoice.
    pub taxes: Vec<Named>,
    pub rounding: Option<String>,
    pub total: String,
    /// The four-decimal total in the books, when it is not the printed one.
    pub exact_total: Option<String>,
    /// The customer accounts for the tax on this supply (reverse charge).
    pub tax_payable_by_recipient: bool,
    /// Those taxes, when the document states them; not part of the total.
    pub reverse_charge: Vec<Named>,
    pub tax_summary: Vec<TaxGroup>,
    pub memo: Option<String>,
    pub footer_note: Option<String>,
    pub bank: Option<Bank>,
    pub upi_id: Option<String>,
    #[serde(skip)]
    pub logo_sha256: Option<String>,
}

fn shape(key: &str) -> CommandError {
    CommandError::dependency(format!("snapshot_shape:{key}"))
}

fn req(value: &Value, key: &str) -> Result<String, CommandError> {
    text(value, key)
        .map(str::to_string)
        .ok_or_else(|| shape(key))
}

fn own(value: &Value, key: &str) -> Option<String> {
    text(value, key).map(str::to_string)
}

fn number(value: &Value, key: &str) -> Result<Decimal, CommandError> {
    text(value, key)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| shape(key))
}

pub(super) fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// The tax numbers of a seller who issued under several, in words, and what
/// they are called. `None` when there are not several.
fn tax_ids(seller: &Value) -> Option<(String, String)> {
    let list = seller["tax_ids"].as_array().filter(|l| l.len() > 1)?;
    let label = own(&list[0], "label").unwrap_or_default();
    let same = list.iter().all(|t| text(t, "label") == Some(&label));
    let shown: Vec<String> = list
        .iter()
        .filter_map(|t| {
            let mut words = own(t, "tax_id")?;
            if let (false, Some(label)) = (same, text(t, "label")) {
                words = format!("{label} {words}");
            }
            if let Some(place) = text(t, "place") {
                words = format!("{words} ({place})");
            }
            Some(words)
        })
        .collect();
    let label = if same { label } else { "Tax ID".to_string() };
    Some((label, shown.join(", ")))
}

pub(super) fn seller(facts: &Value) -> Contact {
    let s = &facts["seller"];
    let name = own(s, "business_name").unwrap_or_default();
    let (tax_id_label, tax_id) = match tax_ids(s) {
        Some((label, numbers)) => (Some(label), Some(numbers)),
        None => (own(s, "tax_id_label"), own(s, "tax_id")),
    };
    Contact {
        legal_name: own(s, "legal_name").filter(|legal| *legal != name),
        name,
        address_lines: strings(&s["address_lines"]),
        tax_id_label,
        tax_id,
        phone: own(s, "phone"),
        email: own(s, "reply_to_email"),
    }
}

pub(super) fn buyer(facts: &Value) -> Contact {
    let b = &facts["buyer"];
    Contact {
        name: own(b, "name").unwrap_or_default(),
        address_lines: strings(&b["address_lines"]),
        tax_id_label: own(b, "tax_id_label"),
        tax_id: own(b, "tax_id"),
        ..Contact::default()
    }
}

pub(super) fn bank(facts: &Value) -> Option<Bank> {
    let b = &facts["seller"]["bank"];
    Some(Bank {
        account_number: own(b, "account_number")?,
        account_name: own(b, "account_name"),
        bank_name: own(b, "bank_name"),
        branch: own(b, "branch"),
        routing_label: own(b, "routing_label").unwrap_or_else(|| "IFSC".into()),
        routing_code: own(b, "routing_code"),
    })
}

fn title(kind: &str, taxed: bool) -> Result<&'static str, CommandError> {
    Ok(match kind {
        "INVOICE" if taxed => "Tax invoice",
        "INVOICE" => "Invoice",
        "QUOTE" => "Quotation",
        "CREDIT_NOTE" => "Credit note",
        _ => return Err(CommandError::forbidden("not_a_customer_document")),
    })
}

/// Tax of one component over the document, exact, in the order first met.
#[derive(Default)]
struct Components(Vec<(String, Decimal)>);

impl Components {
    fn add(&mut self, label: String, amount: Decimal) {
        match self.0.iter_mut().find(|(l, _)| *l == label) {
            Some((_, total)) => *total += amount,
            None => self.0.push((label, amount)),
        }
    }
}

/// What one HSN or SAC and set of rates adds up to.
struct Group {
    hsn_sac: Option<String>,
    taxable: Decimal,
    taxes: Vec<(String, Decimal)>,
}

impl DocumentView {
    pub fn build(snapshot: &Value, facts: &Value) -> Result<Self, CommandError> {
        let kind = req(snapshot, "document_kind")?;
        let currency = req(snapshot, "currency")?;
        let money = |v: &Decimal| format_money_printed(v, &currency);
        let mut source: Vec<&Value> = snapshot["lines"]
            .as_array()
            .filter(|l| !l.is_empty())
            .ok_or_else(|| shape("lines"))?
            .iter()
            .collect();
        source.sort_by_key(|l| l["ordinal"].as_i64());
        let codes: BTreeMap<i64, String> = facts["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| Some((l["ordinal"].as_i64()?, own(l, "hsn_sac")?)))
            .collect();

        let mut nets = Vec::new();
        let (mut charged, mut reverse) = (Components::default(), Components::default());
        let mut groups: Vec<Group> = Vec::new();
        let mut lines = Vec::new();
        let (mut include_tax, mut by_recipient) = (false, false);
        for l in source {
            let net = number(l, "net_amount")?;
            let hsn_sac = l["ordinal"].as_i64().and_then(|o| codes.get(&o)).cloned();
            let discount = number(l, "line_discount")? + number(l, "doc_discount_share")?;
            let reversed = text(l, "charge_basis").is_some();
            by_recipient |= reversed
                || text(l, "tax_code").is_some_and(is_outward_reverse_charge)
                || l["tax_determination"]["reverse_charge"] == Value::Bool(true);
            include_tax |= text(l, "tax_mode") == Some("INCLUSIVE");
            let mut taxes = Vec::new();
            let mut rate = Decimal::ZERO;
            for c in l["tax_components"].as_array().into_iter().flatten() {
                let percent: Decimal = number(c, "rate")?;
                let amount = number(c, "tax_amount")?;
                let label = format!("{} {}%", req(c, "name")?, printed::rate(&percent, 0));
                rate += percent;
                let bucket = if reversed { &mut reverse } else { &mut charged };
                // A zero rate belongs in the summary, not among the totals.
                if !percent.is_zero() {
                    bucket.add(label.clone(), amount);
                }
                taxes.push((label, amount));
            }
            let taxed = !taxes.is_empty();
            if taxed {
                let same = |g: &&mut Group| {
                    g.hsn_sac == hsn_sac
                        && g.taxes.iter().map(|t| &t.0).eq(taxes.iter().map(|t| &t.0))
                };
                match groups.iter_mut().find(same) {
                    Some(group) => {
                        group.taxable += printed::round(&net);
                        for (total, (_, amount)) in group.taxes.iter_mut().zip(&taxes) {
                            total.1 += amount;
                        }
                    }
                    None => groups.push(Group {
                        hsn_sac: hsn_sac.clone(),
                        taxable: printed::round(&net),
                        taxes,
                    }),
                }
            }
            let price = printed::rate(&number(l, "unit_price")?, 2);
            lines.push(Line {
                description: own(l, "description").unwrap_or_default(),
                hsn_sac,
                quantity: printed::rate(&number(l, "quantity")?, 0),
                unit: own(l, "uom_code"),
                unit_price: price,
                discount: (!discount.is_zero()).then(|| money(&discount)),
                tax_rate: taxed.then(|| format!("{}%", printed::rate(&rate, 0))),
                amount: money(&net),
            });
            nets.push(net);
        }

        // Income tax collected at source is no part of the invoice's own total,
        // but the customer owes it with the invoice, so it is one more tax here
        // and the total is what is due.
        let collected = match facts.get("collected").filter(|c| !c.is_null()) {
            Some(c) => Some((
                format!(
                    "TCS {}% (section {})",
                    printed::rate(&number(c, "rate")?, 0),
                    req(c, "section")?
                ),
                number(c, "amount")?,
            )),
            None => None,
        };
        let mut due = number(snapshot, "gross_total")?;
        let mut exact: Vec<Decimal> = charged.0.iter().map(|(_, amount)| *amount).collect();
        if let Some((_, amount)) = &collected {
            due += *amount;
            exact.push(*amount);
        }
        let foot = printed::totals(&nets, &exact, &due);
        let name = |components: &Components, amounts: &[Decimal]| -> Vec<Named> {
            let named = components
                .0
                .iter()
                .zip(amounts)
                .map(|((label, _), amount)| Named {
                    label: label.clone(),
                    amount: money(amount),
                });
            named.collect()
        };
        let mut taxes = name(&charged, &foot.taxes);
        if let (Some((label, _)), Some(amount)) = (collected, foot.taxes.last()) {
            taxes.push(Named {
                label,
                amount: money(amount),
            });
        }
        let reversed: Vec<Decimal> = reverse.0.iter().map(|(_, a)| printed::round(a)).collect();
        // Each tax splits over the groups so the groups add up to the foot.
        for (label, total) in charged.0.iter().chain(&reverse.0) {
            let held: Vec<(usize, usize)> = groups
                .iter()
                .enumerate()
                .flat_map(|(g, group)| {
                    let at = group.taxes.iter().position(|t| t.0 == *label);
                    at.map(|t| (g, t))
                })
                .collect();
            let parts: Vec<Decimal> = held.iter().map(|&(g, t)| groups[g].taxes[t].1).collect();
            let split = printed::allocate(printed::round(total), &parts);
            for ((g, t), amount) in held.into_iter().zip(split) {
                groups[g].taxes[t].1 = amount;
            }
        }

        let seller = seller(facts);
        let gst = seller.tax_id_label.as_deref() == Some("GSTIN");
        let place = &facts["place_of_supply"];
        let asks_for_money = kind == "INVOICE";
        Ok(Self {
            title: title(&kind, gst || !charged.0.is_empty())?.to_string(),
            number: req(snapshot, "document_number")?,
            issue_date: req(snapshot, "issue_date")?,
            due_date: own(facts, "due_date").or_else(|| own(snapshot, "due_date")),
            place_of_supply: own(place, "name")
                .map(|n| format!("{n} ({})", text(place, "code").unwrap_or_default())),
            original: own(&facts["original"], "number").map(|number| Original {
                number,
                issue_date: own(&facts["original"], "issue_date"),
            }),
            reason: own(snapshot, "independent_credit_reason"),
            lines,
            prices_include_tax: include_tax,
            subtotal: money(&foot.subtotal),
            taxes,
            rounding: (!foot.rounding.is_zero()).then(|| money(&foot.rounding)),
            total: money(&foot.total),
            exact_total: foot.exact.as_ref().map(format_money),
            tax_payable_by_recipient: by_recipient,
            reverse_charge: name(&reverse, &reversed),
            tax_summary: groups
                .into_iter()
                .map(|g| TaxGroup {
                    hsn_sac: g.hsn_sac,
                    taxable: money(&g.taxable),
                    taxes: g
                        .taxes
                        .into_iter()
                        .map(|(label, amount)| Named {
                            label,
                            amount: money(&amount),
                        })
                        .collect(),
                })
                .collect(),
            memo: own(snapshot, "memo"),
            footer_note: own(&facts["seller"], "footer_note"),
            bank: bank(facts).filter(|_| asks_for_money),
            upi_id: own(&facts["seller"], "upi_id").filter(|_| asks_for_money && currency == "INR"),
            logo_sha256: own(&facts["seller"], "logo_sha256"),
            buyer: buyer(facts),
            seller,
            currency,
            kind,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatementLine {
    pub date: String,
    pub detail: String,
    pub reference: String,
    pub amount: String,
    pub balance: String,
}

/// One currency of a statement. Currencies are never added together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatementSection {
    pub currency: String,
    pub opening: String,
    pub lines: Vec<StatementLine>,
    pub closing: String,
    pub exact_closing: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatementView {
    /// Always `STATEMENT`.
    pub kind: String,
    pub title: String,
    pub from: String,
    pub to: String,
    pub seller: Contact,
    pub buyer: Contact,
    pub sections: Vec<StatementSection>,
    pub footer_note: Option<String>,
    pub bank: Option<Bank>,
    pub upi_id: Option<String>,
    #[serde(skip)]
    pub logo_sha256: Option<String>,
}

fn movement(kind: &str, source: &str) -> &'static str {
    match (kind, source) {
        ("DOCUMENT_ISSUED", _) => "Invoice",
        (_, "RECEIPT") => "Payment received",
        (_, "CREDIT_NOTE") => "Credit note",
        ("SETTLEMENT_RELEASED", "WITHHOLDING") => "Tax deduction reversed",
        (_, "WITHHOLDING") => "Tax deducted by you",
        (_, "WRITE_OFF") => "Written off",
        (_, "VOID_ABSORB") => "Invoice cancelled",
        (_, "REFUND") => "Refund",
        (_, "CHARGEBACK") => "Payment returned",
        ("SETTLEMENT_RELEASED", _) => "Payment reversed",
        _ => "Adjustment",
    }
}

impl StatementView {
    /// `payload` is a frozen statement: `{from, to, facts, statements}`.
    pub fn build(payload: &Value) -> Result<Self, CommandError> {
        let facts = &payload["facts"];
        let mut sections = Vec::new();
        for s in payload["statements"].as_array().into_iter().flatten() {
            let currency = req(s, "currency")?;
            let money = |v: &Decimal| format_money_printed(v, &currency);
            let mut moves = Vec::new();
            for l in s["lines"].as_array().into_iter().flatten() {
                let amount = number(l, "amount")?;
                let source = text(l, "source_kind").unwrap_or_default();
                let detail = movement(&req(l, "kind")?, source);
                // Income tax collected with an invoice is a line of its own.
                let collected = match text(l, "collected") {
                    Some(_) => number(l, "collected")?,
                    None => Decimal::ZERO,
                };
                for (detail, part) in [
                    (detail, amount - collected),
                    ("Tax collected at source (TCS), invoice", collected),
                ] {
                    // Applying a payment moves nothing: the customer owes the
                    // same.
                    if !part.is_zero() {
                        moves.push((l, detail, part));
                    }
                }
            }
            let amounts: Vec<Decimal> = moves.iter().map(|(_, _, amount)| *amount).collect();
            let shown = printed::statement(&number(s, "opening_balance")?, &amounts);
            let mut lines = Vec::new();
            for ((l, detail, _), (amount, balance)) in moves.iter().zip(&shown.lines) {
                lines.push(StatementLine {
                    date: req(l, "accounting_date")?,
                    detail: detail.to_string(),
                    reference: own(l, "document_number").unwrap_or_default(),
                    amount: money(amount),
                    balance: money(balance),
                });
            }
            sections.push(StatementSection {
                opening: money(&shown.opening),
                closing: money(&shown.closing),
                exact_closing: shown.exact.as_ref().map(format_money),
                lines,
                currency,
            });
        }
        Ok(Self {
            kind: "STATEMENT".into(),
            title: "Statement of account".into(),
            from: req(payload, "from")?,
            to: req(payload, "to")?,
            seller: seller(facts),
            buyer: buyer(facts),
            upi_id: own(&facts["seller"], "upi_id")
                .filter(|_| sections.iter().any(|s| s.currency == "INR")),
            sections,
            footer_note: own(&facts["seller"], "footer_note"),
            bank: bank(facts),
            logo_sha256: own(&facts["seller"], "logo_sha256"),
        })
    }
}
