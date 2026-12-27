//! Income tax withheld on a bill when it issues (`india-tax-depth` requirement
//! 8).
//!
//! The section comes from the draft; everything else is worked out here from the
//! pinned withholding pack, the party's PAN and profile, and the year's own
//! documents, by the pure [`crate::tax::withholding::determine`]. The preview
//! and the issue run the same [`assess`], so a person sees the amount before
//! they post it.
//!
//! An issued bill that named a section always has a row, also when nothing was
//! withheld. An amount posts as a leg of its own, `DR` accounts payable and `CR`
//! the section's account, with no `tax` object (it is not GST), and settles that
//! part of the bill's open item. Voiding the bill mirrors the leg and gives the
//! amount back.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::effect_identity;
use crate::finance::commands::uow::Invocation;
use crate::finance::commands::CommandError;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::context::entity::get_entity_profile;
use crate::finance::context::AccountingDate;
use crate::finance::payables;
use crate::finance::settlements::withholding::{
    append_event, live_advances, plan_offset, standing_consumptions, Take,
};
use crate::finance::settlements::SettlementError;
use crate::render::format_money;
use crate::tax::withholding::party::{self, Registration};
use crate::tax::withholding::{
    determine, financial_year, find, Base, Determination, Direction, Event, Facts, Section,
    YearToDate,
};

use super::draft_tax::{HeaderTax, StoredWithholding};
use super::error::DocumentError;
use super::posting;
use super::rowutil as ru;
use super::types::*;

/// The most earlier or unassessed documents a preview names.
const LISTED_MAX: i64 = 50;

/// Whether an invoice's section collects, and any other event's deducts.
fn direction_of(event: Event) -> Direction {
    match event {
        Event::Invoice => Direction::Collect,
        Event::Bill | Event::VendorPayment | Event::CustomerReceipt => Direction::Deduct,
    }
}

/// Whether a draft of this kind may say anything about withholding.
fn withholds(kind: DocumentKind) -> bool {
    kind == DocumentKind::Bill
}

/// Refuse a draft whose withholding could not issue: another kind of document,
/// a workspace with no withholding registration, or a section that is not one
/// for bills on the draft's date (requirement 8.1).
pub async fn check_draft(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    kind: DocumentKind,
    tax: &HeaderTax,
) -> Result<(), DocumentError> {
    if let Some(section) = &tax.collection {
        if kind != DocumentKind::Invoice {
            return Err(DocumentError::forbidden("collection_on_invoices_only"));
        }
        let registration = party::registration(tx, entity_id)
            .await?
            .ok_or_else(|| DocumentError::forbidden("withholding_not_enabled"))?;
        let (date, _) = tax.tax_date(tx, entity_id).await?;
        section_for(&registration, section, Event::Invoice, &date)?;
    }
    let Some(stated) = &tax.withholding else {
        return Ok(());
    };
    if !withholds(kind) {
        return Err(DocumentError::forbidden("withholding_on_bills_only"));
    }
    if let StoredWithholding::Section { section, .. } = stated {
        let registration = party::registration(tx, entity_id)
            .await?
            .ok_or_else(|| DocumentError::forbidden("withholding_not_enabled"))?;
        let (date, _) = tax.tax_date(tx, entity_id).await?;
        section_for(&registration, section, Event::Bill, &date)?;
    }
    Ok(())
}

fn section_for<'r>(
    registration: &'r Registration,
    name: &str,
    event: Event,
    date: &str,
) -> Result<&'r Section, DocumentError> {
    find(&registration.pack, name, date)
        .filter(|s| s.direction == direction_of(event) && s.events.contains(&event))
        .ok_or_else(|| {
            DocumentError::forbidden(format!("withholding_section_not_in_force:{name}:{date}"))
        })
}

/// What is being withheld on: a bill, or an advance.
pub struct Subject<'a> {
    pub party_id: &'a Uuid,
    pub section: &'a str,
    pub event: Event,
    pub currency: &'a str,
    pub date: &'a AccountingDate,
    pub catch_up_base: Decimal,
    /// Hold the party's advances for the rest of a write.
    pub lock: bool,
}

/// The withholding of one bill or advance, with what it was worked out from.
pub struct Assessment {
    pub registration: Registration,
    pub account_number: String,
    pub financial_year: String,
    pub determination: Determination,
    /// Tax earlier advances already withheld for this bill's supply.
    pub offsets: Vec<Take>,
}

