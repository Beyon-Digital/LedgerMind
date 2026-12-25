//! The proof that a return agrees with the ledger (`india-gst-returns`
//! requirement 4.4).
//!
//! Every tax line of the period's journals is read with its sign: output tax is
//! credit less debit and input tax is debit less credit, so notes and voids
//! subtract. Each document in the return must equal its own issue journal, and
//! the period's ledger must equal the return plus named items that say why a
//! document's tax is in one and not in the other.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::books::Doc;
use super::classify::Classified;
use super::values::{DocKind, Exception, Head, Heads};
use super::{col, stmt, uuid_of, Registration, ReturnForm, TaxPeriod};
use crate::accounting::canonical::{self, LaneScope};
use crate::finance::commands::CommandError;
use crate::render::format_money;

/// One posted tax line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaxLine {
    pub journal_id: Uuid,
    pub ordinal: i32,
    pub date: NaiveDate,
    pub component: String,
    /// Output tax, as opposed to input tax.
    pub output: bool,
    /// Signed as its direction reads it.
    pub amount: Decimal,
    /// The document whose issue or void posted it, if any did.
    pub document: Option<TaxLineDocument>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaxLineDocument {
    pub header_id: Uuid,
    pub kind: DocKind,
    pub number: String,
    pub void: bool,
}

/// The two sides of the ledger a return can touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Side {
    Output,
    Input,
}

/// Why a document's tax is in the ledger of the period and not in its return,
/// or the other way round.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Reason {
    /// Its journal is dated in another period.
    JournalInAnotherPeriod,
    /// It is reported in another period's return.
    DocumentInAnotherPeriod,
    /// It was cancelled.
    VoidedDocument,
    /// An exception keeps it out of the return.
    DocumentLeftOut,
    /// Input tax posted by something other than a bill. It is never claimed.
    OutsideDocuments,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Item {
    pub side: Side,
    pub reason: Reason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub amount: Heads,
}

/// One side: the ledger equals what is reported plus the named items.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SideTotal {
    pub side: Side,
    pub ledger: Heads,
    pub reported: Heads,
    pub named_items: Heads,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct TieOut {
    pub holds: bool,
    pub sides: Vec<SideTotal>,
    pub items: Vec<Item>,
}

/// What a document in the return should have posted, per side.
fn expected(doc: &super::classify::Reported) -> BTreeMap<Side, Heads> {
    let sign = doc.kind.sign();
    let mut out: BTreeMap<Side, Heads> = BTreeMap::new();
    for p in &doc.records {
        let tax = p.record.tax.map(|v| v * sign);
        if doc.kind.is_outward() {
            *out.entry(Side::Output).or_default() += tax;
        } else {
            *out.entry(Side::Input).or_default() += tax;
            // The recipient owes this tax as well as claiming it.
            if p.record.reverse_charge {
                *out.entry(Side::Output).or_default() += tax;
            }
        }
    }
    out
}

fn sum(lines: &[&TaxLine], problems: &mut Vec<Exception>) -> Heads {
    let mut total = Heads::default();
    for l in lines {
        match Head::of_component(&l.component) {
            Some(head) => total.set(head, total.get(head) + l.amount),
            None if l.amount.is_zero() => {}
            None => problems.push(Exception::blocking(
                "ledger_tieout",
                format!(
                    "The ledger has {} of {}, which is not IGST, CGST or SGST.",
                    format_money(&l.amount),
                    l.component
                ),
            )),
        }
    }
    total
}

