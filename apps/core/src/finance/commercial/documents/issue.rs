//! The immutable-issue kernel (§10.4): one transaction moves a DRAFT to
//! ISSUED — final number under the series counter lock, frozen
//! calc/policy versions, evidence-bound snapshot, journal commit — and
//! any failure rolls the whole attempt back (a failed issue never leaves
//! a posted header without journals, nor journals without a header).

use chrono::Datelike;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::books::get_book;
use crate::finance::context::entity::get_entity_profile;
use crate::finance::context::{self, AccountingDate};
use crate::finance::evidence::types::{EncryptionStatus, OriginChannel, RetentionClass};
use crate::finance::evidence::{self, types::RecordDocumentInput};
use crate::finance::workflow::approval;
use crate::finance::workflow::types::ObservedFacts;

use super::calc::{self, CalcInput, CalcLineInput, CalculatedDocument, DocDiscount};
use super::digest as digests;
use super::error::DocumentError;
use super::gst_facts;
use super::input_credit;
use super::issue_tax;
use super::posting;
use super::rows;
use super::stamp::{self, LineTaxStamp};
use super::tax_registration;
use super::types::*;
use super::withholding;
use crate::tax::types::TaxCode;

/// Everything the issue transition committed, for the receipt result.
pub struct IssueOutcome {
    pub header_id: Uuid,
    pub document_number: String,
    pub sequence_number: i64,
    pub series_id: Uuid,
    pub fiscal_year_key: String,
    pub journal_id: Option<Uuid>,
    pub journal_number: Option<String>,
    pub evidence_id: Uuid,
    pub snapshot_digest: String,
    pub calc_version: String,
    pub policy_version: String,
    pub net_total: Decimal,
    pub tax_total: Decimal,
    pub gross_total: Decimal,
    /// Whether a `commercial_document_credits` link row was written —
    /// zero-gross corrections skip it (`applied_amount` must be > 0), so
    /// the caller can only claim the effect when the row exists.
    pub credit_link_created: bool,
}

/// Load the draft's lines and re-run the shared calculator (the frozen
/// stored columns are rewritten from this single source of truth). The tax
/// code loaded for each line is returned beside the result, parallel to
/// `lines`, because the issue stamps its identity on the tax rows.
pub(crate) async fn recalculate(
    tx: &DatabaseTransaction,
    lines: &[DocumentLine],
    header: &DocumentHeader,
) -> Result<(CalculatedDocument, Vec<Option<TaxCode>>), DocumentError> {
    let mut inputs = Vec::with_capacity(lines.len());
    let mut codes = Vec::with_capacity(lines.len());
    let direction = super::tax::direction_of(header.kind);
    for line in lines {
        let tax_code = match &line.tax_code {
            Some(code) => Some(
                super::tax::load_tax_code_settled(
                    tx,
                    code,
                    line.tax_source,
                    direction,
                    super::tax::original_line_of(line.tax_source, line.source_line_ref.as_deref()),
                )
                .await?
                .ok_or_else(|| DocumentError::dependency(format!("tax_code_missing:{code}")))?,
            ),
            None => None,
        };
        inputs.push(CalcLineInput {
            line_key: line.line_id.to_string(),
            quantity: line.quantity,
            unit_price: line.unit_price,
            discount_percent: line.discount_percent,
            tax_code: tax_code.clone(),
            tax_mode: line.tax_mode,
        });
        codes.push(tax_code);
    }
    let doc_discount = match (header.doc_discount_percent, header.doc_discount_amount) {
        (Some(p), _) => Some(DocDiscount::Percent(p)),
        (None, Some(a)) => Some(DocDiscount::Amount(a)),
        (None, None) => None,
    };
    let calculated = calc::calculate(&CalcInput {
        lines: inputs,
        doc_discount,
    })?;
    Ok((calculated, codes))
}