impl Assessment {
    fn offset(&self) -> Decimal {
        self.offsets.iter().map(|t| t.amount).sum()
    }

    /// What this document still has to withhold itself.
    fn own(&self) -> Decimal {
        self.determination.amount - self.offset()
    }
}

/// Income tax is owed in rupees on a rupee base; another currency would need a
/// rate nobody has stated.
pub async fn require_functional_currency(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    currency: &str,
) -> Result<(), DocumentError> {
    let profile = get_entity_profile(tx, *entity_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("entity_profile_missing"))?;
    if currency != profile.functional_currency.to_string() {
        return Err(DocumentError::forbidden("withholding_foreign_currency"));
    }
    Ok(())
}

/// Work out the withholding on `base` for one subject.
pub async fn assess_base(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    subject: &Subject<'_>,
    base: Decimal,
) -> Result<Assessment, DocumentError> {
    let on = subject.date.to_db_string();
    let section = subject.section;
    let registration = party::registration(tx, entity_id)
        .await?
        .ok_or_else(|| DocumentError::forbidden("withholding_not_enabled"))?;
    let rule = section_for(&registration, section, subject.event, &on)?;
    require_functional_currency(tx, entity_id, subject.currency).await?;
    let account_number = registration
        .account(&rule.account_role)
        .ok_or_else(|| DocumentError::dependency("withholding_account_missing"))?;
    let (year, from, to) = financial_year(subject.date.naive());
    let mut so_far = year_to_date(tx, entity_id, subject.party_id, section, &from, &to).await?;
    let advances = if subject.event == Event::Invoice {
        Vec::new()
    } else {
        live_advances(tx, entity_id, subject.party_id, section, subject.lock)
            .await
            .map_err(from_settlement)?
    };
    let advanced: Decimal = advances
        .iter()
        .filter(|a| a.accounting_date >= from && a.accounting_date <= to)
        .map(|a| a.base)
        .sum();
    // A bill is first of all for the supply its advances paid for, so that part
    // of the year is not counted twice.
    so_far.base += if subject.event == Event::Bill {
        (advanced - base).max(Decimal::ZERO)
    } else {
        advanced
    };
    let facts = party::party_facts(tx, entity_id, subject.party_id).await?;
    // Certificates are asked in the order they run out; the first with room
    // for the whole base wins.
    let mut held: Vec<_> = facts
        .certificates
        .iter()
        .filter(|c| c.section == section && c.valid_from <= on && on <= c.valid_to)
        .collect();
    held.sort_by(|a, b| (&a.valid_to, &a.number).cmp(&(&b.valid_to, &b.number)));
    let mut certificate = None;
    for c in held {
        let on_advances: Decimal = advances
            .iter()
            .filter(|a| a.certificate_number.as_deref() == Some(c.number.as_str()))
            .map(|a| a.base)
            .sum();
        let used = certificate_used(tx, entity_id, subject.party_id, section, &c.number).await?
            + on_advances;
        let limit: Decimal = c
            .amount_limit
            .parse()
            .map_err(|_| DocumentError::dependency("certificate_limit_decode"))?;
        if used + base + subject.catch_up_base <= limit {
            certificate = Some((c, used));
            break;
        }
    }
    let determination = determine(
        rule,
        &Facts {
            date: &on,
            pan: facts.pan.as_deref(),
            kind_override: facts.kind_override,
            certificate,
            base,
            catch_up_base: subject.catch_up_base,
            year: &so_far,
        },
    )
    .map_err(|r| DocumentError::forbidden(r.reason()))?;
    let offsets = if subject.event == Event::Bill {
        plan_offset(&advances, determination.amount)
    } else {
        Vec::new()
    };
    Ok(Assessment {
        account_number,
        financial_year: year,
        determination,
        offsets,
        registration,
    })
}

/// The base a section takes from a document's totals.
fn base_of(
    registration: &Registration,
    section: &str,
    date: &str,
    net_total: Decimal,
    gross_total: Decimal,
) -> Option<Decimal> {
    find(&registration.pack, section, date).map(|s| match s.base {
        Base::TaxableValue => net_total,
        Base::DocumentTotal => gross_total,
    })
}