/// Compare a return with the ledger. `lines` is every tax line dated in the
/// period and every tax line of the return's own documents, once each; `None`
/// when the workspace does not keep its books on the current ledger.
pub fn compare(
    form: ReturnForm,
    period: &TaxPeriod,
    docs: &[Doc],
    found: &Classified,
    lines: Option<&[TaxLine]>,
) -> (TieOut, Vec<Exception>) {
    let mut problems = Vec::new();
    let Some(lines) = lines else {
        problems.push(Exception::blocking(
            "ledger_tieout",
            "This workspace's ledger cannot be compared with the return yet.",
        ));
        return (TieOut::default(), problems);
    };
    let sides: &[Side] = match form {
        ReturnForm::Gstr1 => &[Side::Output],
        ReturnForm::Gstr3b => &[Side::Output, Side::Input],
    };
    // A GSTR-1 holds sales only: what a purchase makes us owe is not in it.
    let relevant = |l: &TaxLine| {
        form == ReturnForm::Gstr3b
            || (l.output && l.document.as_ref().is_none_or(|d| d.kind.is_outward()))
    };
    let mut by_document: BTreeMap<(Uuid, Side), Vec<&TaxLine>> = BTreeMap::new();
    let mut outside: BTreeMap<Side, Vec<&TaxLine>> = BTreeMap::new();
    for l in lines.iter().filter(|l| relevant(l)) {
        let side = if l.output { Side::Output } else { Side::Input };
        match &l.document {
            Some(d) => by_document.entry((d.header_id, side)).or_default().push(l),
            None => outside.entry(side).or_default().push(l),
        }
    }
    let reported: HashMap<Uuid, &super::classify::Reported> =
        found.documents.iter().map(|d| (d.header_id, d)).collect();
    let known: HashMap<Uuid, &Doc> = docs.iter().map(|d| (d.header_id, d)).collect();
    let mut named: BTreeSet<(Uuid, Side)> = by_document.keys().copied().collect();
    for d in &found.documents {
        named.extend(sides.iter().map(|s| (d.header_id, *s)));
    }

    let mut out = TieOut {
        holds: true,
        ..TieOut::default()
    };
    let mut totals: BTreeMap<Side, (Heads, Heads, Heads)> = BTreeMap::new();
    for (header_id, side) in named {
        let empty = Vec::new();
        let posted = by_document.get(&(header_id, side)).unwrap_or(&empty);
        let entry = reported.get(&header_id).copied();
        let want = entry
            .and_then(|d| expected(d).get(&side).copied())
            .unwrap_or_default();
        let number = entry
            .map(|d| d.number.clone())
            .or_else(|| {
                posted
                    .iter()
                    .find_map(|l| l.document.as_ref().map(|d| d.number.clone()))
            })
            .unwrap_or_default();
        let issue: Vec<&TaxLine> = posted
            .iter()
            .copied()
            .filter(|l| l.document.as_ref().is_some_and(|d| !d.void))
            .collect();
        let issued = sum(&issue, &mut problems);
        if entry.is_some() && issued != want {
            problems.push(
                Exception::blocking(
                    "ledger_tieout",
                    format!(
                        "The return has {} of tax for this document and its journal has {}.",
                        format_money(&want.total()),
                        format_money(&issued.total())
                    ),
                )
                .about(header_id, &number),
            );
        }
        let in_period: Vec<&TaxLine> = posted
            .iter()
            .copied()
            .filter(|l| period.contains(l.date))
            .collect();
        let ledger = sum(&in_period, &mut Vec::new());
        let total = totals.entry(side).or_default();
        total.0 += ledger;
        total.1 += want;
        // A document of this return that was cancelled after it was filed: the
        // return stays as it is, and the cancellation is named here.
        let undone = if entry.is_some() {
            let voids: Vec<&TaxLine> = in_period
                .iter()
                .copied()
                .filter(|l| l.document.as_ref().is_some_and(|d| d.void))
                .collect();
            sum(&voids, &mut Vec::new())
        } else {
            Heads::default()
        };
        if !undone.is_zero() {
            total.2 += undone;
            out.items.push(Item {
                side,
                reason: Reason::VoidedDocument,
                header_id: Some(header_id),
                reference: Some(number.clone()),
                amount: undone,
            });
        }
        let difference = ledger - undone - want;
        if difference.is_zero() {
            continue;
        }
        let reason = match (entry, known.get(&header_id)) {
            // Explained only when the journal itself agrees with the return.
            (Some(_), _) if issued == want && issue.iter().all(|l| !period.contains(l.date)) => {
                Some(Reason::JournalInAnotherPeriod)
            }
            (Some(_), _) => None,
            (None, Some(d)) if d.void => Some(Reason::VoidedDocument),
            (None, Some(_)) => Some(Reason::DocumentLeftOut),
            (None, None)
                if in_period
                    .iter()
                    .any(|l| l.document.as_ref().is_some_and(|d| d.void)) =>
            {
                Some(Reason::VoidedDocument)
            }
            (None, None) => Some(Reason::DocumentInAnotherPeriod),
        };
        if let Some(reason) = reason {
            total.2 += difference;
            out.items.push(Item {
                side,
                reason,
                header_id: Some(header_id),
                reference: Some(number),
                amount: difference,
            });
        }
    }
    for (side, posted) in outside {
        let amount = sum(&posted, &mut problems);
        let total = totals.entry(side).or_default();
        total.0 += amount;
        let journals: BTreeSet<Uuid> = posted.iter().map(|l| l.journal_id).collect();
        let what = match journals.len() {
            1 => "a journal entry that is not an invoice, bill or note".to_string(),
            n => format!("{n} journal entries that are not invoices, bills or notes"),
        };
        let message = format!(
            "{} of tax was posted in this period by {what}.",
            format_money(&amount.total())
        );
        if side == Side::Input {
            // It claims nothing, so it can only be missing credit.
            total.2 += amount;
            out.items.push(Item {
                side,
                reason: Reason::OutsideDocuments,
                header_id: None,
                reference: None,
                amount,
            });
            problems.push(Exception::warning("ledger_tieout", message));
        } else {
            problems.push(Exception::blocking("ledger_tieout", message));
        }
    }
    for side in sides {
        let (ledger, reported, named_items) = totals.get(side).copied().unwrap_or_default();
        out.holds &= ledger == reported + named_items;
        out.sides.push(SideTotal {
            side: *side,
            ledger,
            reported,
            named_items,
        });
    }
    out.holds &= !problems.iter().any(Exception::is_blocking);
    if !out.holds && !problems.iter().any(Exception::is_blocking) {
        problems.push(Exception::blocking(
            "ledger_tieout",
            "The return and the ledger differ and nothing explains it.",
        ));
    }
    (out, problems)
}

