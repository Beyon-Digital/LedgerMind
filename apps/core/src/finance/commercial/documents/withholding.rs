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
use crate::finance::context::entity::get_entity_profile;
use crate::finance::context::AccountingDate;
use crate::finance::payables;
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
        section_for(&registration, section, &tax.tax_date().0)?;
    }
    Ok(())
}

fn section_for<'r>(
    registration: &'r Registration,
    name: &str,
    date: &str,
) -> Result<&'r Section, DocumentError> {
    find(&registration.pack, name, date)
        .filter(|s| s.direction == Direction::Deduct && s.events.contains(&Event::Bill))
        .ok_or_else(|| {
            DocumentError::forbidden(format!("withholding_section_not_in_force:{name}:{date}"))
        })
}

/// What one bill withholds.
pub struct Assessment {
    registration: Registration,
    account_number: String,
    financial_year: String,
    determination: Determination,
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
    let on = date.to_db_string();
    let party_id = header
        .party_id
        .ok_or_else(|| DocumentError::forbidden("withholding_needs_a_party"))?;
    let registration = party::registration(tx, entity_id)
        .await?
        .ok_or_else(|| DocumentError::forbidden("withholding_not_enabled"))?;
    let rule = section_for(&registration, &section, &on)?;
    // The tax is owed in rupees on a rupee base; a bill in another currency
    // would need a rate nobody has stated.
    let profile = get_entity_profile(tx, *entity_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("entity_profile_missing"))?;
    if header.currency != profile.functional_currency.to_string() {
        return Err(DocumentError::forbidden("withholding_foreign_currency"));
    }
    let account_number = registration
        .account(&rule.account_role)
        .ok_or_else(|| DocumentError::dependency("withholding_account_missing"))?;
    let (year, from, to) = financial_year(date.naive());
    let to_date = year_to_date(tx, entity_id, &party_id, &section, &from, &to).await?;
    let facts = party::party_facts(tx, entity_id, &party_id).await?;
    let base = match rule.base {
        Base::TaxableValue => net_total,
        Base::DocumentTotal => gross_total,
    };
    let catch_up_base: Decimal = catch_up_base
        .parse()
        .map_err(|_| DocumentError::dependency("catch_up_base_decode"))?;
    // Certificates are asked in the order they run out, the first with room
    // for the whole base wins.
    let mut held: Vec<_> = facts
        .certificates
        .iter()
        .filter(|c| c.section == section && c.valid_from <= on && on <= c.valid_to)
        .collect();
    held.sort_by(|a, b| (&a.valid_to, &a.number).cmp(&(&b.valid_to, &b.number)));
    let mut certificate = None;
    for c in held {
        let used = certificate_used(tx, entity_id, &party_id, &section, &c.number).await?;
        let limit: Decimal = c
            .amount_limit
            .parse()
            .map_err(|_| DocumentError::dependency("certificate_limit_decode"))?;
        if used + base + catch_up_base <= limit {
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
            catch_up_base,
            year: &to_date,
        },
    )
    .map_err(|r| DocumentError::forbidden(r.reason()))?;
    if determination.amount > gross_total {
        return Err(DocumentError::forbidden("withholding_exceeds_document"));
    }
    Ok(Some(Assessment {
        account_number,
        financial_year: year,
        determination,
        registration,
    }))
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
    )
    .await?
    else {
        return Ok(());
    };
    let d = &assessed.determination;
    let number = header.document_number.clone().unwrap_or_default();
    let (journal_id, settlement_id) = if d.amount.is_zero() {
        (None, None)
    } else {
        let book_id = header
            .book_id
            .ok_or_else(|| DocumentError::dependency("withholding_book_missing"))?;
        let control =
            posting::control_account_number(tx, &book_id, DocumentSide::Payable, &header.currency)
                .await?;
        let (journal_id, _) = posting::commit_journal(
            tx,
            inv,
            book_id,
            &date,
            &format!("TDS {} on {number}", d.section),
            vec![
                posting::journal_line(&control, &d.amount, &Decimal::ZERO),
                posting::journal_line(&assessed.account_number, &Decimal::ZERO, &d.amount),
            ],
            "withholding",
        )
        .await?;
        let settlement_id = payables::withholding::apply(
            tx,
            ctx,
            inv,
            &header.header_id,
            &d.amount,
            journal_id,
            &date,
        )
        .await
        .map_err(DocumentError::from)?;
        (Some(journal_id), Some(settlement_id))
    };
    insert_row(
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
    .await
}

async fn lock_party(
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
) -> Result<(), DocumentError> {
    let d = &assessed.determination;
    tx.execute(ru::stmt(
        "INSERT INTO commercial_document_withholdings \
         (withholding_id, entity_id, header_id, party_id, registration_id, pack_id, \
          pack_version, section, direction, accounting_date, financial_year, \
          deductee_kind, pan_status, certificate_number, rate, rate_source, base, \
          catch_up_base, amount, below_threshold, account_number, journal_id, \
          settlement_id, command_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, $8, $9, \
                 $10::date, $11, $12, $13, $14, $15, $16, $17::numeric, $18::numeric, \
                 $19::numeric, $20, $21, $22::uuid, $23::uuid, $24::uuid)",
        vec![
            effect_identity(
                &inv.command_id,
                &format!("document-withholding:{}", header.header_id),
            )
            .to_string()
            .into(),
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
            match d.rate_source {
                crate::tax::withholding::RateSource::Certificate => "CERTIFICATE",
                crate::tax::withholding::RateSource::NoPan => "NO_PAN",
                crate::tax::withholding::RateSource::DeducteeKind => "DEDUCTEE_KIND",
            }
            .into(),
            format_money(&d.base).into(),
            format_money(&d.catch_up_base).into(),
            format_money(&d.amount).into(),
            d.below_threshold.into(),
            assessed.account_number.clone().into(),
            journal_id.map(|v| v.to_string()).into(),
            settlement_id.map(|v| v.to_string()).into(),
            inv.command_id.to_string().into(),
        ],
    ))
    .await
    .map_err(DocumentError::storage)?;
    Ok(())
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
            "SELECT section, journal_id::text AS journal_id, \
                    settlement_id::text AS settlement_id \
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
    let Some(journal_id) = ru::opt_uuid(&row, "journal_id")? else {
        return Ok(());
    };
    let book_id = header
        .book_id
        .ok_or_else(|| DocumentError::dependency("withholding_book_missing"))?;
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
            void_journal_id,
            accounting_date,
        )
        .await
        .map_err(DocumentError::from)?;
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
    let date = AccountingDate::parse(&tax.tax_date().0)
        .map_err(|_| DocumentError::dependency("tax_date_decode"))?;
    let assessed = match assess(tx, entity_id, header, net_total, gross_total, &date).await {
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
        "amount": format_money(&d.amount),
        "net_payable": format_money(&(gross_total - d.amount)),
        "below_threshold": d.below_threshold,
        "catch_up_suggestion": d.catch_up_suggestion.as_ref().map(format_money),
        "not_withheld_documents": earlier,
        "not_assessed": unassessed,
        "approximate": assessed.registration.pack.approximate,
    }))
}

/// The year to date of a party and section (requirement 7.6): the base, what
/// was withheld, and the bills nobody assessed.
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
        "base": format_money(&so_far.base),
        "not_withheld_base": format_money(&so_far.not_withheld),
        "withheld": format_money(&money(&row, "withheld")?),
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