/// Work out the withholding of a bill with these totals on `date`, or `None`
/// when it names no section.
async fn assess(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header: &DocumentHeader,
    net_total: Decimal,
    gross_total: Decimal,
    date: &AccountingDate,
    lock: bool,
) -> Result<Option<Assessment>, DocumentError> {
    let Some(StoredWithholding::Section {
        section,
        catch_up_base,
        ..
    }) = HeaderTax::from_detail(&header.detail).withholding
    else {
        return Ok(None);
    };
    if !withholds(header.kind) {
        return Ok(None);
    }
    let party_id = header
        .party_id
        .ok_or_else(|| DocumentError::forbidden("withholding_needs_a_party"))?;
    let registration = party::registration(tx, entity_id)
        .await?
        .ok_or_else(|| DocumentError::forbidden("withholding_not_enabled"))?;
    let on = date.to_db_string();
    section_for(&registration, &section, Event::Bill, &on)?;
    let base = base_of(&registration, &section, &on, net_total, gross_total)
        .ok_or_else(|| DocumentError::dependency("withholding_section_missing"))?;
    let assessed = assess_base(
        tx,
        entity_id,
        &Subject {
            party_id: &party_id,
            section: &section,
            event: Event::Bill,
            currency: &header.currency,
            date,
            catch_up_base: catch_up_base
                .parse()
                .map_err(|_| DocumentError::dependency("catch_up_base_decode"))?,
            lock,
        },
        base,
    )
    .await?;
    if assessed.determination.amount > gross_total {
        return Err(DocumentError::forbidden("withholding_exceeds_document"));
    }
    Ok(Some(assessed))
}

fn money(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, DocumentError> {
    ru::req_str(row, col)?
        .parse()
        .map_err(|_| DocumentError::dependency(format!("{col}_decode")))
}

/// The year's base for a party and section from issued documents: everything
/// that named the section, and the part nothing was withheld on that no later
/// bill took on. A voided document counts for nothing.
async fn year_to_date(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    section: &str,
    from: &str,
    to: &str,
) -> Result<YearToDate, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(w.base), 0)::text AS base, \
                    (COALESCE(SUM(w.base) FILTER (WHERE w.below_threshold), 0) \
                     - COALESCE(SUM(w.catch_up_base), 0))::text AS not_withheld \
             FROM commercial_document_withholdings w \
             JOIN commercial_headers_v2 h ON h.header_id = w.header_id \
             WHERE w.entity_id = $1::uuid AND w.party_id = $2::uuid AND w.section = $3 \
               AND w.accounting_date BETWEEN $4::date AND $5::date AND h.status = 'ISSUED'",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                section.into(),
                from.into(),
                to.into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("withholding_year"))?;
    Ok(YearToDate {
        base: money(&row, "base")?,
        // A bill voided after a later one caught up on it leaves less than was
        // taken on; nothing is open then.
        not_withheld: money(&row, "not_withheld")?.max(Decimal::ZERO),
    })
}

/// How much base a certificate has covered on documents that still stand.
async fn certificate_used(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    section: &str,
    number: &str,
) -> Result<Decimal, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(w.base + w.catch_up_base), 0)::text AS used \
             FROM commercial_document_withholdings w \
             JOIN commercial_headers_v2 h ON h.header_id = w.header_id \
             WHERE w.entity_id = $1::uuid AND w.party_id = $2::uuid AND w.section = $3 \
               AND w.certificate_number = $4 AND h.status = 'ISSUED'",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                section.into(),
                number.into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("certificate_used"))?;
    money(&row, "used")
}

