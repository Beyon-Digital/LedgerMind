//! Purchases against GSTR-2B (`india-gst-returns` requirements 3.4 to 3.6).
//!
//! A bill is known to a statement by its supplier's GSTIN and the supplier's
//! own number and date, never by the number our books gave it. An expense claim
//! can hold several suppliers' invoices, each compared on its own. An invoice
//! matches at most one row and a row at most one invoice. A match alone
//! claims nothing: credit also needs the portal to call it available, an
//! ordinary charge, and a person's attestation that does not leave it out. Every
//! doubt is settled towards less credit.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::books::{BookRecord, SupplierRef};
use super::classify::Reported;
use super::gstr2b::{Row, RowKind, Statement};
use super::late_credit::{can_claim, claim_by, is_lost_in, is_near, OlderRow};
use super::review::{Decisions, NoteLink};
use super::values::{paise, DocKind, Exception, Heads};
use super::TaxPeriod;
use crate::finance::commercial::documents::types::SupplierInvoice;
use crate::render::format_money;

/// One month's statement as preparation reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MonthStatement {
    /// `YYYY-MM`.
    pub month: String,
    /// The stored version and its digest; none when nothing was imported.
    pub version: Option<i32>,
    pub digest: Option<String>,
    #[serde(skip)]
    pub statement: Option<Statement>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Matched,
    AmountMismatch,
    #[serde(rename = "IN_BOOKS_NOT_IN_2B")]
    InBooksNotIn2b,
    #[serde(rename = "IN_2B_NOT_IN_BOOKS")]
    In2bNotInBooks,
    ItcNotAvailable,
    /// A bill of an earlier, filed return that no statement has listed yet.
    WaitingForSupplier,
    /// The last day for taking its credit has passed.
    CreditTimeLimitPassed,
}

/// A document of either side with what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Compared {
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_id: Option<Uuid>,
    /// Our own number of the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gstin: Option<String>,
    pub supplier: String,
    /// The supplier's number and date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<SupplierRef>,
    pub kind: RowKind,
    /// The tax of the books and of the statement, for the ones that have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub books: Option<Heads>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statement: Option<Heads>,
    /// The statement month the row is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<String>,
    /// The last day on which a return can take the credit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_by: Option<NaiveDate>,
    /// The credit this return takes for it, before blocked credit is reversed.
    pub claimed: Heads,
    /// What differs, or the portal's reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The credit of table 4.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Credit {
    /// 4(A)(2): import of services.
    pub import_of_services: Heads,
    /// 4(A)(3): other supplies on reverse charge.
    pub reverse_charge: Heads,
    /// 4(A)(5) before notes: matched, available and attested.
    pub other: Heads,
    /// What supplier credit notes and our debit notes take back from 4(A)(5).
    pub notes: Heads,
    /// 4(B)(1): credit that section 17(5) blocks.
    pub blocked: Heads,
    /// 4(B)(2): credit of bills cancelled after an earlier return claimed it.
    #[serde(default)]
    pub reversed: Heads,
}

