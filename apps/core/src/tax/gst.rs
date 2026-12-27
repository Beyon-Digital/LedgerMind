//! Review-only GST working papers. Never posts, claims credit, or files a return.
use super::profile::{
    service::require_read,
    types::{date, invalid},
};
use super::returns::calendar::today_ist;
use crate::db::DbRegistry;
use crate::finance::authorization::{verify_execution_binding, ResolvedExecutionContext};
use crate::finance::commands::{
    digest,
    envelope::{CommandEnvelope, CommandTarget},
    uow, CommandError, Execution,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::str::FromStr;
use uuid::Uuid;

mod advance;
mod review;
pub use advance::{AdvanceDisposition, GstAdvance, RegistrationStatus, SupplyKind};
pub(in crate::tax) use review::{label as section_label, offline_export, section_of, SectionFacts};
pub use review::{
    Gstr2b, Gstr2bRecord, InrValuation, ItcConditions, ItcEligibility, OutwardTreatment,
    PurchaseCategory,
};

fn inr() -> String {
    "INR".into()
}
pub const SAVE_OPERATION: &str = "tax.gst.draft.save";
/// The most rows of one kind a draft holds, the same as a return prepared from
/// the books. What a draft can really carry is set by the size of a command
/// (`commands::envelope::MAX_PAYLOAD_BYTES`), which is reached first.
pub const MAX_ROWS: usize = 10_000;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GstRecord {
    pub source_ref: String,
    #[serde(default)]
    pub origin_ref: String,
    pub invoice_number: String,
    pub document_date: String,
    pub counterparty: String,
    pub kind: RecordKind,
    #[serde(default = "inr")]
    pub currency: String,
    #[serde(default)]
    pub reverse_charge: bool,
    pub taxable_amount: String,
    pub cgst: String,
    pub sgst: String,
    pub igst: String,
    pub cess: String,
    #[serde(default)]
    pub reviewed: bool,
    #[serde(default)]
    pub excluded: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub counterparty_gstin: String,
    #[serde(default)]
    pub place_of_supply: String,
    #[serde(default)]
    pub invoice_value: String,
    #[serde(default)]
    pub tax_rate: String,
    #[serde(default)]
    pub outward_treatment: OutwardTreatment,
    #[serde(default)]
    pub purchase_category: PurchaseCategory,
    #[serde(default)]
    pub itc_eligibility: ItcEligibility,
    #[serde(default)]
    pub itc_conditions: ItcConditions,
    #[serde(default)]
    pub inr_valuation: Option<InrValuation>,
    #[serde(default)]
    pub rcm_tax_paid: bool,
    #[serde(default)]
    pub rcm_payment_ref: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RecordKind {
    Sale,
    Purchase,
    SaleCredit,
    PurchaseCredit,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveDraft {
    pub period: String,
    pub expected_version: i32,
    pub business_name: String,
    /// The registration these papers are for, when the workspace has several.
    /// Without one they are the papers of the period.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration_id: Option<Uuid>,
    #[serde(default)]
    pub gstin: String,
    #[serde(default)]
    pub registration_confirmed: bool,
    #[serde(default)]
    pub sales_complete: bool,
    #[serde(default)]
    pub purchases_complete: bool,
    #[serde(default)]
    pub records: Vec<GstRecord>,
    #[serde(default)]
    pub gstr2b: Option<Gstr2b>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advances: Vec<GstAdvance>,
}
#[derive(Debug, Serialize)]
pub struct Draft {
    pub entity_id: String,
    pub version: i32,
    pub input: SaveDraft,
    /// Exact stored JSON whose canonical bytes are identified by snapshot_digest.
    /// Input may additionally hydrate defaults introduced after this revision.
    pub source_snapshot: Value,
    pub snapshot_digest: String,
    pub created_at: String,
    pub summary: Value,
}

pub fn period_start(period: &str) -> Result<NaiveDate, CommandError> {
    if period.len() != 7 {
        return Err(invalid("period", "use YYYY-MM"));
    }
    date("period", &format!("{period}-01"))
}
fn money(s: &str) -> Result<Decimal, CommandError> {
    let parts: Vec<_> = s.split('.').collect();
    if parts.len() > 2
        || parts[0].is_empty()
        || parts[0].len() > 24
        || !parts[0].bytes().all(|c| c.is_ascii_digit())
        || parts
            .get(1)
            .is_some_and(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err(invalid("amount", "use a nonnegative exact decimal with at most four decimal places; use a credit note for reductions"));
    }
    Decimal::from_str(s).map_err(|_| invalid("amount", "outside supported decimal range"))
}
/// GSTIN shape and base-36 check digit; does not establish registration status.
pub fn valid_gstin(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 15
        || !b
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        || !b[..2].iter().all(|c| c.is_ascii_digit())
        || !b[2..7].iter().all(|c| c.is_ascii_uppercase())
        || !b[7..11].iter().all(|c| c.is_ascii_digit())
        || !b[11].is_ascii_uppercase()
        || b[12] == b'0'
        || b[13] != b'Z'
    {
        return false;
    }
    let state = s[..2].parse::<u8>().unwrap_or(0);
    if !(1..=38).contains(&state) && state != 97 && state != 99 {
        return false;
    }
    let val = |c: u8| {
        if c.is_ascii_digit() {
            u32::from(c - b'0')
        } else {
            u32::from(c - b'A' + 10)
        }
    };
    let sum: u32 = b[..14]
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let n = val(*c) * if i % 2 == 0 { 1 } else { 2 };
            n / 36 + n % 36
        })
        .sum();
    val(b[14]) == (36 - sum % 36) % 36
}
pub fn validate(input: &SaveDraft) -> Result<(), CommandError> {
    period_start(&input.period)?;
    if !(0..i32::MAX).contains(&input.expected_version) {
        return Err(invalid("expected_version", "out of range"));
    }
    if input.business_name.trim().is_empty() || input.business_name.len() > 200 {
        return Err(invalid("business_name", "enter the business name"));
    }
    if !input.gstin.is_empty() && !valid_gstin(&input.gstin) {
        return Err(invalid("gstin", "check the GSTIN and its check digit"));
    }
    if input.registration_confirmed && input.gstin.is_empty() {
        return Err(invalid("gstin", "needed before confirming registration"));
    }
    if input.records.len() > MAX_ROWS {
        return Err(invalid(
            "records",
            "save at most 10,000 working-paper rows per draft",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut invoices = BTreeSet::new();
    let mut origins = BTreeSet::new();
    for r in &input.records {
        review::validate_record(r)?;
        if !r.document_date.is_empty() || r.reviewed {
            date("document_date", &r.document_date)?;
        }
        if r.currency.len() != 3 || !r.currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(invalid("currency", "use a three-letter currency code"));
        }
        if r.origin_ref.len() > 512 {
            return Err(invalid("origin_ref", "reference too long"));
        }
        if !r.excluded && !r.origin_ref.is_empty() && !origins.insert(&r.origin_ref) {
            return Err(invalid(
                "records",
                "this source was already imported; exclude the duplicate",
            ));
        }
        if r.source_ref.trim().is_empty()
            || r.source_ref.len() > 512
            || (r.reviewed && r.invoice_number.trim().is_empty())
            || r.invoice_number.len() > 100
            || (r.reviewed && r.counterparty.trim().is_empty())
            || r.counterparty.len() > 200
            || r.notes.len() > 1000
        {
            return Err(invalid(
                "record",
                "add bounded source, invoice number and supplier/customer fields",
            ));
        }
        if !r.excluded && !seen.insert((&r.source_ref, &r.invoice_number, format!("{:?}", r.kind)))
        {
            return Err(invalid("records", "duplicate source and invoice"));
        }
        if !r.excluded
            && !r.invoice_number.trim().is_empty()
            && !r.counterparty.trim().is_empty()
            && !invoices.insert((
                if r.counterparty_gstin.is_empty() {
                    r.counterparty.trim().to_ascii_lowercase()
                } else {
                    r.counterparty_gstin.clone()
                },
                r.invoice_number.trim().to_ascii_lowercase(),
                r.document_date.clone(),
                format!("{:?}", r.kind),
            ))
        {
            return Err(invalid(
                "records",
                "the same invoice appears under more than one source; exclude the duplicate",
            ));
        }
        for s in [&r.taxable_amount, &r.cgst, &r.sgst, &r.igst, &r.cess] {
            if !s.is_empty() || r.reviewed {
                money(s)?;
            }
        }
        if !r.igst.is_empty()
            && money(&r.igst)? > Decimal::ZERO
            && ((!r.cgst.is_empty() && money(&r.cgst)? > Decimal::ZERO)
                || (!r.sgst.is_empty() && money(&r.sgst)? > Decimal::ZERO))
        {
            return Err(invalid("record", "review mixed IGST and CGST/SGST"));
        }
    }
    review::validate_statement(input)?;
    advance::validate(input)?;
    Ok(())
}
/// Only explicitly reviewed in-period rows contribute. Input tax is shown as
/// recorded tax, never eligible credit or net tax payable.
pub fn summarize(input: &SaveDraft, today: NaiveDate) -> Result<Value, CommandError> {
    validate(input)?;
    let start = period_start(&input.period)?;
    let mut issues=vec!["Review the prepared GSTR-1 and GSTR-3B sections, adjustments and portal values before filing."];
    if today.format("%Y-%m").to_string() <= input.period {
        issues.push("This month is still open or has not started. Add the remaining records after month end.");
    }
    if !input.registration_confirmed {
        issues.push("Confirm the business registration and GSTIN.");
    }
    if !input.sales_complete {
        issues.push("Confirm that all sales and sales credit notes are included.");
    }
    if !input.purchases_complete {
        issues.push("Confirm that all purchases and purchase credit notes are included.");
    }
    let mut sales = [Decimal::ZERO; 5];
    let mut purchases = [Decimal::ZERO; 5];
    let mut included = 0;
    let mut needs_review = 0;
    let mut outside = 0;
    for r in &input.records {
        if r.excluded {
            continue;
        }
        if !r.reviewed || review::amounts(r)?.is_none() || r.reverse_charge {
            needs_review += 1;
            continue;
        }
        if !r.document_date.starts_with(&input.period) {
            outside += 1;
            continue;
        }
        let sign = if matches!(r.kind, RecordKind::SaleCredit | RecordKind::PurchaseCredit) {
            -Decimal::ONE
        } else {
            Decimal::ONE
        };
        let target = if matches!(r.kind, RecordKind::Sale | RecordKind::SaleCredit) {
            &mut sales
        } else {
            &mut purchases
        };
        for (i, amount) in review::amounts(r)?
            .expect("checked reviewed valuation")
            .iter()
            .enumerate()
        {
            target[i] = target[i]
                .checked_add(*amount * sign)
                .ok_or_else(|| invalid("totals", "decimal overflow"))?;
        }
        included += 1;
    }
    if needs_review > 0 {
        issues.push("Review the highlighted documents before including their amounts.");
    }
    if outside > 0 {
        issues.push("Some documents belong to another month; review their return treatment.");
    }
    if included == 0 {
        issues.push("No reviewed documents are included. This does not establish a nil return.");
    }
    let totals = |a: [Decimal; 5]| json!({"taxable_amount":crate::render::format_money(&a[0]),"cgst":crate::render::format_money(&a[1]),"sgst":crate::render::format_money(&a[2]),"igst":crate::render::format_money(&a[3]),"cess":crate::render::format_money(&a[4])});
    let preparation = review::prepare(input)?;
    let mut result = json!({"status":"DRAFT","filing_available":false,"ready_to_file":false,"period_start":start.to_string(),"as_of":today.to_string(),"included":included,"needs_review":needs_review,"outside_period":outside,"issues":issues,"sales":totals(sales),"purchases":totals(purchases),"credit_eligible":null,"net_tax_payable":null});
    result["sections"] = preparation["sections"].clone();
    result["reconciliation"] = preparation["reconciliation"].clone();
    result["credit_candidate"] = preparation["credit_candidate"].clone();
    result["credit_eligible"] = preparation["credit_eligible"].clone();
    result["liability_before_credit"] = preparation["liability_before_credit"].clone();
    result["preparation_issues"] = preparation["issues"].clone();
    result["offline_export"] = review::offline_export(input)?;
    advance::apply(input, &mut result)?;
    Ok(result)
}
fn hash(v: &Value) -> String {
    digest::sha256(digest::canonical_json(v).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
/// Whose papers a draft is, as its row says it: a registration's id, or empty
/// for the period as a whole.
fn scope_of(registration: Option<Uuid>) -> String {
    registration.map(|r| r.to_string()).unwrap_or_default()
}

/// A draft of one registration names that registration's GSTIN.
async fn check_registration(
    tx: &DatabaseTransaction,
    input: &SaveDraft,
) -> Result<(), CommandError> {
    let Some(id) = &input.registration_id else {
        return Ok(());
    };
    let own = super::returns::registration(tx, id).await?;
    if own.gstin != input.gstin.trim().to_ascii_uppercase() {
        return Err(invalid(
            "gstin",
            "this is not the GSTIN of the registration these papers are for",
        ));
    }
    Ok(())
}

/// The draft of a period: of one registration, or of the period as a whole.
pub async fn get(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    period: &str,
    version: Option<i32>,
    registration: Option<Uuid>,
) -> Result<Option<Draft>, CommandError> {
    require_read(ctx)?;
    verify_execution_binding(tx, ctx).await?;
    period_start(period)?;
    if version.is_some_and(|v| v < 1) {
        return Err(invalid("version", "must be positive"));
    }
    let row=tx.query_one(Statement::from_sql_and_values(DbBackend::Postgres,
        "SELECT version,snapshot::text AS snapshot,snapshot_digest,created_at FROM gst_draft_revisions WHERE entity_id=$1::uuid AND period=$2 AND scope=$4 AND ($3::int IS NULL OR version=$3) ORDER BY version DESC LIMIT 1",
        [ctx.entity_id().to_string().into(),period.to_string().into(),version.into(),scope_of(registration).into()])).await?;
    row.map(|r| {
        let raw: String = r.try_get("", "snapshot")?;
        let value: Value = serde_json::from_str(&raw)
            .map_err(|_| CommandError::dependency("gst_snapshot_invalid"))?;
        let digest: String = r.try_get("", "snapshot_digest")?;
        if hash(&value) != digest {
            return Err(CommandError::dependency("gst_snapshot_digest_mismatch"));
        }
        let input: SaveDraft = serde_json::from_value(value.clone())
            .map_err(|_| CommandError::dependency("gst_snapshot_invalid"))?;
        let summary = summarize(&input, today_ist())?;
        Ok(Draft {
            entity_id: ctx.entity_id().to_string(),
            version: r.try_get("", "version")?,
            input,
            source_snapshot: value,
            snapshot_digest: digest,
            created_at: crate::render::format_utc_isoformat(r.try_get("", "created_at")?),
            summary,
        })
    })
    .transpose()
}
pub async fn save(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: SaveDraft,
) -> Result<Execution, CommandError> {
    if !ctx.has_scope("tax:write") {
        return Err(CommandError::forbidden("scope:tax:write"));
    }
    let payload = serde_json::to_value(&input).map_err(|_| invalid("draft", "invalid payload"))?;
    let env = CommandEnvelope {
        command_type: SAVE_OPERATION.into(),
        contract_version: 1,
        idempotency_key: key.into(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: Some(CommandTarget {
            resource_kind: "gst_draft".into(),
            resource_id: input.period.clone(),
            expected_version: Some(i64::from(input.expected_version)),
        }),
        payload: payload.clone(),
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    uow::execute(registry,ctx,env,move |tx,inv|Box::pin(async move {
        validate(&input)?;
        let anchor=tx.query_one(Statement::from_sql_and_values(DbBackend::Postgres,"SELECT entity_id FROM legal_entity_profile WHERE entity_id=$1::uuid FOR UPDATE",[inv.context.entity_id().to_string().into()])).await?;
        if anchor.is_none() {return Err(CommandError::not_found("legal_entity_profile",inv.context.entity_id()));}
        check_registration(tx,&input).await?;
        let scope=scope_of(input.registration_id);
        // Read under the same command lock; writes need no separate tax:read grant.
        let current=tx.query_one(Statement::from_sql_and_values(DbBackend::Postgres,"SELECT COALESCE(MAX(version),0) AS version FROM gst_draft_revisions WHERE entity_id=$1::uuid AND period=$2 AND scope=$3",[inv.context.entity_id().to_string().into(),input.period.clone().into(),scope.clone().into()])).await?.ok_or_else(||CommandError::dependency("gst_version_missing"))?;
        let current:i32=current.try_get("","version")?;
        if current!=input.expected_version {return Err(CommandError::version_conflict("gst_draft",&input.period));}
        let version=current+1;let digest=hash(&payload);
        tx.execute(Statement::from_sql_and_values(DbBackend::Postgres,"INSERT INTO gst_draft_revisions(entity_id,period,version,snapshot,snapshot_digest,created_by,command_id,scope) VALUES($1::uuid,$2,$3,$4::jsonb,$5,$6::uuid,$7::uuid,$8)",[inv.context.entity_id().to_string().into(),input.period.clone().into(),version.into(),payload.to_string().into(),digest.clone().into(),inv.context.principal().id().to_string().into(),inv.command_id.to_string().into(),scope.into()])).await?;
        Ok(uow::succeeded(json!({"period":input.period,"version":version,"snapshot_digest":digest,"summary":summarize(&input,today_ist())?}),vec![],vec![]))
    })).await
}

/// Data-only MCP schema; scope and execution authority remain server-resolved.
pub fn input_schema() -> Value {
    let mut schema = json!({"type":"object","additionalProperties":false,"required":["period","expected_version","business_name"],"properties":{
        "period":{"type":"string","pattern":"^[0-9]{4}-[0-9]{2}$"},"expected_version":{"type":"integer","minimum":0},"business_name":{"type":"string","maxLength":200},"registration_id":{"type":["string","null"],"format":"uuid"},"gstin":{"type":"string","maxLength":15},"registration_confirmed":{"type":"boolean"},"sales_complete":{"type":"boolean"},"purchases_complete":{"type":"boolean"},
        "records":{"type":"array","maxItems":MAX_ROWS,"items":{"type":"object","additionalProperties":false,"required":["source_ref","invoice_number","document_date","counterparty","kind","taxable_amount","cgst","sgst","igst","cess"],"properties":{
            "source_ref":{"type":"string","maxLength":512},"origin_ref":{"type":"string","maxLength":512},"invoice_number":{"type":"string","maxLength":100},"document_date":{"type":"string"},"counterparty":{"type":"string","maxLength":200},"kind":{"type":"string","enum":["SALE","PURCHASE","SALE_CREDIT","PURCHASE_CREDIT"]},"currency":{"type":"string","pattern":"^[A-Z]{3}$"},"reverse_charge":{"type":"boolean"},"taxable_amount":{"type":"string"},"cgst":{"type":"string"},"sgst":{"type":"string"},"igst":{"type":"string"},"cess":{"type":"string"},"reviewed":{"type":"boolean"},"excluded":{"type":"boolean"},"notes":{"type":"string","maxLength":1000}
        }}}
    }});
    review::extend_schema(&mut schema);
    advance::extend_schema(&mut schema);
    schema
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(kind: RecordKind, amount: &str) -> GstRecord {
        GstRecord {
            source_ref: "fixture:invoice".into(),
            origin_ref: String::new(),
            invoice_number: "INV1".into(),
            document_date: "2026-10-09".into(),
            counterparty: "Supplier".into(),
            kind,
            currency: "INR".into(),
            reverse_charge: false,
            taxable_amount: amount.into(),
            cgst: "0.0000".into(),
            sgst: "0.0000".into(),
            igst: "0.0000".into(),
            cess: "0.0000".into(),
            reviewed: true,
            excluded: false,
            notes: String::new(),
            counterparty_gstin: String::new(),
            place_of_supply: String::new(),
            invoice_value: String::new(),
            tax_rate: String::new(),
            outward_treatment: OutwardTreatment::default(),
            purchase_category: PurchaseCategory::default(),
            itc_eligibility: ItcEligibility::default(),
            itc_conditions: ItcConditions::default(),
            inr_valuation: None,
            rcm_tax_paid: false,
            rcm_payment_ref: String::new(),
        }
    }
    fn input(records: Vec<GstRecord>) -> SaveDraft {
        SaveDraft {
            period: "2026-10".into(),
            expected_version: 0,
            business_name: "Fixture company".into(),
            registration_id: None,
            gstin: String::new(),
            registration_confirmed: false,
            sales_complete: false,
            purchases_complete: false,
            records,
            gstr2b: None,
            advances: vec![],
        }
    }
    #[test]
    fn invalid_dates_precision_and_mixed_taxes_fail_closed() {
        assert!(period_start("2026-13").is_err());
        for bad in [
            "1.00001",
            "-1",
            "NaN",
            "1e3",
            " 1",
            "1000000000000000000000000",
        ] {
            assert!(money(bad).is_err(), "{bad}");
        }
        let mut r = record(RecordKind::Purchase, "100");
        r.cgst = "9".into();
        r.igst = "18".into();
        assert!(validate(&input(vec![r])).is_err());
    }
    #[test]
    fn duplicate_sources_cannot_inflate_totals() {
        let r = record(RecordKind::Sale, "100");
        assert!(validate(&input(vec![r.clone(), r])).is_err());
    }
    #[test]
    fn unreviewed_outside_period_and_excluded_do_not_count_or_establish_nil() {
        let mut a = record(RecordKind::Purchase, "100");
        a.reviewed = false;
        let mut b = a.clone();
        b.invoice_number = "other".into();
        b.document_date = "2026-09-30".into();
        b.reviewed = true;
        let mut c = a.clone();
        c.invoice_number = "excluded".into();
        c.excluded = true;
        let result = summarize(
            &input(vec![a, b, c]),
            NaiveDate::from_ymd_opt(2026, 10, 29).unwrap(),
        )
        .unwrap();
        assert_eq!(result["included"], 0);
        assert_eq!(result["needs_review"], 1);
        assert_eq!(result["outside_period"], 1);
        assert_eq!(result["purchases"]["taxable_amount"], "0.0000");
        assert_eq!(result["ready_to_file"], false);
        assert!(result["credit_eligible"].is_null());
    }
    #[test]
    fn gstin_check_digit_is_validated_without_claiming_registration_status() {
        assert!(valid_gstin("06AAACM5586C1ZL"));
        assert!(!valid_gstin("06AAACM5586C1ZA"));
        assert!(!valid_gstin("99OTHER"));
    }
    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config { cases: 100, ..proptest::test_runner::Config::default() })]
        /// Property 1: Exact reviewed totals and credit reversals. Validates: Requirements 2.1, 2.2.
        #[test]
        fn exact_reviewed_totals_and_credit_reversals(units in 0i64..1_000_000_000) {
            let amount=crate::render::format_money(&Decimal::new(units,4));
            let sale=record(RecordKind::Sale,&amount);let credit=record(RecordKind::SaleCredit,&amount);
            let draft=input(vec![sale,credit]);let result=summarize(&draft,NaiveDate::from_ymd_opt(2026,11,1).unwrap()).unwrap();
            proptest::prop_assert_eq!(&result["sales"]["taxable_amount"],&json!("0.0000"));
            proptest::prop_assert_eq!(&result["ready_to_file"],&json!(false));
        }
    }
}