/// Withhold on a bill that has just issued: its row, and for an amount the leg
/// and the settlement (requirement 8.4). The party's row is locked first, so
/// two bills of one supplier cannot both read the year without the other.
pub async fn on_bill_issued(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<(), DocumentError> {
    let entity_id = ctx.entity_id();
    let date = header
        .accounting_date
        .ok_or_else(|| DocumentError::dependency("withholding_date_missing"))?;
    if !matches!(
        HeaderTax::from_detail(&header.detail).withholding,
        Some(StoredWithholding::Section { .. })
    ) {
        return Ok(());
    }
    let party_id = header
        .party_id
        .ok_or_else(|| DocumentError::forbidden("withholding_needs_a_party"))?;
    lock_party(tx, &entity_id, &party_id).await?;
    let Some(assessed) = assess(
        tx,
        &entity_id,
        header,
        header.net_total,
        header.gross_total,
        &date,
        true,
    )
    .await?
    else {
        return Ok(());
    };
    let d = &assessed.determination;
    let own = assessed.own();
    let offset = assessed.offset();
    let number = header.document_number.clone().unwrap_or_default();
    let book_id = header
        .book_id
        .ok_or_else(|| DocumentError::dependency("withholding_book_missing"))?;
    let control =
        posting::control_account_number(tx, &book_id, DocumentSide::Payable, &header.currency)
            .await?;
    let (journal_id, settlement_id) = if own.is_zero() {
        (None, None)
    } else {
        let (journal_id, _) = posting::commit_journal(
            tx,
            inv,
            book_id,
            &date,
            &format!("TDS {} on {number}", d.section),
            vec![
                posting::journal_line(&control, &own, &Decimal::ZERO),
                posting::journal_line(&assessed.account_number, &Decimal::ZERO, &own),
            ],
            "withholding",
        )
        .await?;
        let settlement_id = payables::withholding::apply(
            tx,
            ctx,
            inv,
            &header.header_id,
            payables::withholding::Declared {
                source_ref: format!("withholding:{}", header.header_id),
                party_id,
                book_id,
                currency: &header.currency,
                amount: own,
                journal_id,
                accounting_date: date,
            },
        )
        .await
        .map_err(DocumentError::from)?;
        (Some(journal_id), Some(settlement_id))
    };
    // The tax its advances withheld is not withheld twice: it moves from the
    // advance to the bill (requirement 9.2).
    let offset_journal_id = if offset.is_zero() {
        None
    } else {
        let advance = posting::role_account_number(
            tx,
            &book_id,
            AccountRole::VendorAdvance,
            &header.currency,
        )
        .await?;
        let (journal_id, _) = posting::commit_journal(
            tx,
            inv,
            book_id,
            &date,
            &format!("TDS {} already withheld on advances, {number}", d.section),
            vec![
                posting::journal_line(&control, &offset, &Decimal::ZERO),
                posting::journal_line(&advance, &Decimal::ZERO, &offset),
            ],
            "withholding-advance",
        )
        .await?;
        for (i, take) in assessed.offsets.iter().enumerate() {
            let source =
                payables::rows::get_settlement_for_update(tx, &entity_id, &take.settlement_id)
                    .await
                    .map_err(DocumentError::from)?
                    .ok_or_else(|| DocumentError::dependency("advance_settlement_missing"))?;
            payables::withholding::settle(
                tx,
                ctx,
                inv,
                &source,
                &header.header_id,
                &take.amount,
                journal_id,
                &date,
                &format!("withholding-advance:{i}"),
            )
            .await
            .map_err(DocumentError::from)?;
        }
        Some(journal_id)
    };
    let withholding_id = insert_row(
        tx,
        inv,
        header,
        &party_id,
        &assessed,
        Direction::Deduct,
        &date,
        journal_id,
        settlement_id,
    )
    .await?;
    for take in &assessed.offsets {
        append_event(
            tx,
            &entity_id,
            &inv.command_id,
            &take.id,
            "CONSUMED",
            &take.amount,
            &take.base,
            Some(&withholding_id),
            None,
            offset_journal_id,
        )
        .await
        .map_err(from_settlement)?;
    }
    Ok(())
}

fn from_settlement(e: SettlementError) -> DocumentError {
    DocumentError::from(CommandError::from(e))
}

pub async fn lock_party(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<(), DocumentError> {
    tx.query_one(ru::stmt(
        "SELECT 1 AS present FROM parties \
         WHERE entity_id = $1::uuid AND party_id = $2::uuid FOR NO KEY UPDATE",
        vec![entity_id.to_string().into(), party_id.to_string().into()],
    ))
    .await
    .map_err(DocumentError::storage)?
    .ok_or_else(|| DocumentError::not_found("party", party_id))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_row(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    header: &DocumentHeader,
    party_id: &Uuid,
    assessed: &Assessment,
    direction: Direction,
    date: &AccountingDate,
    journal_id: Option<Uuid>,
    settlement_id: Option<Uuid>,
) -> Result<Uuid, DocumentError> {
    let d = &assessed.determination;
    let withholding_id = effect_identity(
        &inv.command_id,
        &format!("document-withholding:{}", header.header_id),
    );
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_withholdings \
         (withholding_id, entity_id, header_id, party_id, registration_id, pack_id, \
          pack_version, section, direction, accounting_date, financial_year, \
          deductee_kind, pan_status, certificate_number, rate, rate_source, base, \
          catch_up_base, amount, below_threshold, account_number, journal_id, \
          settlement_id, command_id, advance_offset) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, $8, $9, \
                 $10::date, $11, $12, $13, $14, $15, $16, $17::numeric, $18::numeric, \
                 $19::numeric, $20, $21, $22::uuid, $23::uuid, $24::uuid, $25::numeric)",
        vec![
            withholding_id.to_string().into(),
            header.entity_id.to_string().into(),
            header.header_id.to_string().into(),
            party_id.to_string().into(),
            assessed.registration.id.to_string().into(),
            assessed.registration.pack.pack_id.clone().into(),
            assessed.registration.pack.version.clone().into(),
            d.section.clone().into(),
            direction.as_str().into(),
            date.to_db_string().into(),
            assessed.financial_year.clone().into(),
            d.deductee_kind.map(|k| k.as_str()).into(),
            if d.has_pan { "VALID" } else { "MISSING" }.into(),
            d.certificate_number.clone().into(),
            d.rate.clone().into(),
            d.rate_source.as_str().into(),
            format_money(&d.base).into(),
            format_money(&d.catch_up_base).into(),
            format_money(&assessed.own()).into(),
            d.below_threshold.into(),
            assessed.account_number.clone().into(),
            journal_id.map(|v| v.to_string()).into(),
            settlement_id.map(|v| v.to_string()).into(),
            inv.command_id.to_string().into(),
            format_money(&assessed.offset()).into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(withholding_id)
}

/// Work out the income tax an invoice collects with these totals on `date`, or
/// `None` when it names no section (requirement 10.1).
pub(crate) async fn assess_collection(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header: &DocumentHeader,
    net_total: Decimal,
    gross_total: Decimal,
    date: &AccountingDate,
    lock: bool,
) -> Result<Option<Assessment>, DocumentError> {
    let Some(section) = HeaderTax::from_detail(&header.detail).collection else {
        return Ok(None);
    };
    if header.kind != DocumentKind::Invoice {
        return Ok(None);
    }
    let party_id = header
        .party_id
        .ok_or_else(|| DocumentError::forbidden("withholding_needs_a_party"))?;
    if lock {
        lock_party(tx, entity_id, &party_id).await?;
    }
    let registration = party::registration(tx, entity_id)
        .await?
        .ok_or_else(|| DocumentError::forbidden("withholding_not_enabled"))?;
    let on = date.to_db_string();
    section_for(&registration, &section, Event::Invoice, &on)?;
    let base = base_of(&registration, &section, &on, net_total, gross_total)
        .ok_or_else(|| DocumentError::dependency("withholding_section_missing"))?;
    assess_base(
        tx,
        entity_id,
        &Subject {
            party_id: &party_id,
            section: &section,
            event: Event::Invoice,
            currency: &header.currency,
            date,
            catch_up_base: Decimal::ZERO,
            lock: false,
        },
        base,
    )
    .await
    .map(Some)
}

/// Post what an invoice that has just issued collects: `DR` accounts
/// receivable, `CR` the section's payable, with no `tax` object. Its open item
/// and due schedule already hold the invoice and the collection together
/// (requirement 10.2).
pub(crate) async fn on_invoice_issued(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    header: &DocumentHeader,
    assessed: &Assessment,
) -> Result<(), DocumentError> {
    let d = &assessed.determination;
    let date = header
        .accounting_date
        .ok_or_else(|| DocumentError::dependency("withholding_date_missing"))?;
    let party_id = header
        .party_id
        .ok_or_else(|| DocumentError::forbidden("withholding_needs_a_party"))?;
    let journal_id = if d.amount.is_zero() {
        None
    } else {
        let book_id = header
            .book_id
            .ok_or_else(|| DocumentError::dependency("withholding_book_missing"))?;
        let control = posting::control_account_number(
            tx,
            &book_id,
            DocumentSide::Receivable,
            &header.currency,
        )
        .await?;
        let (journal_id, _) = posting::commit_journal(
            tx,
            inv,
            book_id,
            &date,
            &format!(
                "TCS {} on {}",
                d.section,
                header.document_number.clone().unwrap_or_default()
            ),
            vec![
                posting::journal_line(&control, &d.amount, &Decimal::ZERO),
                posting::journal_line(&assessed.account_number, &Decimal::ZERO, &d.amount),
            ],
            "collection",
        )
        .await?;
        Some(journal_id)
    };
    insert_row(
        tx,
        inv,
        header,
        &party_id,
        assessed,
        Direction::Collect,
        &date,
        journal_id,
        None,
    )
    .await?;
    Ok(())
}

/// What issuing the invoice draft on its tax date would collect, and what the
/// customer would owe. `null` when it names no section.
pub async fn preview_collection(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header: &DocumentHeader,
    net_total: Decimal,
    gross_total: Decimal,
) -> Result<Value, DocumentError> {
    let tax = HeaderTax::from_detail(&header.detail);
    let Some(section) = &tax.collection else {
        return Ok(Value::Null);
    };
    let date = AccountingDate::parse(&tax.tax_date(tx, entity_id).await?.0)
        .map_err(|_| DocumentError::dependency("tax_date_decode"))?;
    let assessed = match assess_collection(
        tx,
        entity_id,
        header,
        net_total,
        gross_total,
        &date,
        false,
    )
    .await
    {
        Ok(Some(assessed)) => assessed,
        Ok(None) => return Ok(Value::Null),
        Err(e) if e.code() == crate::finance::context::error::FORBIDDEN => {
            return Ok(json!({ "section": section, "problem": e.reason() }))
        }
        Err(e) => return Err(e),
    };
    let d = &assessed.determination;
    Ok(json!({
        "section": d.section,
        "rate": d.rate,
        "rate_source": d.rate_source,
        "has_pan": d.has_pan,
        "base": format_money(&d.base),
        "amount": format_money(&d.amount),
        "total_due": format_money(&(gross_total + d.amount)),
        "below_threshold": d.below_threshold,
        "approximate": assessed.registration.pack.approximate,
    }))
}

/// Undo the withholding of a document being voided (requirement 8.5): the
/// mirrored leg, and the settlement given back. The row stays; the document's
/// status takes it out of every total.
pub async fn on_voided(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
    accounting_date: &AccountingDate,
) -> Result<(), DocumentError> {
    let Some(row) = tx
        .query_one(ru::stmt(
            "SELECT withholding_id::text AS withholding_id, section, \
                    journal_id::text AS journal_id, settlement_id::text AS settlement_id \
             FROM commercial_document_withholdings \
             WHERE entity_id = $1::uuid AND header_id = $2::uuid",
            vec![
                header.entity_id.to_string().into(),
                header.header_id.to_string().into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?
    else {
        return Ok(());
    };
    let book_id = header
        .book_id
        .ok_or_else(|| DocumentError::dependency("withholding_book_missing"))?;
    release_advances(
        tx,
        ctx,
        inv,
        header,
        &ru::req_uuid(&row, "withholding_id")?,
        book_id,
        accounting_date,
    )
    .await?;
    let Some(journal_id) = ru::opt_uuid(&row, "journal_id")? else {
        return Ok(());
    };
    let mirror = posting::load_journal_mirror(tx, &journal_id).await?;
    if mirror.is_empty() {
        return Err(DocumentError::dependency(format!(
            "journal_lines_missing:{journal_id}"
        )));
    }
    let (void_journal_id, _) = posting::commit_journal(
        tx,
        inv,
        book_id,
        accounting_date,
        &format!(
            "Void of TDS {} on {}",
            ru::req_str(&row, "section")?,
            header.document_number.clone().unwrap_or_default()
        ),
        mirror,
        "void-withholding",
    )
    .await?;
    if let Some(settlement_id) = ru::opt_uuid(&row, "settlement_id")? {
        payables::withholding::release(
            tx,
            ctx,
            inv,
            &settlement_id,
            Some(&header.header_id),
            void_journal_id,
            accounting_date,
            true,
        )
        .await
        .map_err(DocumentError::from)?;
    }
    Ok(())
}

/// Give back to its advances the tax a voided bill used of them: each source is
/// open again for the next bill.
async fn release_advances(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
    withholding_id: &Uuid,
    book_id: Uuid,
    accounting_date: &AccountingDate,
) -> Result<(), DocumentError> {
    let used = standing_consumptions(tx, withholding_id)
        .await
        .map_err(from_settlement)?;
    let Some(first) = used.first() else {
        return Ok(());
    };
    // One journal moved them all.
    let journal_id = first
        .journal_id
        .ok_or_else(|| DocumentError::dependency("advance_journal_missing"))?;
    let mirror = posting::load_journal_mirror(tx, &journal_id).await?;
    let (void_journal_id, _) = posting::commit_journal(
        tx,
        inv,
        book_id,
        accounting_date,
        &format!(
            "Void of TDS on advances, {}",
            header.document_number.clone().unwrap_or_default()
        ),
        mirror,
        "void-withholding-advance",
    )
    .await?;
    for c in &used {
        payables::withholding::release(
            tx,
            ctx,
            inv,
            &c.settlement_id,
            Some(&header.header_id),
            void_journal_id,
            accounting_date,
            false,
        )
        .await
        .map_err(DocumentError::from)?;
        append_event(
            tx,
            &header.entity_id,
            &inv.command_id,
            &c.payment_withholding_id,
            "RELEASED",
            &c.amount,
            &c.base,
            Some(withholding_id),
            Some(&c.event_id),
            Some(void_journal_id),
        )
        .await
        .map_err(from_settlement)?;
    }
    Ok(())
}

// ----------------------------------------------------------------------
// Reads
// ----------------------------------------------------------------------

/// The party's issued bills of the year that named no section, newest first:
/// the ones nobody assessed. A bill whose draft says that none applies, with a
/// reason, was assessed.
async fn not_assessed(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    from: &str,
    to: &str,
) -> Result<Vec<Value>, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT h.header_id::text AS header_id, h.document_number, \
                    h.accounting_date::text AS accounting_date, h.net_total::text AS net_total, \
                    h.currency \
             FROM commercial_headers_v2 h \
             WHERE h.entity_id = $1::uuid AND h.party_id = $2::uuid \
               AND h.document_kind = 'BILL' AND h.status = 'ISSUED' \
               AND h.accounting_date BETWEEN $3::date AND $4::date \
               AND h.detail->'tax'->'withholding' IS NULL \
             ORDER BY h.accounting_date DESC, h.header_id LIMIT $5",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                from.into(),
                to.into(),
                LISTED_MAX.into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "header_id": ru::req_str(r, "header_id")?,
                "document_number": ru::opt_str(r, "document_number")?,
                "accounting_date": ru::opt_str(r, "accounting_date")?,
                "net_total": format_money(&money(r, "net_total")?),
                "currency": ru::req_str(r, "currency")?,
            }))
        })
        .collect()
}