impl Credit {
    /// 4(C), which may be negative.
    pub fn net(&self) -> Heads {
        self.import_of_services + self.reverse_charge + self.other
            - self.notes
            - self.blocked
            - self.reversed
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reconciled {
    pub rows: Vec<Compared>,
    pub credit: Credit,
    /// The net credit each document adds or takes back. A document whose
    /// credit was taken is here even when blocked credit leaves nothing.
    pub by_document: BTreeMap<Uuid, Heads>,
    /// The earliest last day of any bill whose credit is taken.
    pub claim_by: Option<NaiveDate>,
    pub exceptions: Vec<Exception>,
}

impl Reconciled {
    fn count(&mut self, header_id: Uuid, net: Heads) {
        *self.by_document.entry(header_id).or_default() += net;
    }

    /// The credit of a bill was taken: it has to be furnished by `last`.
    fn take(&mut self, header_id: Uuid, net: Heads, last: NaiveDate) {
        self.count(header_id, net);
        self.claim_by = Some(self.claim_by.map_or(last, |d| d.min(last)));
    }
}

/// Everything the credit of one return is worked out from.
#[derive(Debug, Clone, Copy)]
pub struct Purchases<'a> {
    /// The registration's own GSTIN.
    pub own_gstin: &'a str,
    pub period: TaxPeriod,
    /// The purchases of the period.
    pub documents: &'a [Reported],
    /// Bills of filed returns that still wait for their credit.
    pub waiting: &'a [Reported],
    /// The statement of each month of the period.
    pub statements: &'a [MonthStatement],
    /// Rows of earlier months.
    pub older: &'a [OlderRow],
    /// The rows filed returns have taken.
    pub taken: &'a BTreeSet<Key>,
    pub decisions: &'a Decisions,
}

/// What identifies a supplier's document on both sides.
pub type Key = (String, String, NaiveDate, bool);

pub(super) fn key(gstin: &str, number: &str, date: NaiveDate, credit: bool) -> Key {
    (
        gstin.to_string(),
        number.trim().to_ascii_uppercase(),
        date,
        credit,
    )
}

/// The tax of a purchase, split by what may be done with it.
#[derive(Default)]
struct Parts {
    /// Charged by the supplier.
    ordinary: Heads,
    blocked: Heads,
    unreviewed: Heads,
    /// Assessed by us on ourselves.
    own: Heads,
    own_blocked: Heads,
    own_unreviewed: Heads,
}

fn parts(doc: &Reported) -> Parts {
    parts_of(doc.records.iter().map(|x| &x.record))
}

fn parts_of<'r>(records: impl Iterator<Item = &'r BookRecord>) -> Parts {
    let mut p = Parts::default();
    for r in records {
        if r.reverse_charge {
            p.own += r.tax;
            p.own_blocked += r.blocked;
            p.own_unreviewed += r.unreviewed;
        } else {
            p.ordinary += r.tax;
            p.blocked += r.blocked;
            p.unreviewed += r.unreviewed;
        }
    }
    p
}

/// One supplier's invoice in the books: a bill, or a part of an expense claim.
struct Invoice<'d> {
    doc: &'d Reported,
    gstin: Option<&'d str>,
    reference: Option<SupplierRef>,
    parts: Parts,
    /// Whether it is of an earlier return.
    late: bool,
}

/// The invoices of a purchase. What a claim holds without its supplier's invoice
/// went to cost, so there is nothing of it to look for.
fn invoices<'d>(doc: &'d Reported, late: bool, decisions: &Decisions) -> Vec<Invoice<'d>> {
    let records = || doc.records.iter().map(|x| &x.record);
    let suppliers: BTreeSet<Option<&SupplierInvoice>> =
        records().map(|r| r.supplier.as_ref()).collect();
    suppliers
        .into_iter()
        .map(|supplier| {
            let mut parts = parts_of(records().filter(|r| r.supplier.as_ref() == supplier));
            let (gstin, reference) = match supplier {
                Some(s) => {
                    let reference = SupplierRef {
                        number: s.number.clone(),
                        date: s.date,
                    };
                    (Some(s.gstin.as_str()), Some(reference))
                }
                None => (doc.gstin.as_deref(), decisions.supplier_ref(doc)),
            };
            if doc.is_claim && supplier.is_none() && parts.ordinary == parts.blocked {
                (parts.ordinary, parts.blocked) = Default::default();
            }
            Invoice {
                doc,
                gstin,
                reference,
                parts,
                late,
            }
        })
        .collect()
}

struct Rows<'s> {
    list: Vec<(&'s str, &'s Row)>,
    /// How many of them, from the first, are of the return's own months.
    own: usize,
    by_key: HashMap<Key, Vec<usize>>,
    used: BTreeSet<usize>,
}

impl<'s> Rows<'s> {
    /// The rows a return may use: those of its own months and the older ones,
    /// without the ones a filed return has taken.
    fn of(p: &Purchases<'s>) -> Self {
        let own = p
            .statements
            .iter()
            .filter_map(|m| Some((m.month.as_str(), m.statement.as_ref()?)))
            .flat_map(|(month, s)| s.rows.iter().map(move |r| (month, r)));
        let older = p.older.iter().map(|o| (o.month.as_str(), &o.row));
        let is_free = |(_, r): &(&str, &Row)| {
            let credit = r.kind == RowKind::CreditNote;
            !p.taken.contains(&key(&r.ctin, &r.number, r.date, credit))
        };
        let mut list: Vec<(&str, &Row)> = own.filter(is_free).collect();
        let own = list.len();
        list.extend(older.filter(is_free));
        let mut by_key: HashMap<Key, Vec<usize>> = HashMap::new();
        for (i, (_, r)) in list.iter().enumerate() {
            by_key
                .entry(key(
                    &r.ctin,
                    &r.number,
                    r.date,
                    r.kind == RowKind::CreditNote,
                ))
                .or_default()
                .push(i);
        }
        Rows {
            list,
            own,
            by_key,
            used: BTreeSet::new(),
        }
    }