/// The canonical, digest-bound snapshot artifact — the immutable issue
/// record (§10.4). Key order is irrelevant (`canonical_json` sorts).
#[allow(clippy::too_many_arguments)]
fn snapshot_document(
    header: &DocumentHeader,
    lines: &[DocumentLine],
    stamps: &[LineTaxStamp],
    calc: &CalculatedDocument,
    document_number: &str,
    sequence_number: i64,
    series_id: &Uuid,
    fiscal_year_key: &str,
    accounting_date: &AccountingDate,
    issue_date: &AccountingDate,
    policy_version: &str,
) -> serde_json::Value {
    let line_json: Vec<serde_json::Value> = lines
        .iter()
        .zip(calc.lines.iter())
        .zip(stamps.iter())
        .map(|((l, c), s)| {
            let mut line = serde_json::json!({
                "line_id": l.line_id.to_string(),
                "ordinal": l.ordinal,
                "description": l.description,
                "catalog_item_id": l.catalog_item_id.map(|v| v.to_string()),
                "account_id": l.account_id.map(|v| v.to_string()),
                "quantity": l.quantity.to_string(),
                "unit_price": l.unit_price.to_string(),
                "discount_percent": l.discount_percent.to_string(),
                "tax_code": l.tax_code,
                "tax_source": l.tax_source.map(|v| v.as_str()),
                "determined_tax_code": l.determined_tax_code,
                "tax_reason": l.tax_reason,
                "place_of_supply": s.place_of_supply,
                "supply": s.supply,
                "jurisdiction": s.jurisdiction,
                "registration_id": s.registration_id,
                "tax_date": l.tax_determination.as_ref().and_then(|d| d.get("tax_date")),
                "tax_determination": l.tax_determination,
                "tax_mode": c.tax_mode_applied.map(|m| match m {
                    crate::tax::types::TaxMode::Exclusive => "EXCLUSIVE",
                    crate::tax::types::TaxMode::Inclusive => "INCLUSIVE",
                }),
                "uom_code": l.uom_code,
                "dimension_set_id": l.dimension_set_id.map(|v| v.to_string()),
                "source_line_ref": l.source_line_ref,
                "extended": c.extended.to_string(),
                "line_discount": c.line_discount.to_string(),
                "doc_discount_share": c.doc_discount_share.to_string(),
                "tax_base": c.tax_base.to_string(),
                "net_amount": c.net.to_string(),
                "tax_amount": c.tax.to_string(),
                "gross_amount": c.gross.to_string(),
                "tax_components": c.components.iter().map(|t| serde_json::json!({
                    "name": t.name,
                    "rate": t.rate,
                    "account_number": t.account_number,
                    "tax_amount": t.tax_amount.to_string(),
                })).collect::<Vec<_>>(),
            });
            // Reverse charge adds its facts; a supplier-charged line's
            // snapshot is exactly what it always was.
            if c.charge_basis == super::calc::ChargeBasis::ReverseCharge {
                line["charge_basis"] = c.charge_basis.as_str().into();
                line["self_assessed_amount"] = c.self_assessed.to_string().into();
                for (component, calculated) in line["tax_components"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .zip(&c.components)
                {
                    component["offset_account_number"] =
                        calculated.offset_account_number.clone().into();
                }
            }
            // Likewise a purchase line whose credit was decided.
            if let Some(credit) = &s.credit {
                line["input_credit"] = credit.to_json();
            }
            line
        })
        .collect();
    serde_json::json!({
        "snapshot_kind": SNAPSHOT_DOCUMENT_TYPE,
        "header_id": header.header_id.to_string(),
        "entity_id": header.entity_id.to_string(),
        "document_kind": header.kind.as_str(),
        "document_number": document_number,
        "series_id": series_id.to_string(),
        "fiscal_year_key": fiscal_year_key,
        "sequence_number": sequence_number,
        "accounting_date": accounting_date.to_db_string(),
        "issue_date": issue_date.to_db_string(),
        "due_date": header.due_date.map(|d| d.to_db_string()),
        "currency": header.currency,
        "party_id": header.party_id.map(|v| v.to_string()),
        "book_id": header.book_id.map(|v| v.to_string()),
        "payment_terms_id": header.payment_terms_id.map(|v| v.to_string()),
        "doc_discount_percent": header.doc_discount_percent.map(|v| v.to_string()),
        "doc_discount_amount": header.doc_discount_amount.map(|v| v.to_string()),
        "original_header_id": header.original_header_id.map(|v| v.to_string()),
        "independent_credit_reason": header.independent_credit_reason,
        "memo": header.memo,
        "source_channel": header.source_channel,
        "lines": line_json,
        "extended_total": calc.extended_total.to_string(),
        "discount_total": calc.discount_total.to_string(),
        "net_total": calc.net_total.to_string(),
        "tax_total": calc.tax_total.to_string(),
        "gross_total": calc.gross_total.to_string(),
        "rounding_residual": calc.residual_net.to_string(),
        "calc_version": CALC_VERSION,
        "determination_version": TAXDET_VERSION,
        "policy_version": policy_version,
    })
}

fn origin_channel(source_channel: &str) -> OriginChannel {
    match source_channel {
        "API" => OriginChannel::Api,
        "WEB" => OriginChannel::Web,
        "EMAIL" => OriginChannel::Email,
        "BATCH_IMPORT" => OriginChannel::BatchImport,
        _ => OriginChannel::Async,
    }
}

/// The fiscal key the series counter is scoped by: `PER_FISCAL_YEAR`
/// series partition on the covering period's fiscal-year id;
/// `CONTINUOUS` series share one `"ALL"` counter row.
async fn fiscal_year_key(
    tx: &DatabaseTransaction,
    series: &DocumentSeries,
    book_id: Option<Uuid>,
    date: &AccountingDate,
) -> Result<String, DocumentError> {
    match series.numbering_scope {
        NumberingScope::Continuous => Ok("ALL".to_string()),
        NumberingScope::PerFiscalYear => {
            if let Some(book) = book_id {
                let covering = context::period_guard_for(tx, &[book], date).await?;
                if let Some(period) = covering.first() {
                    return Ok(period.fiscal_year_id.to_string());
                }
            }
            // Quote/bookless docs: year bucket from the issue date.
            Ok(format!("FY{}", date.naive().year()))
        }
    }
}

/// The prefix of the `source_line_ref` of an invoice line drafted from a sales
/// order (`sales-line:<order line id>`).
const SALES_LINE_REF_PREFIX: &str = "sales-line:";

/// Refuse an invoice whose lines, together with the other issued invoices for
/// the same order line, bill more than the customer holds (delivered less
/// returned): `invoice_exceeds_delivered:<invoice line ordinal>`. A line that
/// names no order line of this entity is `sales_line_unknown:<ordinal>`. The
/// order lines are locked for the rest of the issue, so two invoices for one
/// order line cannot both pass. A tenant without the sales-order tables, and
/// an invoice with no `sales-line:` reference, are not checked.
async fn ensure_within_delivered(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    lines: &[DocumentLine],
) -> Result<(), DocumentError> {
    let referencing: Vec<(&DocumentLine, &str)> = lines
        .iter()
        .filter_map(|l| {
            l.source_line_ref
                .as_deref()
                .filter(|r| r.starts_with(SALES_LINE_REF_PREFIX))
                .map(|r| (l, r))
        })
        .collect();
    if referencing.is_empty() || !rows::has_sales_orders(tx).await? {
        return Ok(());
    }
    let mut named = Vec::with_capacity(referencing.len());
    for (line, reference) in &referencing {
        let id = Uuid::parse_str(&reference[SALES_LINE_REF_PREFIX.len()..]).map_err(|_| {
            DocumentError::forbidden(format!("sales_line_unknown:{}", line.ordinal))
        })?;
        named.push(id);
    }
    let mut distinct = named.clone();
    distinct.sort();
    distinct.dedup();
    let held = rows::lock_sales_lines_held(tx, entity_id, &distinct).await?;
    let refs: Vec<String> = referencing.iter().map(|(_, r)| r.to_string()).collect();
    let issued = rows::issued_quantities_by_ref(tx, entity_id, header_id, &refs).await?;
    let mut running: std::collections::HashMap<Uuid, Decimal> = std::collections::HashMap::new();
    for ((line, reference), id) in referencing.iter().zip(&named) {
        let Some(holds) = held.get(id) else {
            return Err(DocumentError::forbidden(format!(
                "sales_line_unknown:{}",
                line.ordinal
            )));
        };
        let billed = running.entry(*id).or_insert(Decimal::ZERO);
        *billed += line.quantity;
        let elsewhere = issued.get(*reference).copied().unwrap_or(Decimal::ZERO);
        if *billed + elsewhere > *holds {
            return Err(DocumentError::forbidden(format!(
                "invoice_exceeds_delivered:{}",
                line.ordinal
            )));
        }
    }
    Ok(())
}

/// Issue `spec.header_id` in one transaction. `inv` is the issue command;
/// `envelope.posting` (set by the service for posting kinds) already made
/// the UoW take the period `FOR SHARE` guards in lock order.
pub async fn issue_document(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &IssueSpec,
) -> Result<IssueOutcome, DocumentError> {
    let entity_id = ctx.entity_id();

    // 1. Header row lock + state + optimistic version.
    let header = rows::get_header_for_update(tx, &entity_id, &spec.header_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", spec.header_id))?;
    if header.status != DocumentStatus::Draft {
        return Err(DocumentError::forbidden(format!(
            "document_not_draft:{}",
            header.status.as_str()
        )));
    }
    if header.row_version != spec.expected_version {
        return Err(DocumentError::version_conflict("document", spec.header_id));
    }

    // 2. Draft completeness.
    let mut lines = rows::list_lines(tx, &header.header_id).await?;
    if lines.is_empty() {
        return Err(DocumentError::forbidden("issue_requires_lines"));
    }

    // 2b. Tax enforcement (requirements 4.1 to 4.6): every refusal returns
    //     before a number is allocated, so a refused issue leaves only its
    //     failed receipt. Lines determined again freeze the issue-time facts.
    let issue_date = spec.issue_date.unwrap_or(spec.accounting_date);
    issue_tax::hold_registrations(tx, &header, &lines).await?;
    let tax_check = issue_tax::verify_for_issue(tx, ctx, &header, &lines, &issue_date).await?;
    tax_check.apply(&mut lines);

    // 2c. An invoice that bills sales-order lines never bills more than was
    //     delivered.
    if header.kind == DocumentKind::Invoice {
        ensure_within_delivered(tx, &entity_id, &header.header_id, &lines).await?;
    }

    // 3. Entity/book/currency gates.
    let profile = get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("entity_profile_missing"))?;
    let functional = profile.functional_currency.to_string();
    let mut fx_bound: Option<crate::finance::fx::types::BoundRate> = None;
    if header.kind.posts() {
        let book_id = header
            .book_id
            .ok_or_else(|| DocumentError::forbidden("issue_requires_book"))?;
        if let Some(declared) = spec.book_id {
            if declared != book_id {
                return Err(DocumentError::forbidden("book_mismatch"));
            }
        }
        let book = get_book(tx, book_id)
            .await?
            .ok_or_else(|| DocumentError::not_found("book", book_id))?;
        if book.entity_id != entity_id {
            return Err(DocumentError::forbidden("book_scope_mismatch"));
        }
        if book.lifecycle != context::books::BookLifecycle::Active {
            return Err(DocumentError::forbidden("book_not_active"));
        }
        // Foreign-currency posting binds a stored rate version — a
        // missing stored rate fails the issue (no 1:1 fallback and no
        // replay-time refetch). The bound rate feeds the functional
        // journal legs and the open item's FX carry.
        if header.currency != functional {
            let document_currency = context::values::CurrencyCode::parse(&header.currency)
                .map_err(|e| DocumentError::dependency(format!("document_currency:{e}")))?;
            let functional_currency = context::values::CurrencyCode::parse(&functional)
                .map_err(|e| DocumentError::dependency(format!("functional_currency:{e}")))?;
            fx_bound = Some(
                crate::finance::fx::rates::require_bound(
                    tx,
                    &entity_id,
                    &document_currency,
                    &functional_currency,
                    spec.rate_version_id,
                    &spec.accounting_date,
                )
                .await?,
            );
        }
    }

    // 4. Series — explicit spec id wins, then a pinned draft choice,
    //    then the single active series for (entity, kind).
    //    A document of one GST registration never takes another's numbers.
    let registration = tax_registration::issuing(tx, &header, &lines).await?;
    let series = match spec.series_id.or(header.series_id) {
        Some(id) => {
            let s = rows::get_series(tx, &entity_id, &id)
                .await?
                .ok_or_else(|| DocumentError::not_found("series", id))?;
            if s.kind != header.kind {
                return Err(DocumentError::forbidden("series_kind_mismatch"));
            }
            if !s.is_active {
                return Err(DocumentError::forbidden("series_inactive"));
            }
            s
        }
        None => rows::resolve_active_series(tx, &entity_id, header.kind, registration).await?,
    };
    tax_registration::check_series(tx, header.kind, &series, registration).await?;

    // 5. Approval gate — bound digest is the intent with `approval_id`
    //    cleared (workflow::digest convention).
    if series.requires_approval && spec.approval_id.is_none() {
        return Err(DocumentError::approval_required("series_requires_approval"));
    }
    if let Some(approval_id) = spec.approval_id {
        let mut intent_envelope = inv.envelope.clone();
        intent_envelope.approval_id = None;
        let bound = intent_envelope.payload_digest();
        let observed = ObservedFacts {
            source_version: Some(header.row_version),
            beneficiary_revision: None,
        };
        let approval_row = approval::verify_binding(tx, ctx, inv, &approval_id, &bound, &observed)
            .await
            .map_err(DocumentError::from)?;
        approval::consume_binding(tx, ctx, inv, &approval_row)
            .await
            .map_err(DocumentError::from)?;
    }

    // 6. Number allocation under the counter row lock — inside THIS tx,
    //    so a rollback releases the number (no false gap) and a void
    //    preserves it forever.
    let fy_key = fiscal_year_key(tx, &series, header.book_id, &spec.accounting_date).await?;
    let (document_number, sequence_number) =
        rows::allocate_number(tx, &series, &fy_key, &inv.command_id).await?;

    // 7. Recompute — the one calculator — then restate every line's
    //    computed columns while the parent is still DRAFT (guard).
    let (calc, codes) = recalculate(tx, &lines, &header).await?;
    // Owner decision 19 (india-tax-depth): a supplier charges tax or the
    // recipient self-assesses it, never both on one document.
    if calc.mixes_charge_bases() {
        return Err(DocumentError::forbidden("reverse_charge_mixed"));
    }
    // The functional-currency conversion is pure, so it is computed once,
    // here: its component amounts are the book amounts stamped on the tax
    // rows and the very figures the journal posts. Its journal id is the
    // placeholder until the journal exists.
    let mut fx_conv = fx_bound
        .as_ref()
        .map(|bound| {
            crate::finance::fx::issue::convert_document(
                &calc,
                bound.rate.base,
                bound,
                Uuid::new_v4(),
            )
        })
        .transpose()
        .map_err(DocumentError::from)?;
    let direction = header.kind.side().tax_direction();
    let (book_currency, book_calc) = match &fx_conv {
        Some(conv) => (functional.as_str(), &conv.calc),
        None => (header.currency.as_str(), &calc),
    };
    let item_facts = stamp::load_item_tax_facts(tx, &entity_id, &lines).await?;
    let mut stamps: Vec<LineTaxStamp> = lines
        .iter()
        .zip(codes.iter())
        .map(|(line, code)| {
            LineTaxStamp::for_line(
                line,
                code.as_ref(),
                line.catalog_item_id.and_then(|id| item_facts.get(&id)),
            )
        })
        .collect();
    let scheme = issue_tax::scheme_of(tx, &header, &lines, &stamps, &spec.accounting_date).await?;
    issue_tax::refuse_composition_breach(&header, scheme, &calc, &stamps)?;
    let credits =
        input_credit::for_document(tx, &entity_id, &header, &lines, &stamps, scheme).await?;
    input_credit::refuse_unusable_overrides(&lines, &credits)?;
    input_credit::record_issue_audit(&header.header_id, &lines, &credits);
    for (stamp, credit) in stamps.iter_mut().zip(credits) {
        stamp.credit = credit;
    }
    for (((line, cl), book_line), line_stamp) in lines
        .iter()
        .zip(calc.lines.iter())
        .zip(book_calc.lines.iter())
        .zip(stamps.iter())
    {
        tx.execute(super::rowutil::stmt(
            "UPDATE commercial_lines_v2 SET \
               extended = $2::numeric, line_discount = $3::numeric, \
               doc_discount_share = $4::numeric, tax_base = $5::numeric, \
               net_amount = $6::numeric, tax_amount = $7::numeric, \
               gross_amount = $8::numeric, \
               tax_determination = COALESCE($9::jsonb, tax_determination), \
               row_version = row_version + 1 \
             WHERE line_id = $1::uuid",
            vec![
                line.line_id.to_string().into(),
                cl.extended.to_string().into(),
                cl.line_discount.to_string().into(),
                cl.doc_discount_share.to_string().into(),
                cl.tax_base.to_string().into(),
                cl.net.to_string().into(),
                cl.tax.to_string().into(),
                cl.gross.to_string().into(),
                tax_check
                    .record_of(&line.line_id)
                    .map(|record| record.to_string())
                    .into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
        for (ord, (comp, book_comp)) in cl
            .components
            .iter()
            .zip(book_line.components.iter())
            .enumerate()
        {
            rows::insert_line_tax(
                tx,
                &entity_id,
                &header.header_id,
                &line.line_id,
                ord as i32 + 1,
                line.tax_code.as_deref().unwrap_or(""),
                comp,
                direction,
                line_stamp,
                &book_comp.tax_amount,
                book_currency,
                cl.charge_basis,
            )
            .await?;
        }
    }

    // 8. Snapshot artifact + evidence citation.
    let policy_version = inv
        .envelope
        .policy_revision
        .clone()
        .unwrap_or_else(|| profile.profile_version.clone());
    let snapshot = snapshot_document(
        &header,
        &lines,
        &stamps,
        &calc,
        &document_number,
        sequence_number,
        &series.series_id,
        &fy_key,
        &spec.accounting_date,
        &issue_date,
        &policy_version,
    );
    let canonical = crate::finance::commands::digest::canonical_json(&snapshot);
    let snapshot_digest = digests::snapshot_digest(&snapshot);
    let object_key = format!("commercial-documents/{}/snapshot.json", header.header_id);
    let recorded = evidence::objects::record(
        tx,
        ctx,
        &RecordDocumentInput {
            document_type: SNAPSHOT_DOCUMENT_TYPE.to_string(),
            origin_channel: origin_channel(&header.source_channel),
            received_at: None,
            retention_class: RetentionClass::Accounting,
            book_id: header.book_id,
            source_media_object_id: None,
            source_bucket: "commercial-snapshots".to_string(),
            source_object_key: object_key.clone(),
            checksum_sha256: snapshot_digest.clone(),
            encryption_status: EncryptionStatus::Unencrypted,
            detail: serde_json::json!({
                "document_kind": header.kind.as_str(),
                "document_number": document_number,
                "header_id": header.header_id.to_string(),
            }),
            size_bytes: Some(canonical.len() as i64),
            version_media_object_id: None,
        },
    )
    .await
    .map_err(DocumentError::from)?;

    // The evidence locator only carries digest + address — the canonical
    // bytes themselves land transactionally in the snapshots table, the
    // durable store `commercial-snapshots/…` resolves to.
    rows::insert_snapshot(
        tx,
        &entity_id,
        &header.header_id,
        header.kind.as_str(),
        &document_number,
        &snapshot_digest,
        &object_key,
        &canonical,
        &inv.command_id,
    )
    .await?;

    // 9. Posting — the bridge commits journal + projections in this tx.
    let (journal_id, journal_number) = if header.kind.posts() {
        let book_id = header.book_id.expect("posting kind requires book");
        let plan = match &fx_conv {
            Some(conv) => {
                posting::build_issue_plan(
                    tx,
                    &book_id,
                    header.kind,
                    &conv.calc,
                    &lines,
                    &stamps,
                    &functional,
                )
                .await?
            }
            None => {
                posting::build_issue_plan(
                    tx,
                    &book_id,
                    header.kind,
                    &calc,
                    &lines,
                    &stamps,
                    &header.currency,
                )
                .await?
            }
        };
        let description = format!(
            "{} {} (document {})",
            header.kind.as_str(),
            document_number,
            header.header_id
        );
        let (jid, jnum) = posting::commit_journal(
            tx,
            inv,
            book_id,
            &spec.accounting_date,
            &description,
            plan,
            "journal",
        )
        .await?;
        if let Some(conv) = fx_conv.as_mut() {
            conv.journal_id = jid;
        }
        (Some(jid), Some(jnum))
    } else {
        (None, None)
    };

    // 10. The atomic transition — every issued fact in one write.
    rows::mark_issued(
        tx,
        &entity_id,
        &header.header_id,
        spec.expected_version,
        &series.series_id,
        &document_number,
        &fy_key,
        sequence_number,
        &spec.accounting_date,
        &issue_date,
        CALC_VERSION,
        &policy_version,
        &snapshot_digest,
        &object_key,
        &recorded.object.evidence_id,
        &inv.command_id,
        ctx.principal().kind_str(),
        &ctx.principal().id(),
        journal_id.as_ref(),
        &calc,
    )
    .await?;

    // 11. Post-issue artifacts: settlement schedule + fulfillment row +
    //     correction linkage. All same-transaction.
    //     An invoice that collects income tax is owed with it.
    let collected = withholding::assess_collection(
        tx,
        &entity_id,
        &header,
        calc.net_total,
        calc.gross_total,
        &spec.accounting_date,
        true,
    )
    .await?;
    let due = calc.gross_total
        + collected
            .as_ref()
            .map_or(Decimal::ZERO, |c| c.determination.amount);
    if header.kind.posts() {
        let (due_date, early_pct, early_before) = resolve_terms(tx, &header, &issue_date).await?;
        rows::insert_schedule(
            tx,
            &entity_id,
            &header.header_id,
            1,
            &due_date,
            &due,
            early_pct.as_ref(),
            early_before.as_ref(),
        )
        .await?;
    }
    let ordered: Decimal = lines.iter().map(|l| l.quantity).sum();
    rows::insert_fulfillment(tx, &entity_id, &header.header_id, &ordered).await?;
    let credit_link_created = header.kind.is_correction() && calc.gross_total > Decimal::ZERO;
    if credit_link_created {
        rows::insert_credit_link(
            tx,
            &entity_id,
            &header.header_id,
            header.original_header_id.as_ref(),
            &calc.gross_total,
            &header.currency,
            header.independent_credit_reason.as_deref(),
            &inv.command_id,
        )
        .await?;
    }

    // 12. AR materialization — the open item (INVOICE) or the credit
    //     settlement source (CREDIT_NOTE) lands in the same transaction
    //     as the issue, so a rolled-back issue leaves no half-state
    //     (FIN-005). The refresh picks up journal/number/snapshot facts
    //     written by mark_issued.
    if crate::finance::receivables::materializes(header.kind) {
        let refreshed = rows::get_header(tx, &entity_id, &header.header_id)
            .await?
            .expect("issued header must exist");
        let outcome = crate::finance::receivables::on_document_issued(tx, ctx, inv, &refreshed)
            .await
            .map_err(DocumentError::from)?;
        bind_issue_carry(
            tx,
            inv,
            &header,
            &fx_bound,
            &fx_conv,
            outcome.open_item_id,
            spec,
        )
        .await?;
        if let Some(collected) = &collected {
            withholding::on_invoice_issued(tx, inv, &refreshed, collected).await?;
        }
    }

    // 13. AP materialization — payable open item (BILL) / debit-note
    //     settlement source (DEBIT_NOTE) in the same transaction.
    if crate::finance::payables::materializes(header.kind) {
        let refreshed = rows::get_header(tx, &entity_id, &header.header_id)
            .await?
            .expect("issued header must exist");
        let outcome = crate::finance::payables::on_document_issued(tx, ctx, inv, &refreshed)
            .await
            .map_err(DocumentError::from)?;
        bind_issue_carry(
            tx,
            inv,
            &header,
            &fx_bound,
            &fx_conv,
            outcome.and_then(|o| o.open_item_id),
            spec,
        )
        .await?;
        // 13a. The income tax the bill withholds settles part of that item.
        if header.kind == DocumentKind::Bill {
            withholding::on_bill_issued(tx, ctx, inv, &refreshed).await?;
        }
    }

    // 13b. What a GST return or export will need to know about it.
    gst_facts::write_at_issue(
        tx,
        &entity_id,
        &inv.command_id,
        &header,
        &lines,
        &stamps,
        &calc,
        scheme,
    )
    .await?;

    // 14. Who the document is from and to, frozen beside the snapshot.
    if crate::finance::documents_out::presentation::KINDS.contains(&header.kind.as_str()) {
        crate::finance::documents_out::presentation::capture_at_issue(
            tx,
            &entity_id,
            &header.header_id,
            &inv.command_id,
        )
        .await
        .map_err(DocumentError::storage)?;
        // A customer must never be asked for less, or more, than is due.
        if collected
            .as_ref()
            .is_some_and(|c| !c.determination.amount.is_zero())
        {
            crate::finance::documents_out::load::require_shown_due(
                tx,
                &entity_id,
                &header.header_id,
                &due,
            )
            .await?;
        }
    }

    issue_tax::record_issue_audit(&header.header_id, &lines, ctx.principal().kind_str());

    Ok(IssueOutcome {
        header_id: header.header_id,
        document_number,
        sequence_number,
        series_id: series.series_id,
        fiscal_year_key: fy_key,
        journal_id,
        journal_number,
        evidence_id: recorded.object.evidence_id,
        snapshot_digest,
        calc_version: CALC_VERSION.to_string(),
        policy_version,
        net_total: calc.net_total,
        tax_total: calc.tax_total,
        gross_total: calc.gross_total,
        credit_link_created,
    })
}

/// Carries the ISSUE conversion onto the materialized open item so
/// settlement and revaluation legs inherit this document's bound rate.
/// No-op unless the document both bound a rate and produced an item.
async fn bind_issue_carry(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    header: &DocumentHeader,
    bound: &Option<crate::finance::fx::types::BoundRate>,
    conv: &Option<crate::finance::fx::issue::DocumentConversion>,
    open_item_id: Option<Uuid>,
    spec: &IssueSpec,
) -> Result<(), DocumentError> {
    let (Some(bound), Some(conv), Some(item_id)) = (bound, conv, open_item_id) else {
        return Ok(());
    };
    let book_id = header.book_id.expect("fx-bound document posts to a book");
    crate::finance::fx::carry::bind_issue(
        tx,
        inv,
        &book_id,
        bound,
        conv,
        &item_id,
        &header.header_id,
        &spec.accounting_date,
    )
    .await?;
    Ok(())
}

/// Due date + optional early-settlement discount from the payment terms
/// row (C01): `due_days`/`discount_days` offset from issue date.
async fn resolve_terms(
    tx: &DatabaseTransaction,
    header: &DocumentHeader,
    issue_date: &AccountingDate,
) -> Result<(AccountingDate, Option<Decimal>, Option<AccountingDate>), DocumentError> {
    if let Some(explicit) = header.due_date {
        return Ok((explicit, None, None));
    }
    let Some(terms_id) = header.payment_terms_id else {
        return Ok((*issue_date, None, None));
    };
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT due_days::text, discount_percent::text, discount_days::text \
             FROM payment_terms WHERE payment_terms_id = $1::uuid",
            vec![terms_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
        .ok_or_else(|| DocumentError::dependency(format!("payment_terms:{terms_id}")))?;
    let due_days: i64 = super::rowutil::req_str(&row, "due_days")?
        .parse()
        .map_err(|_| DocumentError::dependency("due_days_decode"))?;
    let pct: Option<Decimal> =
        super::rowutil::opt_str(&row, "discount_percent")?.and_then(|v| v.parse().ok());
    let discount_days: Option<i64> =
        super::rowutil::opt_str(&row, "discount_days")?.and_then(|v| v.parse().ok());
    let due = issue_date
        .naive()
        .checked_add_days(chrono::Days::new(due_days.max(0) as u64))
        .map(AccountingDate::from_naive)
        .ok_or_else(|| DocumentError::dependency("due_date_overflow"))?;
    let early_before = discount_days.and_then(|d| {
        issue_date
            .naive()
            .checked_add_days(chrono::Days::new(d.max(0) as u64))
            .map(AccountingDate::from_naive)
    });
    Ok((due, pct.filter(|_| early_before.is_some()), early_before))
}