// ----------------------------------------------------------------------
// Loading
// ----------------------------------------------------------------------

/// The registration's tax lines dated in the period, and those of `docs`
/// whatever their date. A line that names no registration belongs to each: it
/// has to be explained somewhere.
pub async fn load(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    own: &Registration,
    period: &TaxPeriod,
    docs: &[Doc],
) -> Result<Option<Vec<TaxLine>>, CommandError> {
    let lane = canonical::scope(tx).await.map_err(CommandError::storage)?;
    if matches!(lane, LaneScope::Legacy) {
        return Ok(None);
    }
    let mut journals: HashMap<Uuid, TaxLineDocument> = HashMap::new();
    for d in docs {
        for (journal, void) in [(d.journal_id, false), (d.void_journal_id, true)] {
            if let Some(journal) = journal {
                journals.insert(
                    journal,
                    TaxLineDocument {
                        header_id: d.header_id,
                        kind: d.kind,
                        number: d.number.clone(),
                        void,
                    },
                );
            }
        }
    }
    let ids: Vec<String> = journals.keys().map(Uuid::to_string).collect();
    let rows = tx
        .query_all(stmt(
            "SELECT s.journal_id::text AS journal_id, s.ordinal, s.accounting_date, \
                    s.functional_debit::text AS debit, s.functional_credit::text AS credit, \
                    COALESCE(s.tax_snapshot->>'component', '') AS component, \
                    s.tax_snapshot->>'direction' AS direction \
             FROM book_journal_lines s \
             WHERE s.book_id = $1::uuid AND s.tax_snapshot IS NOT NULL \
               AND (s.accounting_date BETWEEN $2 AND $3 \
                    OR s.journal_id = ANY($4::text[]::uuid[])) \
               AND s.tax_snapshot->>'direction' IN ('OUTPUT', 'INPUT') \
               AND (s.tax_snapshot->>'registration_id' = $5 \
                    OR (NULLIF(s.tax_snapshot->>'registration_id', '') IS NULL \
                        AND COALESCE(NULLIF(s.tax_snapshot->>'jurisdiction', ''), 'IN') = 'IN')) \
             ORDER BY s.journal_id, s.ordinal",
            vec![
                lane.canonical_book().to_string().into(),
                period.start().into(),
                period.end().into(),
                ids.into(),
                own.id.to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    let mut lines = Vec::with_capacity(rows.len());
    let mut unknown = BTreeSet::new();
    for row in &rows {
        let journal_id = uuid_of(&col::<String>(row, "journal_id")?, "journal_id")?;
        let money = |name: &str| -> Result<Decimal, CommandError> {
            Decimal::from_str(&col::<String>(row, name)?)
                .map_err(|_| CommandError::dependency(format!("{name}_decode")))
        };
        let output = col::<String>(row, "direction")? == "OUTPUT";
        let net = money("credit")? - money("debit")?;
        let document = journals.get(&journal_id).cloned();
        if document.is_none() {
            unknown.insert(journal_id.to_string());
        }
        lines.push(TaxLine {
            journal_id,
            ordinal: col(row, "ordinal")?,
            date: col(row, "accounting_date")?,
            component: col(row, "component")?,
            output,
            amount: if output { net } else { -net },
            document,
        });
    }
    if !unknown.is_empty() {
        let theirs = documents_of(tx, entity_id, unknown.into_iter().collect()).await?;
        for l in lines.iter_mut().filter(|l| l.document.is_none()) {
            l.document = theirs.get(&l.journal_id).cloned();
        }
    }
    Ok(Some(lines))
}

/// The documents that posted journals which are not in the period's own list.
async fn documents_of(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    journals: Vec<String>,
) -> Result<HashMap<Uuid, TaxLineDocument>, CommandError> {
    let mut out = HashMap::new();
    for row in tx
        .query_all(stmt(
            "SELECT header_id::text AS header_id, document_kind, document_number, \
                    journal_id::text AS journal_id, void_journal_id::text AS void_journal_id \
             FROM commercial_headers_v2 \
             WHERE entity_id = $1::uuid \
               AND (journal_id = ANY($2::text[]::uuid[]) \
                    OR void_journal_id = ANY($2::text[]::uuid[]))",
            vec![entity_id.to_string().into(), journals.into()],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let Some(kind) = DocKind::parse(&col::<String>(&row, "document_kind")?) else {
            continue;
        };
        let header_id = uuid_of(&col::<String>(&row, "header_id")?, "header_id")?;
        let number = col::<Option<String>>(&row, "document_number")?.unwrap_or_default();
        for (name, void) in [("journal_id", false), ("void_journal_id", true)] {
            if let Some(journal) = col::<Option<String>>(&row, name)? {
                out.insert(
                    uuid_of(&journal, name)?,
                    TaxLineDocument {
                        header_id,
                        kind,
                        number: number.clone(),
                        void,
                    },
                );
            }
        }
    }
    Ok(out)
}