    /// Whether more than one row has this key.
    fn is_ambiguous(&self, wanted: &Key) -> bool {
        self.by_key.get(wanted).is_some_and(|found| found.len() > 1)
    }

    /// The one unused row with this key. Two rows with one key are never
    /// chosen between.
    fn take(&mut self, wanted: &Key) -> Option<(&'s str, &'s Row)> {
        let [i] = self.by_key.get(wanted)?.as_slice() else {
            return None;
        };
        self.used.insert(*i).then(|| self.list[*i])
    }
}

/// How a document's tax compares with its row. The statement has two decimals,
/// so the books are rounded to them first.
fn difference(books: Heads, reverse_charge: bool, row: &Row) -> Option<String> {
    if !row.cess.is_zero() {
        return Some("The statement has cess, which the books do not keep.".into());
    }
    if row.reverse_charge != reverse_charge {
        return Some("Only one side is on reverse charge.".into());
    }
    let rounded = books.map(paise);
    (rounded != row.tax).then(|| {
        format!(
            "The books have {} of tax and the statement has {}.",
            format_money(&rounded.total()),
            format_money(&row.tax.total())
        )
    })
}

fn compared(doc: &Reported, kind: RowKind, books: Heads) -> Compared {
    Compared {
        outcome: Outcome::InBooksNotIn2b,
        header_id: Some(doc.header_id),
        book_number: Some(doc.number.clone()),
        gstin: doc.gstin.clone(),
        supplier: doc.party.clone(),
        reference: None,
        kind,
        books: Some(books),
        statement: None,
        month: None,
        claim_by: None,
        claimed: Heads::default(),
        reason: None,
    }
}

/// A purchase on its own supplier's invoice. A claim's party did not supply it,
/// and the name of who did is only on the statement.
fn bill_line(i: &Invoice<'_>) -> Compared {
    let mut line = compared(i.doc, RowKind::Invoice, i.parts.ordinary);
    line.reference = i.reference.clone();
    if i.doc.is_claim {
        line.gstin = i.gstin.map(str::to_string);
        line.supplier = String::new();
    }
    line
}

