//! Purchases against GSTR-2B (`india-gst-returns` requirements 3.4 to 3.6).
//!
//! A bill is known to a statement by its supplier's GSTIN and the supplier's
//! own number and date, never by the number our books gave it. A document
//! matches at most one row and a row at most one document. A match alone
//! claims nothing: credit also needs the portal to call it available, an
//! ordinary charge, and a person's attestation that does not leave it out. Every
//! doubt is settled towards less credit.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::books::SupplierRef;
use super::classify::Reported;
use super::gstr2b::{Row, RowKind, Statement};
use super::review::{Decisions, NoteLink};
use super::values::{paise, DocKind, Exception, Heads};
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
    /// The net credit each document adds or takes back.
    pub by_document: BTreeMap<Uuid, Heads>,
    pub exceptions: Vec<Exception>,
}

impl Reconciled {
    fn count(&mut self, header_id: Uuid, net: Heads) {
        if !net.is_zero() {
            *self.by_document.entry(header_id).or_default() += net;
        }
    }
}

/// What identifies a supplier's document on both sides.
type Key = (String, String, NaiveDate, bool);

fn key(gstin: &str, number: &str, date: NaiveDate, credit: bool) -> Key {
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
    let mut p = Parts::default();
    for r in doc.records.iter().map(|x| &x.record) {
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

struct Rows<'s> {
    list: Vec<(&'s str, &'s Row)>,
    by_key: HashMap<Key, Vec<usize>>,
    used: BTreeSet<usize>,
}

impl<'s> Rows<'s> {
    fn of(statements: &'s [MonthStatement]) -> Self {
        let list: Vec<(&str, &Row)> = statements
            .iter()
            .filter_map(|m| Some((m.month.as_str(), m.statement.as_ref()?)))
            .flat_map(|(month, s)| s.rows.iter().map(move |r| (month, r)))
            .collect();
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
            by_key,
            used: BTreeSet::new(),
        }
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
        claimed: Heads::default(),
        reason: None,
    }
}

/// Compare the purchases of a period with its statements and work out the
/// credit. `own_gstin` is the registration's.
pub fn reconcile(
    own_gstin: &str,
    documents: &[Reported],
    statements: &[MonthStatement],
    decisions: &Decisions,
) -> Reconciled {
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
    let mut rows = Rows::of(statements);
    let bills: Vec<(&Reported, Option<SupplierRef>)> = documents
        .iter()
        .filter(|d| d.kind == DocKind::Bill)
        .map(|d| (d, decisions.supplier_ref(d)))
        .collect();
    let key_of = |d: &Reported, r: &Option<SupplierRef>| -> Option<Key> {
        let gstin = d.gstin.as_deref().filter(|g| *g != own_gstin)?;
        let r = r.as_ref()?;
        Some(key(gstin, &r.number, r.date, false))
    };
    let mut copies: HashMap<Key, usize> = HashMap::new();
    for k in bills.iter().filter_map(|(d, r)| key_of(d, r)) {
        *copies.entry(k).or_default() += 1;
    }

    let mut waiting = false;
    for (doc, reference) in &bills {
        let p = parts(doc);
        let about = |e: Exception| e.about(doc.header_id, &doc.number);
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
                out.count(doc.header_id, claimed - p.own_blocked);
            } else {
                out.exceptions.push(about(Exception::warning(
                    "reverse_charge_credit_not_claimed",
                    "The tax you pay on this purchase is owed, and its credit is not claimed \
                     until you say so in the review.",
                )));
            }
        }
        if p.ordinary.is_zero() {
            continue;
        }
        let mut line = compared(doc, RowKind::Invoice, p.ordinary);
        line.reference = reference.clone();
        if reference.is_none() {
            out.exceptions.push(about(Exception::warning(
                "supplier_reference_missing",
                "This bill has no supplier invoice number, so it cannot be found in GSTR-2B and \
                 claims no credit.",
            )));
        }
        let wanted = key_of(doc, reference);
        let twice = wanted
            .as_ref()
            .is_some_and(|k| copies.get(k).copied() > Some(1));
        if twice {
            line.reason = Some("Another bill has the same supplier and number.".into());
            out.exceptions.push(about(Exception::warning(
                "duplicate_supplier_reference",
                "Two bills carry this supplier's number and date. Neither claims credit.",
            )));
        } else if doc.gstin.as_deref() == Some(own_gstin) {
            line.reason = Some("The supplier has your own GSTIN.".into());
        } else if let Some((month, row)) = wanted.as_ref().and_then(|k| rows.take(k)) {
            line.statement = Some(row.tax);
            line.month = Some(month.to_string());
            line.kind = row.kind;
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
                if attested && !decisions.is_excluded(&doc.header_id) {
                    let gross = p.ordinary.smaller(&row.tax);
                    line.claimed = (gross - p.unreviewed).floored();
                    out.credit.other += line.claimed;
                    let blocked = p.blocked.smaller(&line.claimed);
                    out.credit.blocked += blocked;
                    out.count(doc.header_id, line.claimed - blocked);
                }
            }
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
        out.count(doc.header_id, -p.own);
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
        if rows.used.contains(&i) {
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