/// The year's documents under a section that nothing was withheld on.
async fn not_withheld_documents(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    section: &str,
    from: &str,
    to: &str,
) -> Result<Vec<Value>, DocumentError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT h.header_id::text AS header_id, h.document_number, \
                    w.accounting_date::text AS accounting_date, w.base::text AS base \
             FROM commercial_document_withholdings w \
             JOIN commercial_headers_v2 h ON h.header_id = w.header_id \
             WHERE w.entity_id = $1::uuid AND w.party_id = $2::uuid AND w.section = $3 \
               AND w.accounting_date BETWEEN $4::date AND $5::date \
               AND w.below_threshold AND h.status = 'ISSUED' \
             ORDER BY w.accounting_date, h.header_id LIMIT $6",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                section.into(),
                from.into(),
                to.into(),
                LISTED_MAX.into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "header_id": ru::req_str(r, "header_id")?,
                "document_number": ru::opt_str(r, "document_number")?,
                "accounting_date": ru::req_str(r, "accounting_date")?,
                "base": format_money(&money(r, "base")?),
            }))
        })
        .collect()
}

/// What issuing the draft on its tax date would withhold, for the person
/// reviewing it (requirements 8.2 and 8.3). `null` for a document that says
/// nothing about withholding. A draft that could not issue says why.
pub async fn preview(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header: &DocumentHeader,
    net_total: Decimal,
    gross_total: Decimal,
) -> Result<Value, DocumentError> {
    let tax = HeaderTax::from_detail(&header.detail);
    let section = match &tax.withholding {
        None => return Ok(Value::Null),
        Some(StoredWithholding::None { reason, .. }) => {
            return Ok(json!({ "section": null, "none_reason": reason }))
        }
        Some(StoredWithholding::Section { section, .. }) => section.clone(),
    };
    let date = AccountingDate::parse(&tax.tax_date(tx, entity_id).await?.0)
        .map_err(|_| DocumentError::dependency("tax_date_decode"))?;
    let assessed = match assess(tx, entity_id, header, net_total, gross_total, &date, false).await {
        Ok(Some(assessed)) => assessed,
        Ok(None) => return Ok(Value::Null),
        Err(e) if e.code() == crate::finance::context::error::FORBIDDEN => {
            return Ok(json!({ "section": section, "problem": e.reason() }))
        }
        Err(e) => return Err(e),
    };
    let d = &assessed.determination;
    let (_, from, to) = financial_year(date.naive());
    let (earlier, unassessed) = match header.party_id {
        Some(party_id) => (
            if d.catch_up_suggestion.is_some() {
                not_withheld_documents(tx, entity_id, &party_id, &section, &from, &to).await?
            } else {
                Vec::new()
            },
            not_assessed(tx, entity_id, &party_id, &from, &to).await?,
        ),
        None => (Vec::new(), Vec::new()),
    };
    Ok(json!({
        "section": d.section,
        "rate": d.rate,
        "rate_source": d.rate_source,
        "certificate_number": d.certificate_number,
        "deductee_kind": d.deductee_kind,
        "has_pan": d.has_pan,
        "base": format_money(&d.base),
        "catch_up_base": format_money(&d.catch_up_base),
        "advance_offset": format_money(&assessed.offset()),
        "amount": format_money(&assessed.own()),
        "net_payable": format_money(&(gross_total - d.amount)),
        "below_threshold": d.below_threshold,
        "catch_up_suggestion": d.catch_up_suggestion.as_ref().map(format_money),
        "not_withheld_documents": earlier,
        "not_assessed": unassessed,
        "approximate": assessed.registration.pack.approximate,
    }))
}