/// Compare the purchases of a period, and the bills that still wait, with the
/// statements, and work out the credit.
pub fn reconcile(input: &Purchases<'_>) -> Reconciled {
    let Purchases {
        own_gstin,
        period,
        documents,
        waiting: earlier,
        statements,
        taken,
        decisions,
        ..
    } = *input;
    let mut out = Reconciled::default();
    for m in statements {
        match &m.statement {
            None => {
                let message = format!("No GSTR-2B has been imported for {}.", m.month);
                out.exceptions.push(if decisions.claim_no_credit {
                    Exception::warning("gstr2b_missing", message).at(m.month.clone())
                } else {
                    Exception::blocking("gstr2b_missing", message).at(m.month.clone())
                });
            }
            Some(s) if !s.complete() => out.exceptions.push(
                Exception::warning(
                    "gstr2b_tables_not_read",
                    format!(
                        "These tables of the statement are not read here: {}. Check them on the \
                         portal.",
                        s.unsupported_tables.join(", ")
                    ),
                )
                .at(m.month.clone()),
            ),
            Some(_) => {}
        }
    }
    let attested = !decisions.claim_no_credit && decisions.is_attested();
    let mut rows = Rows::of(input);
    let bought: Vec<Invoice<'_>> = documents
        .iter()
        .map(|d| (d, false))
        .chain(earlier.iter().map(|d| (d, true)))
        .filter(|(d, _)| d.kind == DocKind::Bill)
        .flat_map(|(d, late)| invoices(d, late, decisions))
        .collect();
    let key_of = |i: &Invoice<'_>| -> Option<Key> {
        let gstin = i.gstin.filter(|g| *g != own_gstin)?;
        let r = i.reference.as_ref()?;
        Some(key(gstin, &r.number, r.date, false))
    };
    let mut copies: HashMap<Key, usize> = HashMap::new();
    for k in bought.iter().filter_map(key_of) {
        *copies.entry(k).or_default() += 1;
    }

    let mut waiting = false;
    for invoice_of in &bought {
        let Invoice {
            doc,
            gstin,
            reference,
            parts: p,
            late,
        } = invoice_of;
        let wanted = key_of(invoice_of);
        let about = |e: Exception| e.about(doc.header_id, &doc.number);
        if (p.ordinary + p.own).is_zero() {
            continue;
        }
        // The supplier's date decides the financial year, when it is known.
        let invoice = reference.as_ref().map_or(doc.date, |r| r.date);
        let last = claim_by(invoice);
        if !can_claim(&period, invoice) {
            // An earlier bill is named once, in the period its day falls in.
            if !*late || is_lost_in(&period, invoice) {
                out.exceptions.push(about(Exception::warning(
                    "credit_time_limit_passed",
                    format!(
                        "Its credit had to be taken by {last}, 30 November after the financial \
                         year of the invoice, so it is not claimed."
                    ),
                )));
                if !p.ordinary.is_zero() {
                    let mut line = bill_line(invoice_of);
                    line.outcome = Outcome::CreditTimeLimitPassed;
                    line.claim_by = Some(last);
                    // Its row is not one the books lack.
                    if let Some((month, row)) = wanted.as_ref().and_then(|k| rows.take(k)) {
                        line.statement = Some(row.tax);
                        line.month = Some(month.to_string());
                    }
                    out.rows.push(line);
                }
            }
            continue;
        }
        let mut near = is_near(&period, invoice).then(|| {
            about(Exception::warning(
                "credit_time_limit_near",
                format!(
                    "Its credit is not claimed yet. It can only be taken in a return furnished \
                     by {last}, or before the annual return if that comes first."
                ),
            ))
        });
        if !(p.unreviewed + p.own_unreviewed).is_zero() {
            out.exceptions.push(about(Exception::warning(
                "credit_unreviewed",
                "Whether some of this tax may be claimed is not settled, so it is not claimed.",
            )));
        }
        if !p.own.is_zero() {
            // Tax we paid ourselves needs no statement, only a person's word
            // that it was paid.
            if attested && decisions.claims_reverse_charge(&doc.header_id) {
                let claimed = p.own - p.own_unreviewed;
                if doc.treatment.as_deref() == Some("overseas") {
                    out.credit.import_of_services += claimed;
                } else {
                    out.credit.reverse_charge += claimed;
                }
                out.credit.blocked += p.own_blocked;
                if !claimed.is_zero() {
                    out.take(doc.header_id, claimed - p.own_blocked, last);
                }
            } else {
                out.exceptions.push(about(Exception::warning(
                    "reverse_charge_credit_not_claimed",
                    "The tax you pay on this purchase is owed, and its credit is not claimed \
                     until you say so in the review.",
                )));
                out.exceptions.extend(near.take());
            }
        }
        if p.ordinary.is_zero() {
            continue;
        }
        let mut line = bill_line(invoice_of);
        line.claim_by = Some(last);
        if *late {
            line.outcome = Outcome::WaitingForSupplier;
        }
        if reference.is_none() {
            out.exceptions.push(about(Exception::warning(
                "supplier_reference_missing",
                "This bill has no supplier invoice number, so it cannot be found in GSTR-2B and \
                 claims no credit.",
            )));
        }
        let twice = wanted
            .as_ref()
            .is_some_and(|k| copies.get(k).copied() > Some(1));
        if twice {
            line.reason = Some("Another purchase has the same supplier and number.".into());
            out.exceptions.push(about(Exception::warning(
                "duplicate_supplier_reference",
                "Two purchases, bills or expense claims, carry this supplier's number and date. \
                 Neither claims credit.",
            )));
        } else if *gstin == Some(own_gstin) {
            line.reason = Some("The supplier has your own GSTIN.".into());
        } else if wanted.as_ref().is_some_and(|k| taken.contains(k)) {
            line.reason = Some("An earlier return claimed this supplier invoice.".into());
            out.exceptions.push(about(Exception::warning(
                "credit_already_claimed",
                "A filed return has already taken the credit of this supplier invoice for \
                 another purchase, so it is not claimed again.",
            )));
        } else if wanted.as_ref().is_some_and(|k| rows.is_ambiguous(k)) {
            line.reason = Some("The statements list this supplier invoice twice.".into());
        } else if let Some((month, row)) = wanted.as_ref().and_then(|k| rows.take(k)) {
            line.statement = Some(row.tax);
            line.month = Some(month.to_string());
            line.kind = row.kind;
            if line.supplier.is_empty() {
                line.supplier = row.supplier.clone().unwrap_or_default();
            }
            line.reason = difference(p.ordinary, false, row);
            line.outcome = if line.reason.is_some() {
                Outcome::AmountMismatch
            } else if !row.available {
                line.reason = row.reason.clone();
                Outcome::ItcNotAvailable
            } else {
                Outcome::Matched
            };
            if line.outcome == Outcome::Matched {
                waiting |= !attested;
                if attested && decisions.is_excluded(&doc.header_id) {
                    line.reason = Some("You left it out of the claim.".into());
                } else if attested {
                    let gross = p.ordinary.smaller(&row.tax);
                    line.claimed = (gross - p.unreviewed).floored();
                    out.credit.other += line.claimed;
                    let blocked = p.blocked.smaller(&line.claimed);
                    out.credit.blocked += blocked;
                    if !line.claimed.is_zero() {
                        out.take(doc.header_id, line.claimed - blocked, last);
                    }
                }
            }
        }
        if line.claimed.is_zero() {
            out.exceptions.extend(near);
        }
        out.rows.push(line);
    }
    if waiting && !decisions.claim_no_credit {
        out.exceptions.push(Exception::warning(
            "credit_not_attested",
            "Matched purchases claim no credit until a person confirms the conditions for it.",
        ));
    }

    let unlinked = "It takes credit back on its own until it is linked to the other side.";
    for doc in documents.iter().filter(|d| d.kind == DocKind::DebitNote) {
        let p = parts(doc);
        out.credit.notes += p.own;
        if !p.own.is_zero() {
            out.count(doc.header_id, -p.own);
        }
        if p.ordinary.is_zero() {
            continue;
        }
        let mut line = compared(doc, RowKind::CreditNote, p.ordinary);
        let link: Option<&NoteLink> = decisions.note_links.get(&doc.header_id);
        let found = link.and_then(|l| {
            let taken = rows.take(&key(&l.ctin, &l.number, l.date, true));
            taken.map(|t| (l, t))
        });
        match found {
            Some((link, (month, row))) => {
                line.reference = Some(SupplierRef {
                    number: link.number.clone(),
                    date: link.date,
                });
                line.gstin = Some(link.ctin.clone());
                line.statement = Some(row.tax);
                line.month = Some(month.to_string());
                line.reason = difference(p.ordinary, false, row);
                line.outcome = if line.reason.is_some() {
                    Outcome::AmountMismatch
                } else {
                    Outcome::Matched
                };
                let back = if line.reason.is_some() {
                    p.ordinary.larger(&row.tax)
                } else {
                    row.tax
                };
                out.credit.notes += back;
                line.claimed = -back;
                out.count(doc.header_id, line.claimed);
            }
            None => {
                out.credit.notes += p.ordinary;
                line.claimed = -p.ordinary;
                out.count(doc.header_id, line.claimed);
                out.exceptions.push(
                    Exception::warning(
                        "credit_note_unlinked",
                        format!(
                            "This debit note is not linked to a supplier credit note. {unlinked}"
                        ),
                    )
                    .about(doc.header_id, &doc.number),
                );
            }
        }
        out.rows.push(line);
    }

    for (i, (month, row)) in rows.list.iter().enumerate() {
        // An older invoice was named in the return of its own month.
        let is_named = i >= rows.own && row.kind != RowKind::CreditNote;
        if is_named || rows.used.contains(&i) {
            continue;
        }
        let mut claimed = Heads::default();
        if row.kind == RowKind::CreditNote {
            out.credit.notes += row.tax;
            claimed = -row.tax;
            out.exceptions.push(
                Exception::warning(
                    "credit_note_unlinked",
                    format!(
                        "Supplier credit note {} is not linked to one of your debit notes. \
                         {unlinked}",
                        row.number
                    ),
                )
                .at(format!("{} {}", row.ctin, row.number)),
            );
        }
        out.rows.push(Compared {
            outcome: Outcome::In2bNotInBooks,
            header_id: None,
            book_number: None,
            gstin: Some(row.ctin.clone()),
            supplier: row.supplier.clone().unwrap_or_default(),
            reference: Some(SupplierRef {
                number: row.number.clone(),
                date: row.date,
            }),
            kind: row.kind,
            books: None,
            statement: Some(row.tax),
            month: Some((*month).to_string()),
            claim_by: (row.kind != RowKind::CreditNote).then(|| claim_by(row.date)),
            claimed,
            reason: row.reason.clone(),
        });
    }
    out
}

/// How many documents ended in each outcome.
pub fn counts(rows: &[Compared]) -> BTreeMap<Outcome, usize> {
    let mut out = BTreeMap::new();
    for r in rows {
        *out.entry(r.outcome).or_default() += 1;
    }
    out
}