/// The year to date of a party and section (requirement 7.6): the base, what
/// was withheld on bills and on advances, and the bills nobody assessed. The
/// base of an advance counts until a bill uses it.
pub async fn year_read(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    section: &str,
    financial_year: &str,
) -> Result<Value, DocumentError> {
    let (from, to) = crate::tax::withholding::financial_year_window(financial_year)
        .ok_or_else(|| DocumentError::forbidden("financial_year_invalid"))?;
    let so_far = year_to_date(tx, entity_id, party_id, section, &from, &to).await?;
    let advanced: Decimal = live_advances(tx, entity_id, party_id, section, false)
        .await
        .map_err(from_settlement)?
        .iter()
        .filter(|a| a.accounting_date >= from && a.accounting_date <= to)
        .map(|a| a.base)
        .sum();
    let on_advances = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(w.amount), 0)::text AS withheld FROM payment_withholdings w \
             WHERE w.entity_id = $1::uuid AND w.party_id = $2::uuid AND w.section = $3 \
               AND w.direction = 'DEDUCT' AND w.accounting_date BETWEEN $4::date AND $5::date \
               AND NOT EXISTS (SELECT 1 FROM payment_withholding_events r \
                               WHERE r.payment_withholding_id = w.payment_withholding_id \
                                 AND r.kind = 'REVERSED')",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                section.into(),
                from.clone().into(),
                to.clone().into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("withholding_year"))?;
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE(SUM(w.amount), 0)::text AS withheld, COUNT(*)::text AS documents \
             FROM commercial_document_withholdings w \
             JOIN commercial_headers_v2 h ON h.header_id = w.header_id \
             WHERE w.entity_id = $1::uuid AND w.party_id = $2::uuid AND w.section = $3 \
               AND w.accounting_date BETWEEN $4::date AND $5::date AND h.status = 'ISSUED'",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                section.into(),
                from.clone().into(),
                to.clone().into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency("withholding_year"))?;
    Ok(json!({
        "party_id": party_id.to_string(),
        "section": section,
        "financial_year": financial_year,
        "from": from,
        "to": to,
        "documents": ru::req_i64(&row, "documents")?,
        "base": format_money(&(so_far.base + advanced)),
        "advance_base": format_money(&advanced),
        "not_withheld_base": format_money(&so_far.not_withheld),
        "withheld": format_money(
            &(money(&row, "withheld")? + money(&on_advances, "withheld")?),
        ),
        "not_assessed": not_assessed(tx, entity_id, party_id, &from, &to).await?,
    }))
}

/// The frozen withholding of an issued document, or `null`.
pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Value, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT json_build_object( \
                 'withholding_id', withholding_id, 'section', section, \
                 'direction', direction, 'financial_year', financial_year, \
                 'deductee_kind', deductee_kind, 'pan_status', pan_status, \
                 'certificate_number', certificate_number, 'rate', rate, \
                 'rate_source', rate_source, 'base', base::text, \
                 'catch_up_base', catch_up_base::text, \
                 'advance_offset', advance_offset::text, 'amount', amount::text, \
                 'below_threshold', below_threshold, 'account_number', account_number, \
                 'journal_id', journal_id, 'pack_version', pack_version)::text AS row \
             FROM commercial_document_withholdings \
             WHERE entity_id = $1::uuid AND header_id = $2::uuid",
            vec![entity_id.to_string().into(), header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    Ok(match row {
        Some(row) => ru::opt_json(&row, "row")?.unwrap_or(Value::Null),
        None => Value::Null,
    })
}
