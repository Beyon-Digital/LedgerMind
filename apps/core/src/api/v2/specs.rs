//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::api::v2::wire::{self, ApiErr, ParseEnum};

use crate::api::v2::wire::{
    bool_field, date_field, datetime_field, dec_field, dec_opt_field, decimal_field, enum_field,
    i32_field, i64_field, list_field, money_field, naive_date_field, opt_bool_field,
    opt_date_field, opt_datetime_field, opt_decimal_field, opt_enum_field, opt_i32_field,
    opt_i64_field, opt_list_field, opt_money_field, opt_naive_date_field, opt_string_field,
    opt_string_map_field, opt_uuid_field, opt_uuid_map_field, opt_value_field, string_field,
    string_map_field, uuid_field, uuid_map_field, value_field,
};

use crate::api::v2::wire::{
    bool_v, date_v, dec_v, dt_v, enum_v, i32_v, i64_v, money_v, naive_date_v, str_v, uuid_v, val_v,
};

impl ParseEnum for crate::finance::banking::types::AccountStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        [
            crate::finance::banking::types::AccountStatus::Active,
            crate::finance::banking::types::AccountStatus::Closed,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::banking::types::Connector {
    fn parse_wire(s: &str) -> Option<Self> {
        [
            crate::finance::banking::types::Connector::Csv,
            crate::finance::banking::types::Connector::Ofx,
            crate::finance::banking::types::Connector::Qfx,
            crate::finance::banking::types::Connector::Mt940,
            crate::finance::banking::types::Connector::Camt053,
            crate::finance::banking::types::Connector::Manual,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::banking::types::ImportSourceKind {
    fn parse_wire(s: &str) -> Option<Self> {
        [
            crate::finance::banking::types::ImportSourceKind::Csv,
            crate::finance::banking::types::ImportSourceKind::Ofx,
            crate::finance::banking::types::ImportSourceKind::Qfx,
            crate::finance::banking::types::ImportSourceKind::Mt940,
            crate::finance::banking::types::ImportSourceKind::Camt053,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::banking::types::PostingRole {
    fn parse_wire(s: &str) -> Option<Self> {
        [
            crate::finance::banking::types::PostingRole::Ledger,
            crate::finance::banking::types::PostingRole::Clearing,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::close::types::CheckKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::close::types::CheckKind::parse(s)
    }
}

impl ParseEnum for crate::finance::close::types::CheckLevel {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::close::types::CheckLevel::parse(s)
    }
}

impl ParseEnum for crate::finance::close::types::DefinitionStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::close::types::DefinitionStatus::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::documents::types::DocumentKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::documents::types::DocumentKind::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::documents::types::FiscalProfile {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::documents::types::FiscalProfile::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::documents::types::FulfillmentState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::documents::types::FulfillmentState::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::documents::types::NumberingScope {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::documents::types::NumberingScope::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::AccountRole {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::AccountRole::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::AddressKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::AddressKind::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::BeneficiaryStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::BeneficiaryStatus::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::CatalogItemKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::CatalogItemKind::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::ChannelKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::ChannelKind::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::PartyKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::PartyKind::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::PartyRoleKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::PartyRoleKind::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::PartyStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::PartyStatus::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::TaxTreatment {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::TaxTreatment::parse(s)
    }
}

impl ParseEnum for crate::finance::commercial::master_data::types::UomDimension {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::commercial::master_data::types::UomDimension::parse(s)
    }
}

impl ParseEnum for crate::finance::consolidation::types::MemberStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::consolidation::types::MemberStatus::parse(s)
    }
}

impl ParseEnum for crate::finance::controls::types::ControlSource {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::controls::types::ControlSource::parse(s)
    }
}

impl ParseEnum for crate::finance::controls::types::FindingState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::controls::types::FindingState::parse(s)
    }
}

impl ParseEnum for crate::finance::controls::types::Severity {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::controls::types::Severity::parse(s)
    }
}

impl ParseEnum for crate::finance::copilot::enterprise::ActionKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::copilot::enterprise::ActionKind::parse(s)
    }
}

impl ParseEnum for crate::finance::copilot::enterprise::ApprovalMode {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::copilot::enterprise::ApprovalMode::parse(s)
    }
}

impl ParseEnum for crate::finance::copilot::enterprise::AutomationState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::copilot::enterprise::AutomationState::parse(s)
    }
}

impl ParseEnum for crate::finance::copilot::enterprise::EvalCaseKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::copilot::enterprise::EvalCaseKind::parse(s)
    }
}

impl ParseEnum for crate::finance::copilot::enterprise::EvalProvenance {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::copilot::enterprise::EvalProvenance::parse(s)
    }
}

impl ParseEnum for crate::finance::copilot::enterprise::ScheduleKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::copilot::enterprise::ScheduleKind::parse(s)
    }
}

impl ParseEnum for crate::finance::evidence::types::EncryptionStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::evidence::types::EncryptionStatus::parse(s).ok()
    }
}

impl ParseEnum for crate::finance::evidence::types::ExtractionStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::evidence::types::ExtractionStatus::parse(s).ok()
    }
}

impl ParseEnum for crate::finance::evidence::types::LinkKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::evidence::types::LinkKind::parse(s).ok()
    }
}

impl ParseEnum for crate::finance::evidence::types::OriginChannel {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::evidence::types::OriginChannel::parse(s).ok()
    }
}

impl ParseEnum for crate::finance::evidence::types::RetentionClass {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::evidence::types::RetentionClass::parse(s).ok()
    }
}

impl ParseEnum for crate::finance::evidence::types::ReviewDecision {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::evidence::types::ReviewDecision::parse(s).ok()
    }
}

impl ParseEnum for crate::finance::evidence::types::TargetKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::evidence::types::TargetKind::parse(s).ok()
    }
}

impl ParseEnum for crate::finance::expenses::types::PaidBy {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::expenses::types::PaidBy::parse(s)
    }
}

impl ParseEnum for crate::finance::expenses::types::RateKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::expenses::types::RateKind::parse(s)
    }
}

impl ParseEnum for crate::finance::extensions::types::ActivationScope {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::extensions::types::ActivationScope::parse(s)
    }
}

impl ParseEnum for crate::finance::extensions::types::ConfigRowKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::extensions::types::ConfigRowKind::parse(s)
    }
}

impl ParseEnum for crate::finance::integrations::document_delivery::types::DeliveryChannel {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::integrations::document_delivery::types::DeliveryChannel::parse(s)
    }
}

impl ParseEnum for crate::finance::inventory::types::AdjustmentKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::inventory::types::AdjustmentKind::parse(s)
    }
}

impl ParseEnum for crate::finance::inventory::types::ReservationState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::inventory::types::ReservationState::parse(s)
    }
}

impl ParseEnum for crate::finance::inventory::types::SourceDocumentKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::inventory::types::SourceDocumentKind::parse(s)
    }
}

impl ParseEnum for crate::finance::inventory::types::TransferState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::inventory::types::TransferState::parse(s)
    }
}

impl ParseEnum for crate::finance::payables::types::BillLifecycle {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::payables::types::BillLifecycle::parse(s)
    }
}

impl ParseEnum for crate::finance::payables::types::HoldState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::payables::types::HoldState::parse(s)
    }
}

impl ParseEnum for crate::finance::payables::types::OpenItemLifecycle {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::payables::types::OpenItemLifecycle::parse(s)
    }
}

impl ParseEnum for crate::finance::procurement::matching::types::MatchMode {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::procurement::matching::types::MatchMode::parse(s)
    }
}

impl ParseEnum for crate::finance::procurement::types::ReceiptDocKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::procurement::types::ReceiptDocKind::parse(s)
    }
}

impl ParseEnum for crate::finance::projects::types::WipEvaluationKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::projects::types::WipEvaluationKind::parse(s)
    }
}

impl ParseEnum for crate::finance::receivables::types::DisputeState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::receivables::types::DisputeState::parse(s)
    }
}

impl ParseEnum for crate::finance::receivables::types::OpenItemLifecycle {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::receivables::types::OpenItemLifecycle::parse(s)
    }
}

impl ParseEnum for crate::finance::receivables::types::SettlementKind {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::receivables::types::SettlementKind::parse(s)
    }
}

impl ParseEnum for crate::finance::reconciliation::service::types::AdjustmentKind {
    fn parse_wire(s: &str) -> Option<Self> {
        [
            crate::finance::reconciliation::service::types::AdjustmentKind::Fee,
            crate::finance::reconciliation::service::types::AdjustmentKind::FxDifference,
            crate::finance::reconciliation::service::types::AdjustmentKind::Rounding,
            crate::finance::reconciliation::service::types::AdjustmentKind::Transfer,
            crate::finance::reconciliation::service::types::AdjustmentKind::Other,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::settlements::types::IntentConnector {
    fn parse_wire(s: &str) -> Option<Self> {
        [
            crate::finance::settlements::types::IntentConnector::Live,
            crate::finance::settlements::types::IntentConnector::Sandbox,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::settlements::types::PaidBy {
    fn parse_wire(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::settlements::types::PaymentChannel {
    fn parse_wire(s: &str) -> Option<Self> {
        [
            crate::finance::settlements::types::PaymentChannel::Manual,
            crate::finance::settlements::types::PaymentChannel::Api,
            crate::finance::settlements::types::PaymentChannel::BankImport,
            crate::finance::settlements::types::PaymentChannel::Provider,
            crate::finance::settlements::types::PaymentChannel::Edi,
            crate::finance::settlements::types::PaymentChannel::Portal,
            crate::finance::settlements::types::PaymentChannel::Sandbox,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

impl ParseEnum for crate::finance::workflow::types::ApprovalState {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::workflow::types::ApprovalState::parse(s)
    }
}

impl ParseEnum for crate::finance::workflow::types::ApprovalStepDecision {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::workflow::types::ApprovalStepDecision::parse(s)
    }
}

impl ParseEnum for crate::finance::workflow::types::PolicyEffect {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::workflow::types::PolicyEffect::parse(s)
    }
}

impl ParseEnum for crate::finance::workflow::types::PreviewStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::workflow::types::PreviewStatus::parse(s)
    }
}

impl ParseEnum for crate::finance::workflow::types::WorkItemStatus {
    fn parse_wire(s: &str) -> Option<Self> {
        crate::finance::workflow::types::WorkItemStatus::parse(s)
    }
}

/// workspaces::Preferences — provision-company input (outside finance/).
pub fn decode_preferences_v(v: &Value) -> Result<crate::workspaces::Preferences, ApiErr> {
    Ok(crate::workspaces::Preferences {
        base_currency: string_field(v, "base_currency")?,
        country: string_field(v, "country")?,
        fiscal_year_start_month: i32_field(v, "fiscal_year_start_month")?,
        business_type: string_field(v, "business_type")?,
    })
}
#[allow(dead_code)]
pub fn decode_preferences(c: &wire::Cmd<'_>) -> Result<crate::workspaces::Preferences, ApiErr> {
    decode_preferences_v(c.payload)
}

/// identity::provisioning::OrganizationTarget — {kind:"new",name} | {kind:"existing",organization_id}.
pub fn decode_organizationtarget_v(
    v: &Value,
) -> Result<crate::finance::identity::provisioning::OrganizationTarget, ApiErr> {
    use crate::finance::identity::provisioning::OrganizationTarget as T;
    let kind = string_field(v, "kind")?;
    match kind.as_str() {
        "new" => Ok(T::New {
            name: string_field(v, "name")?,
        }),
        "existing" => Ok(T::Existing {
            organization_id: uuid_field(v, "organization_id")?,
        }),
        _ => Err(ApiErr::invalid_field(
            "kind",
            "unknown_variant:new|existing",
        )),
    }
}
#[allow(dead_code)]
pub fn decode_organizationtarget(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::identity::provisioning::OrganizationTarget, ApiErr> {
    decode_organizationtarget_v(c.payload)
}

/// posting::plan::JournalPosting — the journal.post wire shape.
pub fn decode_journalposting_v(
    v: &Value,
) -> Result<crate::finance::posting::plan::JournalPosting, ApiErr> {
    use crate::finance::commands::envelope::SourceRef;
    use crate::finance::posting::plan::{JournalPosting, PostingLine};
    let lines = list_field(v, "lines", |x| -> Result<PostingLine, ApiErr> {
        Ok(PostingLine {
            account_number: string_field(x, "account_number")?,
            debit: string_field(x, "debit")?,
            credit: string_field(x, "credit")?,
            currency: opt_string_field(x, "currency")?,
            dimension_set_id: opt_uuid_field(x, "dimension_set_id")?,
            tax: opt_value_field(x, "tax")?,
        })
    })?;
    let source_refs = opt_list_field(v, "source_refs", |x| -> Result<SourceRef, ApiErr> {
        Ok(SourceRef {
            kind: string_field(x, "kind")?,
            id: string_field(x, "id")?,
            version: opt_string_field(x, "version")?,
        })
    })?
    .unwrap_or_default();
    Ok(JournalPosting {
        idempotency_key: string_field(v, "idempotency_key")?,
        book_id: opt_uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        description: string_field(v, "description")?,
        lines,
        source_refs,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
        claim_id: opt_uuid_field(v, "claim_id")?,
    })
}

/// `journal.reverse` payload: the journal, and optionally a date in an open
/// period and a description. The command's idempotency key is the request's.
pub fn decode_journal_reverse(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::posting::ReverseJournal, ApiErr> {
    Ok(crate::finance::posting::ReverseJournal {
        idempotency_key: c.key().to_string(),
        journal_id: c.uuid("journal_id")?,
        accounting_date: c.opt_date("accounting_date")?,
        description: c.opt_string("description")?,
        correlation_id: None,
        causation_id: None,
    })
}

pub fn decode_newautomation_v(
    v: &Value,
) -> Result<crate::finance::copilot::enterprise::NewAutomation, ApiErr> {
    Ok(crate::finance::copilot::enterprise::NewAutomation {
        name: string_field(v, "name")?,
        profile_id: string_field(v, "profile_id")?,
        worker_principal_id: opt_uuid_field(v, "worker_principal_id")?,
        book_id: opt_uuid_field(v, "book_id")?,
        schedule_kind: enum_field::<crate::finance::copilot::enterprise::ScheduleKind>(
            v,
            "schedule_kind",
        )?,
        schedule: value_field(v, "schedule")?,
        action_kind: enum_field::<crate::finance::copilot::enterprise::ActionKind>(
            v,
            "action_kind",
        )?,
        action: value_field(v, "action")?,
        approval_mode: enum_field::<crate::finance::copilot::enterprise::ApprovalMode>(
            v,
            "approval_mode",
        )?,
        max_runs: i32_field(v, "max_runs")?,
    })
}

#[allow(dead_code)]
pub fn decode_newautomation(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::copilot::enterprise::NewAutomation, ApiErr> {
    decode_newautomation_v(c.payload)
}

pub fn decode_newevaldataset_v(
    v: &Value,
) -> Result<crate::finance::copilot::enterprise::NewEvalDataset, ApiErr> {
    Ok(crate::finance::copilot::enterprise::NewEvalDataset {
        name: string_field(v, "name")?,
        provenance: enum_field::<crate::finance::copilot::enterprise::EvalProvenance>(
            v,
            "provenance",
        )?,
        fixture_hash: string_field(v, "fixture_hash")?,
        approved_by_kind: string_field(v, "approved_by_kind")?,
        approved_by_id: string_field(v, "approved_by_id")?,
        notes: opt_string_field(v, "notes")?,
        cases: list_field(v, "cases", decode_newevalcase_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_newevaldataset(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::copilot::enterprise::NewEvalDataset, ApiErr> {
    decode_newevaldataset_v(c.payload)
}

pub fn decode_newevalcase_v(
    v: &Value,
) -> Result<crate::finance::copilot::enterprise::NewEvalCase, ApiErr> {
    Ok(crate::finance::copilot::enterprise::NewEvalCase {
        case_key: string_field(v, "case_key")?,
        kind: enum_field::<crate::finance::copilot::enterprise::EvalCaseKind>(v, "kind")?,
        spec: value_field(v, "spec")?,
    })
}

#[allow(dead_code)]
pub fn decode_newevalcase(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::copilot::enterprise::NewEvalCase, ApiErr> {
    decode_newevalcase_v(c.payload)
}

pub fn decode_newevalrun_v(
    v: &Value,
) -> Result<crate::finance::copilot::enterprise::NewEvalRun, ApiErr> {
    Ok(crate::finance::copilot::enterprise::NewEvalRun {
        dataset_id: uuid_field(v, "dataset_id")?,
        profile_id: opt_string_field(v, "profile_id")?,
        provider: string_field(v, "provider")?,
        model: string_field(v, "model")?,
        max_cost_micros: i64_field(v, "max_cost_micros")?,
        max_tokens: i64_field(v, "max_tokens")?,
        max_cases: i32_field(v, "max_cases")?,
    })
}

#[allow(dead_code)]
pub fn decode_newevalrun(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::copilot::enterprise::NewEvalRun, ApiErr> {
    decode_newevalrun_v(c.payload)
}

pub fn decode_newmemorynote_v(
    v: &Value,
) -> Result<crate::finance::copilot::grounding::types::NewMemoryNote, ApiErr> {
    Ok(crate::finance::copilot::grounding::types::NewMemoryNote {
        scope: string_field(v, "scope")?,
        summary: string_field(v, "summary")?,
        sources: list_field(v, "sources", decode_memorysource_v)?,
        supersedes: opt_uuid_field(v, "supersedes")?,
        received_at: opt_datetime_field(v, "received_at")?,
    })
}

#[allow(dead_code)]
pub fn decode_newmemorynote(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::copilot::grounding::types::NewMemoryNote, ApiErr> {
    decode_newmemorynote_v(c.payload)
}

/// `agent.memory.forget` payload: the note and the version the caller saw.
pub fn decode_memory_forget(c: &wire::Cmd<'_>) -> Result<(Uuid, i32), ApiErr> {
    let v = c.payload;
    let expected = opt_i32_field(v, "expected_version")?
        .ok_or_else(|| ApiErr::invalid("expected_version is required"))?;
    Ok((uuid_field(v, "evidence_id")?, expected))
}

pub fn decode_memorysource_v(
    v: &Value,
) -> Result<crate::finance::copilot::grounding::types::MemorySource, ApiErr> {
    Ok(crate::finance::copilot::grounding::types::MemorySource {
        target_kind: enum_field::<crate::finance::evidence::types::TargetKind>(v, "target_kind")?,
        target_id: uuid_field(v, "target_id")?,
        effect_index: opt_i32_field(v, "effect_index")?,
    })
}

#[allow(dead_code)]
pub fn decode_memorysource(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::copilot::grounding::types::MemorySource, ApiErr> {
    decode_memorysource_v(c.payload)
}

pub fn decode_capitalizespec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::CapitalizeSpec, ApiErr> {
    Ok(crate::finance::assets::types::CapitalizeSpec {
        asset_id: uuid_field(v, "asset_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        clearing_account: string_field(v, "clearing_account")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_capitalizespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::CapitalizeSpec, ApiErr> {
    decode_capitalizespec_v(c.payload)
}

pub fn decode_disposespec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::DisposeSpec, ApiErr> {
    Ok(crate::finance::assets::types::DisposeSpec {
        asset_id: uuid_field(v, "asset_id")?,
        disposal_date: date_field(v, "disposal_date")?,
        proceeds: string_field(v, "proceeds")?,
        proceeds_account: string_field(v, "proceeds_account")?,
        gain_loss_account: string_field(v, "gain_loss_account")?,
        approval_id: uuid_field(v, "approval_id")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_disposespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::DisposeSpec, ApiErr> {
    decode_disposespec_v(c.payload)
}

pub fn decode_impairspec_v(v: &Value) -> Result<crate::finance::assets::types::ImpairSpec, ApiErr> {
    Ok(crate::finance::assets::types::ImpairSpec {
        asset_id: uuid_field(v, "asset_id")?,
        amount: string_field(v, "amount")?,
        accounting_date: date_field(v, "accounting_date")?,
        loss_account: string_field(v, "loss_account")?,
        approval_id: uuid_field(v, "approval_id")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        reason: string_field(v, "reason")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_impairspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::ImpairSpec, ApiErr> {
    decode_impairspec_v(c.payload)
}

pub fn decode_assetregisterspec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::AssetRegisterSpec, ApiErr> {
    Ok(crate::finance::assets::types::AssetRegisterSpec {
        code: string_field(v, "code")?,
        description: string_field(v, "description")?,
        asset_class: string_field(v, "asset_class")?,
        acquisition_source_kind: string_field(v, "acquisition_source_kind")?,
        acquisition_source_id: string_field(v, "acquisition_source_id")?,
        acquisition_date: date_field(v, "acquisition_date")?,
        capitalization_date: date_field(v, "capitalization_date")?,
        location: string_field(v, "location")?,
        custodian: string_field(v, "custodian")?,
        cost: string_field(v, "cost")?,
        residual_value: string_field(v, "residual_value")?,
        currency: string_field(v, "currency")?,
        useful_life_months: i32_field(v, "useful_life_months")?,
        method: string_field(v, "method")?,
        asset_account: string_field(v, "asset_account")?,
        expense_account: string_field(v, "expense_account")?,
        acc_dep_account: string_field(v, "acc_dep_account")?,
        components: list_field(v, "components", decode_componentspec_v)?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_assetregisterspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::AssetRegisterSpec, ApiErr> {
    decode_assetregisterspec_v(c.payload)
}

pub fn decode_componentspec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::ComponentSpec, ApiErr> {
    Ok(crate::finance::assets::types::ComponentSpec {
        code: string_field(v, "code")?,
        description: string_field(v, "description")?,
        cost: string_field(v, "cost")?,
        residual_value: string_field(v, "residual_value")?,
        useful_life_months: i32_field(v, "useful_life_months")?,
    })
}

#[allow(dead_code)]
pub fn decode_componentspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::ComponentSpec, ApiErr> {
    decode_componentspec_v(c.payload)
}

pub fn decode_deferralspec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::DeferralSpec, ApiErr> {
    Ok(crate::finance::assets::types::DeferralSpec {
        kind: string_field(v, "kind")?,
        code: string_field(v, "code")?,
        description: string_field(v, "description")?,
        source_kind: string_field(v, "source_kind")?,
        source_id: string_field(v, "source_id")?,
        total_amount: string_field(v, "total_amount")?,
        currency: string_field(v, "currency")?,
        start_date: date_field(v, "start_date")?,
        period_months: i32_field(v, "period_months")?,
        allocation_basis: string_field(v, "allocation_basis")?,
        balance_account: string_field(v, "balance_account")?,
        expense_account: string_field(v, "expense_account")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_deferralspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::DeferralSpec, ApiErr> {
    decode_deferralspec_v(c.payload)
}

pub fn decode_settlespec_v(v: &Value) -> Result<crate::finance::assets::types::SettleSpec, ApiErr> {
    Ok(crate::finance::assets::types::SettleSpec {
        deferral_id: uuid_field(v, "deferral_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        contra_account: string_field(v, "contra_account")?,
        approval_id: uuid_field(v, "approval_id")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        reason: string_field(v, "reason")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_settlespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::SettleSpec, ApiErr> {
    decode_settlespec_v(c.payload)
}

pub fn decode_leaseactivatespec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::LeaseActivateSpec, ApiErr> {
    Ok(crate::finance::assets::types::LeaseActivateSpec {
        lease_id: uuid_field(v, "lease_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_leaseactivatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::LeaseActivateSpec, ApiErr> {
    decode_leaseactivatespec_v(c.payload)
}

pub fn decode_leaseprofilespec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::LeaseProfileSpec, ApiErr> {
    Ok(crate::finance::assets::types::LeaseProfileSpec {
        code: string_field(v, "code")?,
        adapter: string_field(v, "adapter")?,
        capabilities: value_field(v, "capabilities")?,
        description: string_field(v, "description")?,
    })
}

#[allow(dead_code)]
pub fn decode_leaseprofilespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::LeaseProfileSpec, ApiErr> {
    decode_leaseprofilespec_v(c.payload)
}

pub fn decode_leaseprofileenablespec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::LeaseProfileEnableSpec, ApiErr> {
    Ok(crate::finance::assets::types::LeaseProfileEnableSpec {
        profile_id: uuid_field(v, "profile_id")?,
        review_evidence_ref: string_field(v, "review_evidence_ref")?,
        review_digest: string_field(v, "review_digest")?,
        approval_id: uuid_field(v, "approval_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_leaseprofileenablespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::LeaseProfileEnableSpec, ApiErr> {
    decode_leaseprofileenablespec_v(c.payload)
}

pub fn decode_leasespec_v(v: &Value) -> Result<crate::finance::assets::types::LeaseSpec, ApiErr> {
    Ok(crate::finance::assets::types::LeaseSpec {
        code: string_field(v, "code")?,
        description: string_field(v, "description")?,
        lessor: string_field(v, "lessor")?,
        contract_ref: string_field(v, "contract_ref")?,
        commencement_date: date_field(v, "commencement_date")?,
        term_months: i32_field(v, "term_months")?,
        payment_amount: string_field(v, "payment_amount")?,
        payment_frequency_months: i32_field(v, "payment_frequency_months")?,
        discount_rate: string_field(v, "discount_rate")?,
        currency: string_field(v, "currency")?,
        features: value_field(v, "features")?,
        profile_id: opt_uuid_field(v, "profile_id")?,
        expense_account: string_field(v, "expense_account")?,
        liability_account: string_field(v, "liability_account")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_leasespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::LeaseSpec, ApiErr> {
    decode_leasespec_v(c.payload)
}

pub fn decode_occurrencepostspec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::OccurrencePostSpec, ApiErr> {
    Ok(crate::finance::assets::types::OccurrencePostSpec {
        occurrence_id: uuid_field(v, "occurrence_id")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_occurrencepostspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::OccurrencePostSpec, ApiErr> {
    decode_occurrencepostspec_v(c.payload)
}

pub fn decode_postduespec_v(
    v: &Value,
) -> Result<crate::finance::assets::types::PostDueSpec, ApiErr> {
    Ok(crate::finance::assets::types::PostDueSpec {
        schedule_id: uuid_field(v, "schedule_id")?,
        through_date: date_field(v, "through_date")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_postduespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::PostDueSpec, ApiErr> {
    decode_postduespec_v(c.payload)
}

pub fn decode_revisespec_v(v: &Value) -> Result<crate::finance::assets::types::ReviseSpec, ApiErr> {
    Ok(crate::finance::assets::types::ReviseSpec {
        schedule_id: uuid_field(v, "schedule_id")?,
        approval_id: uuid_field(v, "approval_id")?,
        residual_value: opt_string_field(v, "residual_value")?,
        remaining_months: opt_i32_field(v, "remaining_months")?,
        total_amount: opt_string_field(v, "total_amount")?,
        debit_account: opt_string_field(v, "debit_account")?,
        credit_account: opt_string_field(v, "credit_account")?,
        effective_from: date_field(v, "effective_from")?,
        reason: string_field(v, "reason")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_revisespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::assets::types::ReviseSpec, ApiErr> {
    decode_revisespec_v(c.payload)
}

pub fn decode_bankaccountspec_v(
    v: &Value,
) -> Result<crate::finance::banking::types::BankAccountSpec, ApiErr> {
    Ok(crate::finance::banking::types::BankAccountSpec {
        account_key: string_field(v, "account_key")?,
        display_name: string_field(v, "display_name")?,
        institution: opt_string_field(v, "institution")?,
        currency: string_field(v, "currency")?,
        external_ref_masked: string_field(v, "external_ref_masked")?,
        connector: enum_field::<crate::finance::banking::types::Connector>(v, "connector")?,
        posting_role: enum_field::<crate::finance::banking::types::PostingRole>(v, "posting_role")?,
        ledger_account_id: opt_uuid_field(v, "ledger_account_id")?,
        clearing_account_id: opt_uuid_field(v, "clearing_account_id")?,
        party_id: opt_uuid_field(v, "party_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_bankaccountspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::banking::types::BankAccountSpec, ApiErr> {
    decode_bankaccountspec_v(c.payload)
}

pub fn decode_bankaccountupdatespec_v(
    v: &Value,
) -> Result<crate::finance::banking::types::BankAccountUpdateSpec, ApiErr> {
    Ok(crate::finance::banking::types::BankAccountUpdateSpec {
        bank_account_id: uuid_field(v, "bank_account_id")?,
        expected_version: i64_field(v, "expected_version")?,
        display_name: opt_string_field(v, "display_name")?,
        institution: opt_string_field(v, "institution")?,
        ledger_account_id: opt_uuid_field(v, "ledger_account_id")?,
        clearing_account_id: opt_uuid_field(v, "clearing_account_id")?,
        party_id: opt_uuid_field(v, "party_id")?,
        status: opt_enum_field::<crate::finance::banking::types::AccountStatus>(v, "status")?,
    })
}

#[allow(dead_code)]
pub fn decode_bankaccountupdatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::banking::types::BankAccountUpdateSpec, ApiErr> {
    decode_bankaccountupdatespec_v(c.payload)
}

pub fn decode_importstagespec_v(
    v: &Value,
) -> Result<crate::finance::banking::types::ImportStageSpec, ApiErr> {
    Ok(crate::finance::banking::types::ImportStageSpec {
        bank_account_id: uuid_field(v, "bank_account_id")?,
        source_kind: enum_field::<crate::finance::banking::types::ImportSourceKind>(
            v,
            "source_kind",
        )?,
        source_name: string_field(v, "source_name")?,
        content: decode_import_content_v(v)?,
        parser_name: string_field(v, "parser_name")?,
        parser_version: i32_field(v, "parser_version")?,
        mapping: value_field(v, "mapping")?,
        review: opt_bool_field(v, "review")?.unwrap_or(false),
    })
}

/// Inline `content` for `banking.import.stage` — an optional byte list
/// bounded by `MAX_INLINE_CONTENT_BYTES` (this op's own limit, not the
/// generic `MAX_BATCH_ITEMS` collection cap). Absent/empty means the
/// caller stages by `evidence_id` instead; both bounds stay fail-closed
/// and explicit — no silent truncation.
fn decode_import_content_v(v: &Value) -> Result<Vec<u8>, ApiErr> {
    const FIELD: &str = "content";
    const CAP: usize = crate::finance::banking::types::MAX_INLINE_CONTENT_BYTES;
    let items = match v.get(FIELD) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        _ => return Err(ApiErr::invalid_field(FIELD, "expected_array")),
    };
    if items.len() > CAP {
        return Err(ApiErr::invalid_field(
            FIELD,
            format!("inline_too_large:max:{CAP}"),
        ));
    }
    items
        .iter()
        .map(|item| {
            i64_v(item)
                .and_then(|n| {
                    u8::try_from(n).map_err(|_| ApiErr::invalid_field(FIELD, "int_range"))
                })
                .map_err(|e| e.field(FIELD))
        })
        .collect()
}

#[allow(dead_code)]
pub fn decode_importstagespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::banking::types::ImportStageSpec, ApiErr> {
    decode_importstagespec_v(c.payload)
}

pub fn decode_books_types_adjustmentspec_v(
    v: &Value,
) -> Result<crate::finance::books::types::AdjustmentSpec, ApiErr> {
    Ok(crate::finance::books::types::AdjustmentSpec {
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        description: string_field(v, "description")?,
        lines: list_field(v, "lines", decode_books_types_sourceline_v)?,
        source_kind: opt_string_field(v, "source_kind")?,
        source_id: opt_string_field(v, "source_id")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_books_types_adjustmentspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::AdjustmentSpec, ApiErr> {
    decode_books_types_adjustmentspec_v(c.payload)
}

pub fn decode_books_types_sourceline_v(
    v: &Value,
) -> Result<crate::finance::books::types::SourceLine, ApiErr> {
    Ok(crate::finance::books::types::SourceLine {
        account_number: string_field(v, "account_number")?,
        debit: string_field(v, "debit")?,
        credit: string_field(v, "credit")?,
        dimension_set_id: opt_uuid_field(v, "dimension_set_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_books_types_sourceline(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::SourceLine, ApiErr> {
    decode_books_types_sourceline_v(c.payload)
}

pub fn decode_batchspec_v(v: &Value) -> Result<crate::finance::books::types::BatchSpec, ApiErr> {
    Ok(crate::finance::books::types::BatchSpec {
        source_kind: string_field(v, "source_kind")?,
        source_id: string_field(v, "source_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        description: string_field(v, "description")?,
        source_currency: string_field(v, "source_currency")?,
        source_lines: list_field(v, "source_lines", decode_books_types_sourceline_v)?,
        treatment_map_id: opt_uuid_field(v, "treatment_map_id")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        adjustment_lines: uuid_map_field(
            v,
            "adjustment_lines",
            |x: &Value| -> Result<Vec<_>, ApiErr> {
                match x {
                    Value::Array(items) => items
                        .iter()
                        .map(|x| decode_books_types_sourceline_v(x))
                        .collect::<Result<Vec<_>, _>>(),
                    _ => Err(ApiErr::invalid("expected_array")),
                }
            },
        )?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_batchspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::BatchSpec, ApiErr> {
    decode_batchspec_v(c.payload)
}

pub fn decode_initializespec_v(
    v: &Value,
) -> Result<crate::finance::books::types::InitializeSpec, ApiErr> {
    Ok(crate::finance::books::types::InitializeSpec {
        book_id: uuid_field(v, "book_id")?,
        procedure: string_field(v, "procedure")?,
        procedure_version: string_field(v, "procedure_version")?,
        source_ref: string_field(v, "source_ref")?,
        opening_date: date_field(v, "opening_date")?,
        opening_lines: list_field(v, "opening_lines", decode_books_types_sourceline_v)?,
        approval_id: uuid_field(v, "approval_id")?,
        correlation_id: opt_string_field(v, "correlation_id")?,
        causation_id: opt_string_field(v, "causation_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_initializespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::InitializeSpec, ApiErr> {
    decode_initializespec_v(c.payload)
}

pub fn decode_mapactivatespec_v(
    v: &Value,
) -> Result<crate::finance::books::types::MapActivateSpec, ApiErr> {
    Ok(crate::finance::books::types::MapActivateSpec {
        treatment_map_id: uuid_field(v, "treatment_map_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_mapactivatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::MapActivateSpec, ApiErr> {
    decode_mapactivatespec_v(c.payload)
}

pub fn decode_treatmentmapspec_v(
    v: &Value,
) -> Result<crate::finance::books::types::TreatmentMapSpec, ApiErr> {
    Ok(crate::finance::books::types::TreatmentMapSpec {
        source_kind: string_field(v, "source_kind")?,
        version: i32_field(v, "version")?,
        name: string_field(v, "name")?,
        description: string_field(v, "description")?,
        rules: list_field(v, "rules", decode_treatmentrulespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_treatmentmapspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::TreatmentMapSpec, ApiErr> {
    decode_treatmentmapspec_v(c.payload)
}

pub fn decode_treatmentrulespec_v(
    v: &Value,
) -> Result<crate::finance::books::types::TreatmentRuleSpec, ApiErr> {
    Ok(crate::finance::books::types::TreatmentRuleSpec {
        book_id: uuid_field(v, "book_id")?,
        ordinal: i32_field(v, "ordinal")?,
        treatment: string_field(v, "treatment")?,
        account_map: string_map_field(v, "account_map", str_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_treatmentrulespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::TreatmentRuleSpec, ApiErr> {
    decode_treatmentrulespec_v(c.payload)
}

pub fn decode_secondarybookspec_v(
    v: &Value,
) -> Result<crate::finance::books::types::SecondaryBookSpec, ApiErr> {
    Ok(crate::finance::books::types::SecondaryBookSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
        currency: string_field(v, "currency")?,
        policy_version: string_field(v, "policy_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_secondarybookspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::books::types::SecondaryBookSpec, ApiErr> {
    decode_secondarybookspec_v(c.payload)
}

pub fn decode_definitioncreatespec_v(
    v: &Value,
) -> Result<crate::finance::close::types::DefinitionCreateSpec, ApiErr> {
    Ok(crate::finance::close::types::DefinitionCreateSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
        owner: string_field(v, "owner")?,
        required_signoffs: i32_field(v, "required_signoffs")?,
        exception_policy: value_field(v, "exception_policy")?,
        checks: list_field(v, "checks", decode_checkspec_v)?,
        activate: bool_field(v, "activate")?,
    })
}

#[allow(dead_code)]
pub fn decode_definitioncreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::close::types::DefinitionCreateSpec, ApiErr> {
    decode_definitioncreatespec_v(c.payload)
}

pub fn decode_checkspec_v(v: &Value) -> Result<crate::finance::close::types::CheckSpec, ApiErr> {
    Ok(crate::finance::close::types::CheckSpec {
        check_key: string_field(v, "check_key")?,
        kind: enum_field::<crate::finance::close::types::CheckKind>(v, "kind")?,
        level: enum_field::<crate::finance::close::types::CheckLevel>(v, "level")?,
        params: value_field(v, "params")?,
        evidence_required: bool_field(v, "evidence_required")?,
        waivable: bool_field(v, "waivable")?,
    })
}

#[allow(dead_code)]
pub fn decode_checkspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::close::types::CheckSpec, ApiErr> {
    decode_checkspec_v(c.payload)
}

pub fn decode_definitionrevisespec_v(
    v: &Value,
) -> Result<crate::finance::close::types::DefinitionReviseSpec, ApiErr> {
    Ok(crate::finance::close::types::DefinitionReviseSpec {
        definition_id: uuid_field(v, "definition_id")?,
        expected_version: i64_field(v, "expected_version")?,
        checks: list_field(v, "checks", decode_checkspec_v)?,
        name: opt_string_field(v, "name")?,
        owner: opt_string_field(v, "owner")?,
        required_signoffs: opt_i32_field(v, "required_signoffs")?,
        exception_policy: opt_value_field(v, "exception_policy")?,
    })
}

#[allow(dead_code)]
pub fn decode_definitionrevisespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::close::types::DefinitionReviseSpec, ApiErr> {
    decode_definitionrevisespec_v(c.payload)
}

pub fn decode_accountrolespec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::AccountRoleSpec, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::AccountRoleSpec {
            book_id: uuid_field(v, "book_id")?,
            account_role: enum_field::<crate::finance::commercial::master_data::types::AccountRole>(
                v,
                "account_role",
            )?,
            account_id: uuid_field(v, "account_id")?,
            currency: opt_string_field(v, "currency")?,
            priority: opt_i32_field(v, "priority")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_accountrolespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::AccountRoleSpec, ApiErr> {
    decode_accountrolespec_v(c.payload)
}

pub fn decode_beneficiaryspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::BeneficiarySpec, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::BeneficiarySpec {
            party_id: uuid_field(v, "party_id")?,
            label: string_field(v, "label")?,
            currency: string_field(v, "currency")?,
            account_display: string_field(v, "account_display")?,
            secret_ref: string_field(v, "secret_ref")?,
            evidence_id: opt_uuid_field(v, "evidence_id")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_beneficiaryspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::BeneficiarySpec, ApiErr> {
    decode_beneficiaryspec_v(c.payload)
}

pub fn decode_beneficiaryrevisionspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::BeneficiaryRevisionSpec, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::BeneficiaryRevisionSpec {
            beneficiary_id: uuid_field(v, "beneficiary_id")?,
            expected_revision: i64_field(v, "expected_revision")?,
            label: opt_string_field(v, "label")?,
            currency: opt_string_field(v, "currency")?,
            account_display: opt_string_field(v, "account_display")?,
            secret_ref: opt_string_field(v, "secret_ref")?,
            status: opt_enum_field::<
                crate::finance::commercial::master_data::types::BeneficiaryStatus,
            >(v, "status")?,
            reason: opt_string_field(v, "reason")?,
            evidence_id: opt_uuid_field(v, "evidence_id")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_beneficiaryrevisionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::BeneficiaryRevisionSpec, ApiErr> {
    decode_beneficiaryrevisionspec_v(c.payload)
}

pub fn decode_catalogitemspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::CatalogItemSpec, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::CatalogItemSpec {
            sku: string_field(v, "sku")?,
            label: string_field(v, "label")?,
            description: string_field(v, "description")?,
            item_kind: enum_field::<crate::finance::commercial::master_data::types::CatalogItemKind>(
                v,
                "item_kind",
            )?,
            uom: dec_opt_field(v, "uom", decode_uominput_v)?,
            price: dec_opt_field(v, "price", decode_priceinput_v)?,
            hsn_sac: opt_string_field(v, "hsn_sac")?,
            tax_category: opt_string_field(v, "tax_category")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_catalogitemspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::CatalogItemSpec, ApiErr> {
    decode_catalogitemspec_v(c.payload)
}

pub fn decode_uominput_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::UomInput, ApiErr> {
    Ok(crate::finance::commercial::master_data::types::UomInput {
        code: string_field(v, "code")?,
        label: string_field(v, "label")?,
        dimension: enum_field::<crate::finance::commercial::master_data::types::UomDimension>(
            v,
            "dimension",
        )?,
        base_ratio: opt_string_field(v, "base_ratio")?,
    })
}

#[allow(dead_code)]
pub fn decode_uominput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::UomInput, ApiErr> {
    decode_uominput_v(c.payload)
}

pub fn decode_priceinput_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::PriceInput, ApiErr> {
    Ok(crate::finance::commercial::master_data::types::PriceInput {
        price_list: string_field(v, "price_list")?,
        currency: string_field(v, "currency")?,
        unit_price: string_field(v, "unit_price")?,
        valid_from: string_field(v, "valid_from")?,
        valid_to: opt_string_field(v, "valid_to")?,
    })
}

#[allow(dead_code)]
pub fn decode_priceinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::PriceInput, ApiErr> {
    decode_priceinput_v(c.payload)
}

pub fn decode_contactmapspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::ContactMapSpec, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::ContactMapSpec {
            legacy_contact_id: uuid_field(v, "legacy_contact_id")?,
            party_id: uuid_field(v, "party_id")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_contactmapspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::ContactMapSpec, ApiErr> {
    decode_contactmapspec_v(c.payload)
}

pub fn decode_importspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::ImportSpec, ApiErr> {
    Ok(crate::finance::commercial::master_data::types::ImportSpec {
        limit: i32_field(v, "limit")?,
    })
}

#[allow(dead_code)]
pub fn decode_importspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::ImportSpec, ApiErr> {
    decode_importspec_v(c.payload)
}

pub fn decode_cancelreplacespec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::CancelReplaceSpec, ApiErr> {
    Ok(
        crate::finance::commercial::documents::types::CancelReplaceSpec {
            original_document_id: uuid_field(v, "original_document_id")?,
            expected_original_version: i64_field(v, "expected_original_version")?,
            void_reason: string_field(v, "void_reason")?,
            accounting_date: date_field(v, "accounting_date")?,
            book_id: opt_uuid_field(v, "book_id")?,
            lines: opt_list_field(v, "lines", decode_draftlinespec_v)?,
            memo: opt_string_field(v, "memo")?,
            due_date: opt_date_field(v, "due_date")?,
            approval_id: opt_uuid_field(v, "approval_id")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_cancelreplacespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::CancelReplaceSpec, ApiErr> {
    decode_cancelreplacespec_v(c.payload)
}

/// A line's optional `tax_choice` (`NO_TAX`) and `tax_reason`.
fn decode_line_tax_intent(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::LineTaxIntent, ApiErr> {
    Ok(
        crate::finance::commercial::documents::types::LineTaxIntent {
            choice: opt_string_field(v, "tax_choice")?
                .map(|c| {
                    crate::finance::commercial::documents::types::TaxChoiceSpec::parse(&c)
                        .ok_or_else(|| ApiErr::invalid_field("tax_choice", "expected_no_tax"))
                })
                .transpose()?,
            reason: opt_string_field(v, "tax_reason")?,
            carry: None,
            itc_override: decode_itc_override(v)?,
            hsn_sac: opt_string_field(v, "hsn_sac")?,
            supplier_invoice: None,
        },
    )
}

/// A purchase line's optional `itc_override`: `{outcome, reason}`, where the
/// outcome is `ELIGIBLE` or `INELIGIBLE`.
pub(crate) fn decode_itc_override(
    v: &Value,
) -> Result<Option<crate::finance::commercial::documents::types::ItcOverrideSpec>, ApiErr> {
    use crate::finance::commercial::documents::types::ItcOverrideSpec;
    let Some(stated) = opt_value_field(v, "itc_override")? else {
        return Ok(None);
    };
    closed_object(&stated, "itc_override", &["outcome", "reason"])?;
    let named = |e: ApiErr| e.field("itc_override");
    let outcome = string_field(&stated, "outcome").map_err(named)?;
    Ok(Some(ItcOverrideSpec {
        outcome: ItcOverrideSpec::parse_outcome(&outcome).ok_or_else(|| {
            ApiErr::invalid_field("itc_override", "expected_eligible_or_ineligible")
        })?,
        reason: opt_string_field(&stated, "reason").map_err(named)?,
    }))
}

/// A draft's optional `tax_date` and `place_of_supply` (`{value, reason}`).
fn decode_header_tax_intent(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::HeaderTaxIntent, ApiErr> {
    Ok(
        crate::finance::commercial::documents::types::HeaderTaxIntent {
            tax_date: opt_date_field(v, "tax_date")?,
            place_of_supply: opt_value_field(v, "place_of_supply")?
                .map(|p| {
                    Ok::<_, ApiErr>(
                        crate::finance::commercial::documents::types::PosOverrideSpec {
                            value: string_field(&p, "value")?,
                            reason: opt_string_field(&p, "reason")?,
                        },
                    )
                })
                .transpose()
                .map_err(|e| e.field("place_of_supply"))?,
            registration: opt_string_field(v, "tax_registration_id")?,
            inputs: decode_tax_inputs(v)?,
        },
    )
}

/// Refuse any key of `v` that is not in `known`, naming it: a misspelt tax
/// input must never be dropped in silence.
pub(crate) fn closed_object(v: &Value, field: &str, known: &[&str]) -> Result<(), ApiErr> {
    let Some(object) = v.as_object() else {
        return Err(ApiErr::invalid_field(field, "expected_object"));
    };
    match object.keys().find(|k| !known.contains(&k.as_str())) {
        Some(_) => Err(ApiErr::invalid_field(field, "unknown_field")),
        None => Ok(()),
    }
}

/// A draft's optional `tax_inputs`: `reverse_charge` (`{value, reason}`) and
/// `withholding` (`{section, catch_up_base}`, or `{none_reason}`) and
/// `collection` (`{section}`).
/// An absent key keeps what is stored, `null` removes it, and `tax_inputs:
/// null` removes them all.
fn decode_tax_inputs(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::TaxInputsSpec, ApiErr> {
    use crate::finance::commercial::documents::types::{
        ReverseChargeSpec, TaxInputsSpec, WithholdingSpec,
    };
    let Some(inputs) = v.get("tax_inputs") else {
        return Ok(TaxInputsSpec::default());
    };
    if inputs.is_null() {
        return Ok(TaxInputsSpec::cleared());
    }
    closed_object(
        inputs,
        "tax_inputs",
        &["reverse_charge", "withholding", "collection"],
    )?;
    let reverse_charge = inputs
        .get("reverse_charge")
        .map(|stated| {
            if stated.is_null() {
                return Ok(None);
            }
            closed_object(stated, "reverse_charge", &["value", "reason"])?;
            Ok::<_, ApiErr>(Some(ReverseChargeSpec {
                value: bool_field(stated, "value")?,
                reason: opt_string_field(stated, "reason")?,
            }))
        })
        .transpose()
        .map_err(|e| e.field("tax_inputs"))?;
    let withholding = inputs
        .get("withholding")
        .map(|stated| {
            if stated.is_null() {
                return Ok(None);
            }
            if stated.get("none_reason").is_some() {
                closed_object(stated, "withholding", &["none_reason"])?;
                return Ok(Some(WithholdingSpec::None {
                    reason: opt_string_field(stated, "none_reason")?,
                }));
            }
            closed_object(stated, "withholding", &["section", "catch_up_base"])?;
            Ok::<_, ApiErr>(Some(WithholdingSpec::Section {
                section: string_field(stated, "section")?,
                catch_up_base: opt_string_field(stated, "catch_up_base")?,
            }))
        })
        .transpose()
        .map_err(|e| e.field("tax_inputs"))?;
    let collection = inputs
        .get("collection")
        .map(|stated| {
            if stated.is_null() {
                return Ok(None);
            }
            closed_object(stated, "collection", &["section"])?;
            Ok::<_, ApiErr>(Some(string_field(stated, "section")?))
        })
        .transpose()
        .map_err(|e| e.field("tax_inputs"))?;
    Ok(TaxInputsSpec {
        reverse_charge,
        withholding,
        collection,
    })
}

pub fn decode_draftlinespec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::DraftLineSpec, ApiErr> {
    Ok(
        crate::finance::commercial::documents::types::DraftLineSpec {
            catalog_item_id: opt_uuid_field(v, "catalog_item_id")?,
            description: string_field(v, "description")?,
            quantity: string_field(v, "quantity")?,
            unit_price: string_field(v, "unit_price")?,
            uom_code: opt_string_field(v, "uom_code")?,
            discount_percent: opt_string_field(v, "discount_percent")?,
            tax_code: opt_string_field(v, "tax_code")?,
            tax_mode: opt_value_field(v, "tax_mode")?
                .map(|x| serde_json::from_value::<crate::tax::types::TaxMode>(x))
                .transpose()
                .map_err(|_| ApiErr::invalid_field("tax_mode", "serde_decode"))?,
            account_id: opt_uuid_field(v, "account_id")?,
            dimension_set_id: opt_uuid_field(v, "dimension_set_id")?,
            source_line_ref: opt_string_field(v, "source_line_ref")?,
            tax: decode_line_tax_intent(v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_draftlinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::DraftLineSpec, ApiErr> {
    decode_draftlinespec_v(c.payload)
}

pub fn decode_correctspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::CorrectSpec, ApiErr> {
    Ok(crate::finance::commercial::documents::types::CorrectSpec {
        original_header_id: opt_uuid_field(v, "original_header_id")?,
        expected_original_version: opt_i64_field(v, "expected_original_version")?,
        series_id: opt_uuid_field(v, "series_id")?,
        reason: opt_string_field(v, "reason")?,
        accounting_date: date_field(v, "accounting_date")?,
        issue_date: opt_date_field(v, "issue_date")?,
        lines: opt_list_field(v, "lines", decode_draftlinespec_v)?,
        party_id: opt_uuid_field(v, "party_id")?,
        book_id: opt_uuid_field(v, "book_id")?,
        currency: opt_string_field(v, "currency")?,
        correction_kind: opt_enum_field::<
            crate::finance::commercial::documents::types::DocumentKind,
        >(v, "correction_kind")?,
        memo: opt_string_field(v, "memo")?,
        source_channel: opt_string_field(v, "source_channel")?,
        doc_discount_percent: opt_string_field(v, "doc_discount_percent")?,
        doc_discount_amount: opt_string_field(v, "doc_discount_amount")?,
        approval_id: opt_uuid_field(v, "approval_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_correctspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::CorrectSpec, ApiErr> {
    decode_correctspec_v(c.payload)
}

pub fn decode_discardspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::DiscardSpec, ApiErr> {
    Ok(crate::finance::commercial::documents::types::DiscardSpec {
        header_id: uuid_field(v, "header_id")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_discardspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::DiscardSpec, ApiErr> {
    decode_discardspec_v(c.payload)
}

pub fn decode_draftspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::DraftSpec, ApiErr> {
    Ok(crate::finance::commercial::documents::types::DraftSpec {
        kind: enum_field::<crate::finance::commercial::documents::types::DocumentKind>(v, "kind")?,
        party_id: uuid_field(v, "party_id")?,
        book_id: uuid_field(v, "book_id")?,
        series_id: opt_uuid_field(v, "series_id")?,
        currency: string_field(v, "currency")?,
        payment_terms_id: opt_uuid_field(v, "payment_terms_id")?,
        due_date: opt_date_field(v, "due_date")?,
        original_header_id: opt_uuid_field(v, "original_header_id")?,
        independent_credit_reason: opt_string_field(v, "independent_credit_reason")?,
        doc_discount_percent: opt_string_field(v, "doc_discount_percent")?,
        doc_discount_amount: opt_string_field(v, "doc_discount_amount")?,
        memo: string_field(v, "memo")?,
        source_channel: string_field(v, "source_channel")?,
        lines: list_field(v, "lines", decode_draftlinespec_v)?,
        tax: decode_header_tax_intent(v)?,
    })
}

#[allow(dead_code)]
pub fn decode_draftspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::DraftSpec, ApiErr> {
    decode_draftspec_v(c.payload)
}

pub fn decode_fulfillspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::FulfillSpec, ApiErr> {
    Ok(crate::finance::commercial::documents::types::FulfillSpec {
        header_id: uuid_field(v, "header_id")?,
        expected_fulfillment_version: i64_field(v, "expected_fulfillment_version")?,
        state: enum_field::<crate::finance::commercial::documents::types::FulfillmentState>(
            v, "state",
        )?,
        quantity_fulfilled: decimal_field(v, "quantity_fulfilled")?,
        lines: opt_list_field(v, "lines", decode_fulfilllinespec_v)?.unwrap_or_default(),
        warehouse_id: opt_uuid_field(v, "warehouse_id")?,
        location_id: opt_uuid_field(v, "location_id")?,
        delivery_date: opt_date_field(v, "delivery_date")?,
        book_id: opt_uuid_field(v, "book_id")?,
    })
}

pub fn decode_fulfilllinespec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::FulfillLineSpec, ApiErr> {
    Ok(
        crate::finance::commercial::documents::types::FulfillLineSpec {
            line_id: uuid_field(v, "line_id")?,
            qty: decimal_field(v, "qty")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_fulfillspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::FulfillSpec, ApiErr> {
    decode_fulfillspec_v(c.payload)
}

pub fn decode_commercial_documents_issuespec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::IssueSpec, ApiErr> {
    Ok(crate::finance::commercial::documents::types::IssueSpec {
        header_id: uuid_field(v, "header_id")?,
        expected_version: i64_field(v, "expected_version")?,
        series_id: opt_uuid_field(v, "series_id")?,
        book_id: opt_uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        issue_date: opt_date_field(v, "issue_date")?,
        approval_id: opt_uuid_field(v, "approval_id")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_commercial_documents_issuespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::IssueSpec, ApiErr> {
    decode_commercial_documents_issuespec_v(c.payload)
}

pub fn decode_updatedraftspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::UpdateDraftSpec, ApiErr> {
    Ok(
        crate::finance::commercial::documents::types::UpdateDraftSpec {
            header_id: uuid_field(v, "header_id")?,
            expected_version: i64_field(v, "expected_version")?,
            party_id: opt_uuid_field(v, "party_id")?,
            series_id: opt_uuid_field(v, "series_id")?,
            currency: opt_string_field(v, "currency")?,
            payment_terms_id: v
                .get("payment_terms_id")
                .map(|x| {
                    if x.is_null() {
                        Ok(None)
                    } else {
                        uuid_v(x).map(Some)
                    }
                })
                .transpose()
                .map_err(|e: ApiErr| e.field("payment_terms_id"))?,
            due_date: v
                .get("due_date")
                .map(|x| {
                    if x.is_null() {
                        Ok(None)
                    } else {
                        date_v(x).map(Some)
                    }
                })
                .transpose()
                .map_err(|e: ApiErr| e.field("due_date"))?,
            independent_credit_reason: v
                .get("independent_credit_reason")
                .map(|x| {
                    if x.is_null() {
                        Ok(None)
                    } else {
                        str_v(x).map(Some)
                    }
                })
                .transpose()
                .map_err(|e: ApiErr| e.field("independent_credit_reason"))?,
            doc_discount_percent: v
                .get("doc_discount_percent")
                .map(|x| {
                    if x.is_null() {
                        Ok(None)
                    } else {
                        str_v(x).map(Some)
                    }
                })
                .transpose()
                .map_err(|e: ApiErr| e.field("doc_discount_percent"))?,
            doc_discount_amount: v
                .get("doc_discount_amount")
                .map(|x| {
                    if x.is_null() {
                        Ok(None)
                    } else {
                        str_v(x).map(Some)
                    }
                })
                .transpose()
                .map_err(|e: ApiErr| e.field("doc_discount_amount"))?,
            memo: opt_string_field(v, "memo")?,
            lines: opt_list_field(v, "lines", decode_draftlinespec_v)?,
            tax: decode_header_tax_intent(v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_updatedraftspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::UpdateDraftSpec, ApiErr> {
    decode_updatedraftspec_v(c.payload)
}

pub fn decode_commercial_documents_voidspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::VoidSpec, ApiErr> {
    Ok(crate::finance::commercial::documents::types::VoidSpec {
        header_id: uuid_field(v, "header_id")?,
        expected_version: i64_field(v, "expected_version")?,
        reason: string_field(v, "reason")?,
        accounting_date: date_field(v, "accounting_date")?,
        book_id: opt_uuid_field(v, "book_id")?,
        approval_id: opt_uuid_field(v, "approval_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_commercial_documents_voidspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::VoidSpec, ApiErr> {
    decode_commercial_documents_voidspec_v(c.payload)
}

pub fn decode_seriesupsertspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::documents::types::SeriesUpsertSpec, ApiErr> {
    Ok(
        crate::finance::commercial::documents::types::SeriesUpsertSpec {
            kind: enum_field::<crate::finance::commercial::documents::types::DocumentKind>(
                v, "kind",
            )?,
            code: string_field(v, "code")?,
            label: string_field(v, "label")?,
            prefix: string_field(v, "prefix")?,
            fiscal_profile: enum_field::<
                crate::finance::commercial::documents::types::FiscalProfile,
            >(v, "fiscal_profile")?,
            numbering_scope: enum_field::<
                crate::finance::commercial::documents::types::NumberingScope,
            >(v, "numbering_scope")?,
            next_number_start: i64_field(v, "next_number_start")?,
            requires_approval: bool_field(v, "requires_approval")?,
            is_active: bool_field(v, "is_active")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_seriesupsertspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::documents::types::SeriesUpsertSpec, ApiErr> {
    decode_seriesupsertspec_v(c.payload)
}

pub fn decode_partycreatespec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::PartyCreateSpec, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::PartyCreateSpec {
            display_name: string_field(v, "display_name")?,
            party_kind: enum_field::<crate::finance::commercial::master_data::types::PartyKind>(
                v,
                "party_kind",
            )?,
            external_ref: opt_string_field(v, "external_ref")?,
            notes: string_field(v, "notes")?,
            default_payment_terms_id: opt_uuid_field(v, "default_payment_terms_id")?,
            credit_limit: opt_string_field(v, "credit_limit")?,
            default_currency: opt_string_field(v, "default_currency")?,
            tax_treatment: opt_enum_field::<
                crate::finance::commercial::master_data::types::TaxTreatment,
            >(v, "tax_treatment")?,
            acknowledge_duplicates: opt_bool_field(v, "acknowledge_duplicates")?.unwrap_or(false),
            roles: list_field(
                v,
                "roles",
                enum_v::<crate::finance::commercial::master_data::types::PartyRoleKind>,
            )?,
            addresses: list_field(v, "addresses", decode_addressinput_v)?,
            channels: list_field(v, "channels", decode_channelinput_v)?,
            tax_identities: list_field(v, "tax_identities", decode_taxidentityinput_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_partycreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::PartyCreateSpec, ApiErr> {
    decode_partycreatespec_v(c.payload)
}

pub fn decode_addressinput_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::AddressInput, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::AddressInput {
            address_id: opt_uuid_field(v, "address_id")?,
            address_key: string_field(v, "address_key")?,
            address_kind: enum_field::<crate::finance::commercial::master_data::types::AddressKind>(
                v,
                "address_kind",
            )?,
            line1: string_field(v, "line1")?,
            line2: opt_string_field(v, "line2")?,
            city: opt_string_field(v, "city")?,
            region: opt_string_field(v, "region")?,
            postal_code: opt_string_field(v, "postal_code")?,
            country_code: string_field(v, "country_code")?,
            is_primary: bool_field(v, "is_primary")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_addressinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::AddressInput, ApiErr> {
    decode_addressinput_v(c.payload)
}

pub fn decode_channelinput_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::ChannelInput, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::ChannelInput {
            channel_id: opt_uuid_field(v, "channel_id")?,
            channel_key: string_field(v, "channel_key")?,
            channel: enum_field::<crate::finance::commercial::master_data::types::ChannelKind>(
                v, "channel",
            )?,
            channel_value: string_field(v, "channel_value")?,
            is_primary: bool_field(v, "is_primary")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_channelinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::ChannelInput, ApiErr> {
    decode_channelinput_v(c.payload)
}

pub fn decode_taxidentityinput_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::TaxIdentityInput, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::TaxIdentityInput {
            jurisdiction: string_field(v, "jurisdiction")?,
            identity_type: string_field(v, "identity_type")?,
            identity_value: string_field(v, "identity_value")?,
            valid_from: opt_string_field(v, "valid_from")?,
            valid_to: opt_string_field(v, "valid_to")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_taxidentityinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::TaxIdentityInput, ApiErr> {
    decode_taxidentityinput_v(c.payload)
}

pub fn decode_partyupdatespec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::PartyUpdateSpec, ApiErr> {
    Ok(
        crate::finance::commercial::master_data::types::PartyUpdateSpec {
            party_id: uuid_field(v, "party_id")?,
            expected_version: i64_field(v, "expected_version")?,
            display_name: opt_string_field(v, "display_name")?,
            status: opt_enum_field::<crate::finance::commercial::master_data::types::PartyStatus>(
                v, "status",
            )?,
            notes: opt_string_field(v, "notes")?,
            default_payment_terms_id: opt_uuid_field(v, "default_payment_terms_id")?,
            credit_limit: opt_string_field(v, "credit_limit")?,
            default_currency: opt_string_field(v, "default_currency")?,
            tax_treatment: opt_enum_field::<
                crate::finance::commercial::master_data::types::TaxTreatment,
            >(v, "tax_treatment")?,
            clear_fields: opt_list_field(v, "clear_fields", |x| {
                let name = str_v(x)?;
                crate::finance::commercial::master_data::types::PartyClearField::parse(&name)
                    .ok_or_else(|| ApiErr::invalid_field("clear_fields", "unknown_field"))
            })?
            .unwrap_or_default(),
            remove_address_ids: opt_list_field(v, "remove_address_ids", uuid_v)?
                .unwrap_or_default(),
            remove_channel_ids: opt_list_field(v, "remove_channel_ids", uuid_v)?
                .unwrap_or_default(),
            remove_tax_identities: opt_list_field(v, "remove_tax_identities", |x| {
                Ok(
                    crate::finance::commercial::master_data::types::TaxIdentityKey {
                        jurisdiction: string_field(x, "jurisdiction")?,
                        identity_type: string_field(x, "identity_type")?,
                    },
                )
            })?
            .unwrap_or_default(),
            acknowledge_duplicates: opt_bool_field(v, "acknowledge_duplicates")?.unwrap_or(false),
            open_roles: list_field(
                v,
                "open_roles",
                enum_v::<crate::finance::commercial::master_data::types::PartyRoleKind>,
            )?,
            close_roles: list_field(
                v,
                "close_roles",
                enum_v::<crate::finance::commercial::master_data::types::PartyRoleKind>,
            )?,
            addresses: list_field(v, "addresses", decode_addressinput_v)?,
            channels: list_field(v, "channels", decode_channelinput_v)?,
            tax_identities: list_field(v, "tax_identities", decode_taxidentityinput_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_partyupdatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::PartyUpdateSpec, ApiErr> {
    decode_partyupdatespec_v(c.payload)
}

pub fn decode_termsspec_v(
    v: &Value,
) -> Result<crate::finance::commercial::master_data::types::TermsSpec, ApiErr> {
    Ok(crate::finance::commercial::master_data::types::TermsSpec {
        code: string_field(v, "code")?,
        label: string_field(v, "label")?,
        due_days: i32_field(v, "due_days")?,
        discount_percent: opt_string_field(v, "discount_percent")?,
        discount_days: opt_i32_field(v, "discount_days")?,
    })
}

#[allow(dead_code)]
pub fn decode_termsspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commercial::master_data::types::TermsSpec, ApiErr> {
    decode_termsspec_v(c.payload)
}

pub fn decode_eliminationrulecreatespec_v(
    v: &Value,
) -> Result<crate::finance::consolidation::types::EliminationRuleCreateSpec, ApiErr> {
    Ok(
        crate::finance::consolidation::types::EliminationRuleCreateSpec {
            cons_group_id: uuid_field(v, "cons_group_id")?,
            due_to_group_account: string_field(v, "due_to_group_account")?,
            due_from_group_account: string_field(v, "due_from_group_account")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_eliminationrulecreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::consolidation::types::EliminationRuleCreateSpec, ApiErr> {
    decode_eliminationrulecreatespec_v(c.payload)
}

pub fn decode_groupcreatespec_v(
    v: &Value,
) -> Result<crate::finance::consolidation::types::GroupCreateSpec, ApiErr> {
    Ok(crate::finance::consolidation::types::GroupCreateSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
        reporting_currency: string_field(v, "reporting_currency")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        rounding_account: opt_string_field(v, "rounding_account")?,
    })
}

#[allow(dead_code)]
pub fn decode_groupcreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::consolidation::types::GroupCreateSpec, ApiErr> {
    decode_groupcreatespec_v(c.payload)
}

pub fn decode_mappingputspec_v(
    v: &Value,
) -> Result<crate::finance::consolidation::types::MappingPutSpec, ApiErr> {
    Ok(crate::finance::consolidation::types::MappingPutSpec {
        cons_group_id: uuid_field(v, "cons_group_id")?,
        source_entity_id: uuid_field(v, "source_entity_id")?,
        source_account_number: string_field(v, "source_account_number")?,
        group_account_number: string_field(v, "group_account_number")?,
    })
}

#[allow(dead_code)]
pub fn decode_mappingputspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::consolidation::types::MappingPutSpec, ApiErr> {
    decode_mappingputspec_v(c.payload)
}

pub fn decode_memberaddspec_v(
    v: &Value,
) -> Result<crate::finance::consolidation::types::MemberAddSpec, ApiErr> {
    Ok(crate::finance::consolidation::types::MemberAddSpec {
        cons_group_id: uuid_field(v, "cons_group_id")?,
        source_entity_id: uuid_field(v, "source_entity_id")?,
        source_book_id: uuid_field(v, "source_book_id")?,
        ownership_pct: money_field(v, "ownership_pct")?,
        effective_from: date_field(v, "effective_from")?,
        effective_to: opt_date_field(v, "effective_to")?,
        included: bool_field(v, "included")?,
    })
}

#[allow(dead_code)]
pub fn decode_memberaddspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::consolidation::types::MemberAddSpec, ApiErr> {
    decode_memberaddspec_v(c.payload)
}

pub fn decode_memberupdatespec_v(
    v: &Value,
) -> Result<crate::finance::consolidation::types::MemberUpdateSpec, ApiErr> {
    Ok(crate::finance::consolidation::types::MemberUpdateSpec {
        member_id: uuid_field(v, "member_id")?,
        included: opt_bool_field(v, "included")?,
        effective_from: opt_date_field(v, "effective_from")?,
        effective_to: v
            .get("effective_to")
            .map(|x| {
                if x.is_null() {
                    Ok(None)
                } else {
                    date_v(x).map(Some)
                }
            })
            .transpose()
            .map_err(|e: ApiErr| e.field("effective_to"))?,
    })
}

#[allow(dead_code)]
pub fn decode_memberupdatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::consolidation::types::MemberUpdateSpec, ApiErr> {
    decode_memberupdatespec_v(c.payload)
}

pub fn decode_runexecutespec_v(
    v: &Value,
) -> Result<crate::finance::consolidation::types::RunExecuteSpec, ApiErr> {
    Ok(crate::finance::consolidation::types::RunExecuteSpec {
        cons_group_id: uuid_field(v, "cons_group_id")?,
        cutoff_date: date_field(v, "cutoff_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_runexecutespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::consolidation::types::RunExecuteSpec, ApiErr> {
    decode_runexecutespec_v(c.payload)
}

pub fn decode_acknowledgespec_v(
    v: &Value,
) -> Result<crate::finance::controls::types::AcknowledgeSpec, ApiErr> {
    Ok(crate::finance::controls::types::AcknowledgeSpec {
        finding_id: uuid_field(v, "finding_id")?,
        note: opt_string_field(v, "note")?,
        snooze_secs: i64_field(v, "snooze_secs")?,
    })
}

#[allow(dead_code)]
pub fn decode_acknowledgespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::controls::types::AcknowledgeSpec, ApiErr> {
    decode_acknowledgespec_v(c.payload)
}

pub fn decode_controls_types_registerspec_v(
    v: &Value,
) -> Result<crate::finance::controls::types::RegisterSpec, ApiErr> {
    Ok(crate::finance::controls::types::RegisterSpec {
        control_key: string_field(v, "control_key")?,
        name: string_field(v, "name")?,
        source_kind: enum_field::<crate::finance::controls::types::ControlSource>(
            v,
            "source_kind",
        )?,
        severity: enum_field::<crate::finance::controls::types::Severity>(v, "severity")?,
        owner: string_field(v, "owner")?,
        queue: opt_string_field(v, "queue")?,
        required: bool_field(v, "required")?,
        enabled: bool_field(v, "enabled")?,
        description: string_field(v, "description")?,
        policy: dec_field(v, "policy", decode_controls_types_policyinput_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_controls_types_registerspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::controls::types::RegisterSpec, ApiErr> {
    decode_controls_types_registerspec_v(c.payload)
}

pub fn decode_controls_types_policyinput_v(
    v: &Value,
) -> Result<crate::finance::controls::types::PolicyInput, ApiErr> {
    Ok(crate::finance::controls::types::PolicyInput {
        effective_from: naive_date_field(v, "effective_from")?,
        params: value_field(v, "params")?,
    })
}

#[allow(dead_code)]
pub fn decode_controls_types_policyinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::controls::types::PolicyInput, ApiErr> {
    decode_controls_types_policyinput_v(c.payload)
}

pub fn decode_evaluatespec_v(
    v: &Value,
) -> Result<crate::finance::controls::types::EvaluateSpec, ApiErr> {
    Ok(crate::finance::controls::types::EvaluateSpec {
        control_key: opt_string_field(v, "control_key")?,
        evaluated_at: opt_datetime_field(v, "evaluated_at")?,
    })
}

#[allow(dead_code)]
pub fn decode_evaluatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::controls::types::EvaluateSpec, ApiErr> {
    decode_evaluatespec_v(c.payload)
}

pub fn decode_creditapplyspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::corrections::types::CreditApplySpec, ApiErr> {
    Ok(
        crate::finance::settlements::corrections::types::CreditApplySpec {
            source: dec_field(v, "source", decode_creditsource_v)?,
            book_id: uuid_field(v, "book_id")?,
            targets: list_field(v, "targets", decode_paymenttarget_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_creditapplyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::corrections::types::CreditApplySpec, ApiErr> {
    decode_creditapplyspec_v(c.payload)
}

pub fn decode_paymenttarget_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::PaymentTarget, ApiErr> {
    Ok(crate::finance::settlements::types::PaymentTarget {
        open_item_id: uuid_field(v, "open_item_id")?,
        amount: money_field(v, "amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_paymenttarget(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::PaymentTarget, ApiErr> {
    decode_paymenttarget_v(c.payload)
}

pub fn decode_creditunwindspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::corrections::types::CreditUnwindSpec, ApiErr> {
    Ok(
        crate::finance::settlements::corrections::types::CreditUnwindSpec {
            source: dec_field(v, "source", decode_creditsource_v)?,
            book_id: uuid_field(v, "book_id")?,
            accounting_date: date_field(v, "accounting_date")?,
            reason: opt_string_field(v, "reason")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_creditunwindspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::corrections::types::CreditUnwindSpec, ApiErr> {
    decode_creditunwindspec_v(c.payload)
}

pub fn decode_paymentcorrectspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::corrections::types::PaymentCorrectSpec, ApiErr> {
    Ok(
        crate::finance::settlements::corrections::types::PaymentCorrectSpec {
            original_payment_id: uuid_field(v, "original_payment_id")?,
            book_id: uuid_field(v, "book_id")?,
            accounting_date: date_field(v, "accounting_date")?,
            reason: string_field(v, "reason")?,
            evidence_id: opt_uuid_field(v, "evidence_id")?,
            corrected_source_ref: string_field(v, "corrected_source_ref")?,
            corrected_amount: money_field(v, "corrected_amount")?,
            corrected_party_id: uuid_field(v, "corrected_party_id")?,
            corrected_funding_account_id: uuid_field(v, "corrected_funding_account_id")?,
            corrected_channel: enum_field::<crate::finance::settlements::types::PaymentChannel>(
                v,
                "corrected_channel",
            )?,
            corrected_targets: list_field(v, "corrected_targets", decode_paymenttarget_v)?,
            corrected_beneficiary_id: opt_uuid_field(v, "corrected_beneficiary_id")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_paymentcorrectspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::corrections::types::PaymentCorrectSpec, ApiErr> {
    decode_paymentcorrectspec_v(c.payload)
}

pub fn decode_paymentreversespec_v(
    v: &Value,
) -> Result<crate::finance::settlements::corrections::types::PaymentReverseSpec, ApiErr> {
    Ok(
        crate::finance::settlements::corrections::types::PaymentReverseSpec {
            payment_id: uuid_field(v, "payment_id")?,
            book_id: uuid_field(v, "book_id")?,
            accounting_date: date_field(v, "accounting_date")?,
            reason: opt_string_field(v, "reason")?,
            evidence_id: opt_uuid_field(v, "evidence_id")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_paymentreversespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::corrections::types::PaymentReverseSpec, ApiErr> {
    decode_paymentreversespec_v(c.payload)
}

pub fn decode_refundapplyspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::corrections::types::RefundApplySpec, ApiErr> {
    Ok(
        crate::finance::settlements::corrections::types::RefundApplySpec {
            original_payment_id: uuid_field(v, "original_payment_id")?,
            book_id: uuid_field(v, "book_id")?,
            source_ref: string_field(v, "source_ref")?,
            amount: money_field(v, "amount")?,
            accounting_date: date_field(v, "accounting_date")?,
            evidence_id: opt_uuid_field(v, "evidence_id")?,
            provider_source: dec_opt_field(v, "provider_source", decode_providersource_v)?,
            reason: opt_string_field(v, "reason")?,
            chargeback: bool_field(v, "chargeback")?,
            clawback_allocations: list_field(v, "clawback_allocations", uuid_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_refundapplyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::corrections::types::RefundApplySpec, ApiErr> {
    decode_refundapplyspec_v(c.payload)
}

pub fn decode_providersource_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::ProviderSource, ApiErr> {
    Ok(crate::finance::settlements::types::ProviderSource {
        provider: string_field(v, "provider")?,
        source_event_id: string_field(v, "source_event_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_providersource(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::ProviderSource, ApiErr> {
    decode_providersource_v(c.payload)
}

pub fn decode_integrations_documentdelivery_dispatchspec_v(
    v: &Value,
) -> Result<crate::finance::integrations::document_delivery::types::DispatchSpec, ApiErr> {
    Ok(
        crate::finance::integrations::document_delivery::types::DispatchSpec {
            header_id: uuid_field(v, "header_id")?,
            channel: enum_field::<
                crate::finance::integrations::document_delivery::types::DeliveryChannel,
            >(v, "channel")?,
            recipient_channel_id: opt_uuid_field(v, "recipient_channel_id")?,
            locale: opt_string_field(v, "locale")?,
            purpose: opt_string_field(v, "purpose")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_integrations_documentdelivery_dispatchspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::integrations::document_delivery::types::DispatchSpec, ApiErr> {
    decode_integrations_documentdelivery_dispatchspec_v(c.payload)
}

pub fn decode_requeuespec_v(
    v: &Value,
) -> Result<crate::finance::integrations::document_delivery::types::RequeueSpec, ApiErr> {
    Ok(
        crate::finance::integrations::document_delivery::types::RequeueSpec {
            intent_id: uuid_field(v, "intent_id")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_requeuespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::integrations::document_delivery::types::RequeueSpec, ApiErr> {
    decode_requeuespec_v(c.payload)
}

pub fn decode_appendversioninput_v(
    v: &Value,
) -> Result<crate::finance::evidence::types::AppendVersionInput, ApiErr> {
    Ok(crate::finance::evidence::types::AppendVersionInput {
        evidence_id: uuid_field(v, "evidence_id")?,
        content_checksum: string_field(v, "content_checksum")?,
        size_bytes: opt_i64_field(v, "size_bytes")?,
        media_object_id: opt_uuid_field(v, "media_object_id")?,
        parser_name: opt_string_field(v, "parser_name")?,
        parser_version: opt_string_field(v, "parser_version")?,
        detail: value_field(v, "detail")?,
    })
}

#[allow(dead_code)]
pub fn decode_appendversioninput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::AppendVersionInput, ApiErr> {
    decode_appendversioninput_v(c.payload)
}

pub fn decode_linkinput_v(v: &Value) -> Result<crate::finance::evidence::types::LinkInput, ApiErr> {
    Ok(crate::finance::evidence::types::LinkInput {
        evidence_id: uuid_field(v, "evidence_id")?,
        link_kind: enum_field::<crate::finance::evidence::types::LinkKind>(v, "link_kind")?,
        target_kind: enum_field::<crate::finance::evidence::types::TargetKind>(v, "target_kind")?,
        target_id: uuid_field(v, "target_id")?,
        effect_index: opt_i32_field(v, "effect_index")?,
        detail: value_field(v, "detail")?,
    })
}

#[allow(dead_code)]
pub fn decode_linkinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::LinkInput, ApiErr> {
    decode_linkinput_v(c.payload)
}

pub fn decode_redactinput_v(
    v: &Value,
) -> Result<crate::finance::evidence::types::RedactInput, ApiErr> {
    Ok(crate::finance::evidence::types::RedactInput {
        evidence_id: uuid_field(v, "evidence_id")?,
        reason: string_field(v, "reason")?,
        expected_version: i32_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_redactinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::RedactInput, ApiErr> {
    decode_redactinput_v(c.payload)
}

pub fn decode_recorddocumentinput_v(
    v: &Value,
) -> Result<crate::finance::evidence::types::RecordDocumentInput, ApiErr> {
    Ok(crate::finance::evidence::types::RecordDocumentInput {
        document_type: string_field(v, "document_type")?,
        origin_channel: enum_field::<crate::finance::evidence::types::OriginChannel>(
            v,
            "origin_channel",
        )?,
        received_at: opt_datetime_field(v, "received_at")?,
        retention_class: enum_field::<crate::finance::evidence::types::RetentionClass>(
            v,
            "retention_class",
        )?,
        book_id: opt_uuid_field(v, "book_id")?,
        source_media_object_id: opt_uuid_field(v, "source_media_object_id")?,
        source_bucket: string_field(v, "source_bucket")?,
        source_object_key: string_field(v, "source_object_key")?,
        checksum_sha256: string_field(v, "checksum_sha256")?,
        encryption_status: enum_field::<crate::finance::evidence::types::EncryptionStatus>(
            v,
            "encryption_status",
        )?,
        detail: value_field(v, "detail")?,
        size_bytes: opt_i64_field(v, "size_bytes")?,
        version_media_object_id: opt_uuid_field(v, "version_media_object_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_recorddocumentinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::RecordDocumentInput, ApiErr> {
    decode_recorddocumentinput_v(c.payload)
}

pub fn decode_setholdinput_v(
    v: &Value,
) -> Result<crate::finance::evidence::types::SetHoldInput, ApiErr> {
    Ok(crate::finance::evidence::types::SetHoldInput {
        evidence_id: uuid_field(v, "evidence_id")?,
        legal_hold: bool_field(v, "legal_hold")?,
        expected_version: i32_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_setholdinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::SetHoldInput, ApiErr> {
    decode_setholdinput_v(c.payload)
}

pub fn decode_verifylinkinput_v(
    v: &Value,
) -> Result<crate::finance::evidence::types::VerifyLinkInput, ApiErr> {
    Ok(crate::finance::evidence::types::VerifyLinkInput {
        link_id: uuid_field(v, "link_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_verifylinkinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::VerifyLinkInput, ApiErr> {
    decode_verifylinkinput_v(c.payload)
}

pub fn decode_cardclearspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::CardClearSpec, ApiErr> {
    Ok(crate::finance::expenses::types::CardClearSpec {
        clearing_id: uuid_field(v, "clearing_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_cardclearspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::CardClearSpec, ApiErr> {
    decode_cardclearspec_v(c.payload)
}

pub fn decode_expenses_types_cancelspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::CancelSpec, ApiErr> {
    Ok(crate::finance::expenses::types::CancelSpec {
        claim_id: uuid_field(v, "claim_id")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_expenses_types_cancelspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::CancelSpec, ApiErr> {
    decode_expenses_types_cancelspec_v(c.payload)
}

pub fn decode_expenses_types_decidespec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::DecideSpec, ApiErr> {
    Ok(crate::finance::expenses::types::DecideSpec {
        claim_id: uuid_field(v, "claim_id")?,
        decision: string_field(v, "decision")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_expenses_types_decidespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::DecideSpec, ApiErr> {
    decode_expenses_types_decidespec_v(c.payload)
}

pub fn decode_expenses_types_postspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::PostSpec, ApiErr> {
    Ok(crate::finance::expenses::types::PostSpec {
        claim_id: uuid_field(v, "claim_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_expenses_types_postspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::PostSpec, ApiErr> {
    decode_expenses_types_postspec_v(c.payload)
}

pub fn decode_expenses_types_registerspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::RegisterSpec, ApiErr> {
    Ok(crate::finance::expenses::types::RegisterSpec {
        employee_party_id: uuid_field(v, "employee_party_id")?,
        book_id: uuid_field(v, "book_id")?,
        claim_reference: string_field(v, "claim_reference")?,
        report_date: date_field(v, "report_date")?,
        currency: string_field(v, "currency")?,
        card_party_id: opt_uuid_field(v, "card_party_id")?,
        beneficiary_id: opt_uuid_field(v, "beneficiary_id")?,
        received_channel: string_field(v, "received_channel")?,
        memo: opt_string_field(v, "memo")?,
        lines: list_field(v, "lines", decode_claimlinespec_v)?,
        receipts: list_field(v, "receipts", decode_claimreceiptspec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_expenses_types_registerspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::RegisterSpec, ApiErr> {
    decode_expenses_types_registerspec_v(c.payload)
}

pub fn decode_claimlinespec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::ClaimLineSpec, ApiErr> {
    Ok(crate::finance::expenses::types::ClaimLineSpec {
        description: string_field(v, "description")?,
        expense_date: date_field(v, "expense_date")?,
        category: string_field(v, "category")?,
        paid_by: enum_field::<crate::finance::expenses::types::PaidBy>(v, "paid_by")?,
        amount: opt_string_field(v, "amount")?,
        quantity: opt_string_field(v, "quantity")?,
        rate_kind: opt_enum_field::<crate::finance::expenses::types::RateKind>(v, "rate_kind")?,
        account_id: opt_uuid_field(v, "account_id")?,
        tax_code: opt_string_field(v, "tax_code")?,
        purchase: crate::api::v2::suite::purchase_credit::facts(v)?,
        supplier_invoice: crate::api::v2::suite::purchase_credit::supplier_invoice(v)?,
    })
}

#[allow(dead_code)]
pub fn decode_claimlinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::ClaimLineSpec, ApiErr> {
    decode_claimlinespec_v(c.payload)
}

pub fn decode_claimreceiptspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::ClaimReceiptSpec, ApiErr> {
    Ok(crate::finance::expenses::types::ClaimReceiptSpec {
        line_ordinal: opt_i32_field(v, "line_ordinal")?,
        evidence_id: opt_uuid_field(v, "evidence_id")?,
        media_object_id: opt_uuid_field(v, "media_object_id")?,
        checksum_sha256: opt_string_field(v, "checksum_sha256")?,
        receipt_number: opt_string_field(v, "receipt_number")?,
        issued_date: opt_date_field(v, "issued_date")?,
        amount: opt_string_field(v, "amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_claimreceiptspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::ClaimReceiptSpec, ApiErr> {
    decode_claimreceiptspec_v(c.payload)
}

pub fn decode_expenses_types_resolveduplicatespec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::ResolveDuplicateSpec, ApiErr> {
    Ok(crate::finance::expenses::types::ResolveDuplicateSpec {
        claim_id: uuid_field(v, "claim_id")?,
        resolution: string_field(v, "resolution")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_expenses_types_resolveduplicatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::ResolveDuplicateSpec, ApiErr> {
    decode_expenses_types_resolveduplicatespec_v(c.payload)
}

pub fn decode_expenses_types_submitspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::SubmitSpec, ApiErr> {
    Ok(crate::finance::expenses::types::SubmitSpec {
        claim_id: uuid_field(v, "claim_id")?,
        policy_set_name: string_field(v, "policy_set_name")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_expenses_types_submitspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::SubmitSpec, ApiErr> {
    decode_expenses_types_submitspec_v(c.payload)
}

pub fn decode_syncspec_v(v: &Value) -> Result<crate::finance::expenses::types::SyncSpec, ApiErr> {
    Ok(crate::finance::expenses::types::SyncSpec {
        claim_id: uuid_field(v, "claim_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_syncspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::SyncSpec, ApiErr> {
    decode_syncspec_v(c.payload)
}

pub fn decode_expenses_types_voidspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::VoidSpec, ApiErr> {
    Ok(crate::finance::expenses::types::VoidSpec {
        claim_id: uuid_field(v, "claim_id")?,
        book_id: uuid_field(v, "book_id")?,
        reason: string_field(v, "reason")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_expenses_types_voidspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::VoidSpec, ApiErr> {
    decode_expenses_types_voidspec_v(c.payload)
}

pub fn decode_policyactivatespec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::PolicyActivateSpec, ApiErr> {
    Ok(crate::finance::expenses::types::PolicyActivateSpec {
        profile_id: uuid_field(v, "profile_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_policyactivatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::PolicyActivateSpec, ApiErr> {
    decode_policyactivatespec_v(c.payload)
}

pub fn decode_policyupsertspec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::PolicyUpsertSpec, ApiErr> {
    Ok(crate::finance::expenses::types::PolicyUpsertSpec {
        name: string_field(v, "name")?,
        description: opt_string_field(v, "description")?,
        rates: list_field(v, "rates", decode_policyratespec_v)?,
        activate: bool_field(v, "activate")?,
    })
}

#[allow(dead_code)]
pub fn decode_policyupsertspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::PolicyUpsertSpec, ApiErr> {
    decode_policyupsertspec_v(c.payload)
}

pub fn decode_policyratespec_v(
    v: &Value,
) -> Result<crate::finance::expenses::types::PolicyRateSpec, ApiErr> {
    Ok(crate::finance::expenses::types::PolicyRateSpec {
        rate_kind: enum_field::<crate::finance::expenses::types::RateKind>(v, "rate_kind")?,
        category: opt_string_field(v, "category")?,
        currency: string_field(v, "currency")?,
        rate: string_field(v, "rate")?,
        unit: string_field(v, "unit")?,
        effective_from: date_field(v, "effective_from")?,
        effective_to: opt_date_field(v, "effective_to")?,
    })
}

#[allow(dead_code)]
pub fn decode_policyratespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::expenses::types::PolicyRateSpec, ApiErr> {
    decode_policyratespec_v(c.payload)
}

pub fn decode_appendconfigspec_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::AppendConfigSpec, ApiErr> {
    Ok(crate::finance::extensions::types::AppendConfigSpec {
        pack_id: string_field(v, "pack_id")?,
        pack_version: string_field(v, "pack_version")?,
        rows: list_field(v, "rows", decode_configrowspec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_appendconfigspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::AppendConfigSpec, ApiErr> {
    decode_appendconfigspec_v(c.payload)
}

pub fn decode_configrowspec_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::ConfigRowSpec, ApiErr> {
    Ok(crate::finance::extensions::types::ConfigRowSpec {
        row_key: string_field(v, "row_key")?,
        row_kind: enum_field::<crate::finance::extensions::types::ConfigRowKind>(v, "row_kind")?,
        jurisdiction: string_field(v, "jurisdiction")?,
        effective_from: naive_date_field(v, "effective_from")?,
        effective_to: opt_naive_date_field(v, "effective_to")?,
        payload: value_field(v, "payload")?,
        source_ref: string_field(v, "source_ref")?,
        reviewed_version: opt_string_field(v, "reviewed_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_configrowspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::ConfigRowSpec, ApiErr> {
    decode_configrowspec_v(c.payload)
}

pub fn decode_reviewconfigspec_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::ReviewConfigSpec, ApiErr> {
    Ok(crate::finance::extensions::types::ReviewConfigSpec {
        pack_id: string_field(v, "pack_id")?,
        pack_version: string_field(v, "pack_version")?,
        rows: list_field(v, "rows", decode_configrowref_v)?,
        reviewed_version: string_field(v, "reviewed_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_reviewconfigspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::ReviewConfigSpec, ApiErr> {
    decode_reviewconfigspec_v(c.payload)
}

pub fn decode_configrowref_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::ConfigRowRef, ApiErr> {
    Ok(crate::finance::extensions::types::ConfigRowRef {
        row_key: string_field(v, "row_key")?,
        effective_from: naive_date_field(v, "effective_from")?,
    })
}

#[allow(dead_code)]
pub fn decode_configrowref(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::ConfigRowRef, ApiErr> {
    decode_configrowref_v(c.payload)
}

pub fn decode_extensions_types_activatespec_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::ActivateSpec, ApiErr> {
    Ok(crate::finance::extensions::types::ActivateSpec {
        pack_id: string_field(v, "pack_id")?,
        pack_version: string_field(v, "pack_version")?,
        scope: enum_field::<crate::finance::extensions::types::ActivationScope>(v, "scope")?,
        as_of: naive_date_field(v, "as_of")?,
        reviewed_version: string_field(v, "reviewed_version")?,
        evidence_ref: opt_string_field(v, "evidence_ref")?,
        provider_review: dec_opt_field(v, "provider_review", decode_providerreviewspec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_extensions_types_activatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::ActivateSpec, ApiErr> {
    decode_extensions_types_activatespec_v(c.payload)
}

pub fn decode_providerreviewspec_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::ProviderReviewSpec, ApiErr> {
    Ok(crate::finance::extensions::types::ProviderReviewSpec {
        jurisdiction: string_field(v, "jurisdiction")?,
        accepted: bool_field(v, "accepted")?,
        reviewer_version: string_field(v, "reviewer_version")?,
        detail: opt_string_field(v, "detail")?,
    })
}

#[allow(dead_code)]
pub fn decode_providerreviewspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::ProviderReviewSpec, ApiErr> {
    decode_providerreviewspec_v(c.payload)
}

pub fn decode_extensions_types_registerspec_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::RegisterSpec, ApiErr> {
    Ok(crate::finance::extensions::types::RegisterSpec {
        manifest: value_field(v, "manifest")?,
    })
}

#[allow(dead_code)]
pub fn decode_extensions_types_registerspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::RegisterSpec, ApiErr> {
    decode_extensions_types_registerspec_v(c.payload)
}

pub fn decode_suspendspec_v(
    v: &Value,
) -> Result<crate::finance::extensions::types::SuspendSpec, ApiErr> {
    Ok(crate::finance::extensions::types::SuspendSpec {
        pack_id: string_field(v, "pack_id")?,
        pack_version: string_field(v, "pack_version")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_suspendspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::extensions::types::SuspendSpec, ApiErr> {
    decode_suspendspec_v(c.payload)
}

pub fn decode_recordextractioninput_v(
    v: &Value,
) -> Result<crate::finance::evidence::types::RecordExtractionInput, ApiErr> {
    Ok(crate::finance::evidence::types::RecordExtractionInput {
        evidence_version_id: uuid_field(v, "evidence_version_id")?,
        parser_name: string_field(v, "parser_name")?,
        parser_version: string_field(v, "parser_version")?,
        model_name: opt_string_field(v, "model_name")?,
        model_version: opt_string_field(v, "model_version")?,
        status: enum_field::<crate::finance::evidence::types::ExtractionStatus>(v, "status")?,
        extracted_fields: value_field(v, "extracted_fields")?,
        field_confidences: value_field(v, "field_confidences")?,
        source_refs: value_field(v, "source_refs")?,
        warnings: value_field(v, "warnings")?,
    })
}

#[allow(dead_code)]
pub fn decode_recordextractioninput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::RecordExtractionInput, ApiErr> {
    decode_recordextractioninput_v(c.payload)
}

pub fn decode_reviewextractioninput_v(
    v: &Value,
) -> Result<crate::finance::evidence::types::ReviewExtractionInput, ApiErr> {
    Ok(crate::finance::evidence::types::ReviewExtractionInput {
        run_id: uuid_field(v, "run_id")?,
        decision: enum_field::<crate::finance::evidence::types::ReviewDecision>(v, "decision")?,
        corrected_fields: opt_value_field(v, "corrected_fields")?,
    })
}

#[allow(dead_code)]
pub fn decode_reviewextractioninput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::evidence::types::ReviewExtractionInput, ApiErr> {
    decode_reviewextractioninput_v(c.payload)
}

pub fn decode_fxreversespec_v(
    v: &Value,
) -> Result<crate::finance::fx::types::FxReverseSpec, ApiErr> {
    Ok(crate::finance::fx::types::FxReverseSpec {
        allocation_id: uuid_field(v, "allocation_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_fxreversespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::fx::types::FxReverseSpec, ApiErr> {
    decode_fxreversespec_v(c.payload)
}

pub fn decode_fxrecordspec_v(v: &Value) -> Result<crate::finance::fx::types::FxRecordSpec, ApiErr> {
    Ok(crate::finance::fx::types::FxRecordSpec {
        source_ref: string_field(v, "source_ref")?,
        amount: money_field(v, "amount")?,
        currency: string_field(v, "currency")?,
        party_id: uuid_field(v, "party_id")?,
        book_id: uuid_field(v, "book_id")?,
        funding_account_id: uuid_field(v, "funding_account_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        channel: enum_field::<crate::finance::settlements::types::PaymentChannel>(v, "channel")?,
        evidence_id: opt_uuid_field(v, "evidence_id")?,
        provider_source: dec_opt_field(v, "provider_source", decode_providersource_v)?,
        beneficiary_id: opt_uuid_field(v, "beneficiary_id")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
        targets: list_field(v, "targets", decode_paymenttarget_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_fxrecordspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::fx::types::FxRecordSpec, ApiErr> {
    decode_fxrecordspec_v(c.payload)
}

pub fn decode_manualratespec_v(
    v: &Value,
) -> Result<crate::finance::fx::types::ManualRateSpec, ApiErr> {
    Ok(crate::finance::fx::types::ManualRateSpec {
        version_label: string_field(v, "version_label")?,
        base_currency: string_field(v, "base_currency")?,
        quote_currency: string_field(v, "quote_currency")?,
        rate: decimal_field(v, "rate")?,
        effective_date: date_field(v, "effective_date")?,
        note: string_field(v, "note")?,
    })
}

#[allow(dead_code)]
pub fn decode_manualratespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::fx::types::ManualRateSpec, ApiErr> {
    decode_manualratespec_v(c.payload)
}

pub fn decode_ratepublishspec_v(
    v: &Value,
) -> Result<crate::finance::fx::types::RatePublishSpec, ApiErr> {
    Ok(crate::finance::fx::types::RatePublishSpec {
        source_name: string_field(v, "source_name")?,
        version_label: string_field(v, "version_label")?,
        effective_date: date_field(v, "effective_date")?,
        lines: list_field(v, "lines", decode_rateline_v)?,
        note: opt_string_field(v, "note")?,
    })
}

#[allow(dead_code)]
pub fn decode_ratepublishspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::fx::types::RatePublishSpec, ApiErr> {
    decode_ratepublishspec_v(c.payload)
}

pub fn decode_rateline_v(v: &Value) -> Result<crate::finance::fx::types::RateLine, ApiErr> {
    Ok(crate::finance::fx::types::RateLine {
        base_currency: string_field(v, "base_currency")?,
        quote_currency: string_field(v, "quote_currency")?,
        rate: decimal_field(v, "rate")?,
        value_date: date_field(v, "value_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_rateline(c: &wire::Cmd<'_>) -> Result<crate::finance::fx::types::RateLine, ApiErr> {
    decode_rateline_v(c.payload)
}

pub fn decode_reversalspec_v(v: &Value) -> Result<crate::finance::fx::types::ReversalSpec, ApiErr> {
    Ok(crate::finance::fx::types::ReversalSpec {
        revaluation_id: uuid_field(v, "revaluation_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_reversalspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::fx::types::ReversalSpec, ApiErr> {
    decode_reversalspec_v(c.payload)
}

pub fn decode_revaluationspec_v(
    v: &Value,
) -> Result<crate::finance::fx::types::RevaluationSpec, ApiErr> {
    Ok(crate::finance::fx::types::RevaluationSpec {
        book_id: uuid_field(v, "book_id")?,
        as_of_date: date_field(v, "as_of_date")?,
        policy_version: string_field(v, "policy_version")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_revaluationspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::fx::types::RevaluationSpec, ApiErr> {
    decode_revaluationspec_v(c.payload)
}

pub fn decode_fxunappliedspec_v(
    v: &Value,
) -> Result<crate::finance::fx::types::FxUnappliedSpec, ApiErr> {
    Ok(crate::finance::fx::types::FxUnappliedSpec {
        payment_id: uuid_field(v, "payment_id")?,
        book_id: uuid_field(v, "book_id")?,
        expected_version: opt_i64_field(v, "expected_version")?,
        targets: list_field(v, "targets", decode_paymenttarget_v)?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_fxunappliedspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::fx::types::FxUnappliedSpec, ApiErr> {
    decode_fxunappliedspec_v(c.payload)
}

pub fn decode_intercompany_types_preparespec_v(
    v: &Value,
) -> Result<crate::finance::intercompany::types::PrepareSpec, ApiErr> {
    Ok(crate::finance::intercompany::types::PrepareSpec {
        correlation_id: string_field(v, "correlation_id")?,
        counterpart_entity_id: uuid_field(v, "counterpart_entity_id")?,
        transaction_currency: string_field(v, "transaction_currency")?,
        transaction_amount: money_field(v, "transaction_amount")?,
        accounting_date: date_field(v, "accounting_date")?,
        side_a: dec_field(v, "side_a", decode_sidetreatment_v)?,
        side_b: dec_field(v, "side_b", decode_sidetreatment_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_intercompany_types_preparespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::intercompany::types::PrepareSpec, ApiErr> {
    decode_intercompany_types_preparespec_v(c.payload)
}

pub fn decode_sidetreatment_v(
    v: &Value,
) -> Result<crate::finance::intercompany::types::SideTreatment, ApiErr> {
    Ok(crate::finance::intercompany::types::SideTreatment {
        debit_role: string_field(v, "debit_role")?,
        credit_role: string_field(v, "credit_role")?,
        rate_version_id: opt_uuid_field(v, "rate_version_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_sidetreatment(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::intercompany::types::SideTreatment, ApiErr> {
    decode_sidetreatment_v(c.payload)
}

pub fn decode_inventory_types_adjustmentspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::AdjustmentSpec, ApiErr> {
    Ok(crate::finance::inventory::types::AdjustmentSpec {
        item_id: uuid_field(v, "item_id")?,
        warehouse_id: uuid_field(v, "warehouse_id")?,
        location_id: opt_uuid_field(v, "location_id")?,
        kind: enum_field::<crate::finance::inventory::types::AdjustmentKind>(v, "kind")?,
        qty_delta: opt_decimal_field(v, "qty_delta")?,
        value_delta: opt_money_field(v, "value_delta")?,
        offset_account_number: string_field(v, "offset_account_number")?,
        accounting_date: date_field(v, "accounting_date")?,
        book_id: uuid_field(v, "book_id")?,
        source_document_id: opt_uuid_field(v, "source_document_id")?,
        source_movement_id: opt_uuid_field(v, "source_movement_id")?,
        expected_balance_version: opt_i64_field(v, "expected_balance_version")?,
        reason: opt_string_field(v, "reason")?,
        slot: None,
    })
}

#[allow(dead_code)]
pub fn decode_inventory_types_adjustmentspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::AdjustmentSpec, ApiErr> {
    decode_inventory_types_adjustmentspec_v(c.payload)
}

pub fn decode_costingpolicysetspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::CostingPolicySetSpec, ApiErr> {
    Ok(crate::finance::inventory::types::CostingPolicySetSpec {
        book_id: uuid_field(v, "book_id")?,
        method: opt_string_field(v, "method")?,
        effective_from: date_field(v, "effective_from")?,
    })
}

#[allow(dead_code)]
pub fn decode_costingpolicysetspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::CostingPolicySetSpec, ApiErr> {
    decode_costingpolicysetspec_v(c.payload)
}

pub fn decode_inventory_types_issuespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::IssueSpec, ApiErr> {
    Ok(crate::finance::inventory::types::IssueSpec {
        item_id: uuid_field(v, "item_id")?,
        warehouse_id: uuid_field(v, "warehouse_id")?,
        location_id: opt_uuid_field(v, "location_id")?,
        qty: decimal_field(v, "qty")?,
        uom: opt_string_field(v, "uom")?,
        reservation_id: opt_uuid_field(v, "reservation_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        book_id: uuid_field(v, "book_id")?,
        source_document_id: opt_uuid_field(v, "source_document_id")?,
        source_line_id: opt_uuid_field(v, "source_line_id")?,
        is_return: bool_field(v, "is_return")?,
        offset_account_number: opt_string_field(v, "offset_account_number")?,
        slot: None,
    })
}

#[allow(dead_code)]
pub fn decode_inventory_types_issuespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::IssueSpec, ApiErr> {
    decode_inventory_types_issuespec_v(c.payload)
}

pub fn decode_itemcreatespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::ItemCreateSpec, ApiErr> {
    Ok(crate::finance::inventory::types::ItemCreateSpec {
        sku: string_field(v, "sku")?,
        name: string_field(v, "name")?,
        base_uom: string_field(v, "base_uom")?,
        inventory_account_id: uuid_field(v, "inventory_account_id")?,
        cogs_account_id: uuid_field(v, "cogs_account_id")?,
        adjustment_account_id: uuid_field(v, "adjustment_account_id")?,
        stock_policy: opt_string_field(v, "stock_policy")?,
        uom_conversions: list_field(v, "uom_conversions", decode_uomconversionspec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_itemcreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::ItemCreateSpec, ApiErr> {
    decode_itemcreatespec_v(c.payload)
}

pub fn decode_uomconversionspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::UomConversionSpec, ApiErr> {
    Ok(crate::finance::inventory::types::UomConversionSpec {
        uom: string_field(v, "uom")?,
        per_base: money_field(v, "per_base")?,
    })
}

#[allow(dead_code)]
pub fn decode_uomconversionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::UomConversionSpec, ApiErr> {
    decode_uomconversionspec_v(c.payload)
}

pub fn decode_itemupdatespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::ItemUpdateSpec, ApiErr> {
    Ok(crate::finance::inventory::types::ItemUpdateSpec {
        item_id: uuid_field(v, "item_id")?,
        name: opt_string_field(v, "name")?,
        inventory_account_id: opt_uuid_field(v, "inventory_account_id")?,
        cogs_account_id: opt_uuid_field(v, "cogs_account_id")?,
        adjustment_account_id: opt_uuid_field(v, "adjustment_account_id")?,
        active: opt_bool_field(v, "active")?,
        uom_conversions: list_field(v, "uom_conversions", decode_uomconversionspec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_itemupdatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::ItemUpdateSpec, ApiErr> {
    decode_itemupdatespec_v(c.payload)
}

pub fn decode_locationcreatespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::LocationCreateSpec, ApiErr> {
    Ok(crate::finance::inventory::types::LocationCreateSpec {
        warehouse_id: uuid_field(v, "warehouse_id")?,
        code: string_field(v, "code")?,
        is_default: opt_bool_field(v, "is_default")?,
    })
}

#[allow(dead_code)]
pub fn decode_locationcreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::LocationCreateSpec, ApiErr> {
    decode_locationcreatespec_v(c.payload)
}

pub fn decode_receiptspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::ReceiptSpec, ApiErr> {
    Ok(crate::finance::inventory::types::ReceiptSpec {
        item_id: uuid_field(v, "item_id")?,
        warehouse_id: uuid_field(v, "warehouse_id")?,
        location_id: opt_uuid_field(v, "location_id")?,
        qty: decimal_field(v, "qty")?,
        uom: opt_string_field(v, "uom")?,
        unit_cost: money_field(v, "unit_cost")?,
        offset_account_number: string_field(v, "offset_account_number")?,
        accounting_date: date_field(v, "accounting_date")?,
        book_id: uuid_field(v, "book_id")?,
        source_document_id: opt_uuid_field(v, "source_document_id")?,
        source_line_id: opt_uuid_field(v, "source_line_id")?,
        is_return: bool_field(v, "is_return")?,
        exact_value: None,
        source_movement_id: None,
        slot: None,
    })
}

#[allow(dead_code)]
pub fn decode_receiptspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::ReceiptSpec, ApiErr> {
    decode_receiptspec_v(c.payload)
}

pub fn decode_releasereservationspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::ReleaseReservationSpec, ApiErr> {
    Ok(crate::finance::inventory::types::ReleaseReservationSpec {
        reservation_id: uuid_field(v, "reservation_id")?,
        qty: opt_decimal_field(v, "qty")?,
    })
}

#[allow(dead_code)]
pub fn decode_releasereservationspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::ReleaseReservationSpec, ApiErr> {
    decode_releasereservationspec_v(c.payload)
}

pub fn decode_reservespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::ReserveSpec, ApiErr> {
    Ok(crate::finance::inventory::types::ReserveSpec {
        item_id: uuid_field(v, "item_id")?,
        warehouse_id: uuid_field(v, "warehouse_id")?,
        location_id: opt_uuid_field(v, "location_id")?,
        qty: decimal_field(v, "qty")?,
        uom: opt_string_field(v, "uom")?,
        source_document_id: opt_uuid_field(v, "source_document_id")?,
        expires_on: opt_date_field(v, "expires_on")?,
    })
}

#[allow(dead_code)]
pub fn decode_reservespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::ReserveSpec, ApiErr> {
    decode_reservespec_v(c.payload)
}

pub fn decode_sourcedocumentregisterspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::SourceDocumentRegisterSpec, ApiErr> {
    Ok(
        crate::finance::inventory::types::SourceDocumentRegisterSpec {
            kind: enum_field::<crate::finance::inventory::types::SourceDocumentKind>(v, "kind")?,
            external_ref: opt_string_field(v, "external_ref")?,
            party_id: opt_uuid_field(v, "party_id")?,
            header_id: opt_uuid_field(v, "header_id")?,
            lines: list_field(v, "lines", decode_sourcedocumentlinespec_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_sourcedocumentregisterspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::SourceDocumentRegisterSpec, ApiErr> {
    decode_sourcedocumentregisterspec_v(c.payload)
}

pub fn decode_sourcedocumentlinespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::SourceDocumentLineSpec, ApiErr> {
    Ok(crate::finance::inventory::types::SourceDocumentLineSpec {
        item_id: uuid_field(v, "item_id")?,
        qty: decimal_field(v, "qty")?,
        uom: opt_string_field(v, "uom")?,
        unit_cost: opt_money_field(v, "unit_cost")?,
    })
}

#[allow(dead_code)]
pub fn decode_sourcedocumentlinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::SourceDocumentLineSpec, ApiErr> {
    decode_sourcedocumentlinespec_v(c.payload)
}

pub fn decode_transfercancelspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::TransferCancelSpec, ApiErr> {
    Ok(crate::finance::inventory::types::TransferCancelSpec {
        transfer_id: uuid_field(v, "transfer_id")?,
        cancel_date: date_field(v, "cancel_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_transfercancelspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::TransferCancelSpec, ApiErr> {
    decode_transfercancelspec_v(c.payload)
}

pub fn decode_transferdispatchspec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::TransferDispatchSpec, ApiErr> {
    Ok(crate::finance::inventory::types::TransferDispatchSpec {
        item_id: uuid_field(v, "item_id")?,
        from_warehouse_id: uuid_field(v, "from_warehouse_id")?,
        from_location_id: opt_uuid_field(v, "from_location_id")?,
        to_warehouse_id: uuid_field(v, "to_warehouse_id")?,
        to_location_id: opt_uuid_field(v, "to_location_id")?,
        qty: decimal_field(v, "qty")?,
        uom: opt_string_field(v, "uom")?,
        book_id: uuid_field(v, "book_id")?,
        dispatch_date: date_field(v, "dispatch_date")?,
        source_document_id: opt_uuid_field(v, "source_document_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_transferdispatchspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::TransferDispatchSpec, ApiErr> {
    decode_transferdispatchspec_v(c.payload)
}

pub fn decode_transferreceivespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::TransferReceiveSpec, ApiErr> {
    Ok(crate::finance::inventory::types::TransferReceiveSpec {
        transfer_id: uuid_field(v, "transfer_id")?,
        qty: opt_decimal_field(v, "qty")?,
        receive_date: date_field(v, "receive_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_transferreceivespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::TransferReceiveSpec, ApiErr> {
    decode_transferreceivespec_v(c.payload)
}

pub fn decode_warehousecreatespec_v(
    v: &Value,
) -> Result<crate::finance::inventory::types::WarehouseCreateSpec, ApiErr> {
    Ok(crate::finance::inventory::types::WarehouseCreateSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
    })
}

#[allow(dead_code)]
pub fn decode_warehousecreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::inventory::types::WarehouseCreateSpec, ApiErr> {
    decode_warehousecreatespec_v(c.payload)
}

pub fn decode_newmigrationoperation_v(
    v: &Value,
) -> Result<crate::finance::migration::types::NewMigrationOperation, ApiErr> {
    Ok(crate::finance::migration::types::NewMigrationOperation {
        migration_key: string_field(v, "migration_key")?,
        batch_size: i32_field(v, "batch_size")?,
    })
}

#[allow(dead_code)]
pub fn decode_newmigrationoperation(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::migration::types::NewMigrationOperation, ApiErr> {
    decode_newmigrationoperation_v(c.payload)
}

pub fn decode_payables_types_applyspec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::ApplySpec, ApiErr> {
    Ok(crate::finance::payables::types::ApplySpec {
        source: dec_field(v, "source", decode_payables_types_settlementsourcespec_v)?,
        targets: list_field(v, "targets", decode_payables_types_applytarget_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_applyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::ApplySpec, ApiErr> {
    decode_payables_types_applyspec_v(c.payload)
}

pub fn decode_payables_types_applytarget_v(
    v: &Value,
) -> Result<crate::finance::payables::types::ApplyTarget, ApiErr> {
    Ok(crate::finance::payables::types::ApplyTarget {
        open_item_id: uuid_field(v, "open_item_id")?,
        amount: money_field(v, "amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_applytarget(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::ApplyTarget, ApiErr> {
    decode_payables_types_applytarget_v(c.payload)
}

pub fn decode_payables_types_reversespec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::ReverseSpec, ApiErr> {
    Ok(crate::finance::payables::types::ReverseSpec {
        allocation_id: uuid_field(v, "allocation_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_reversespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::ReverseSpec, ApiErr> {
    decode_payables_types_reversespec_v(c.payload)
}

pub fn decode_payables_types_cancelspec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::CancelSpec, ApiErr> {
    Ok(crate::finance::payables::types::CancelSpec {
        bill_id: uuid_field(v, "bill_id")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_cancelspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::CancelSpec, ApiErr> {
    decode_payables_types_cancelspec_v(c.payload)
}

pub fn decode_payables_types_decidespec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::DecideSpec, ApiErr> {
    Ok(crate::finance::payables::types::DecideSpec {
        bill_id: uuid_field(v, "bill_id")?,
        decision: string_field(v, "decision")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_decidespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::DecideSpec, ApiErr> {
    decode_payables_types_decidespec_v(c.payload)
}

pub fn decode_payables_types_postspec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::PostSpec, ApiErr> {
    Ok(crate::finance::payables::types::PostSpec {
        bill_id: uuid_field(v, "bill_id")?,
        header_id: uuid_field(v, "header_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_postspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::PostSpec, ApiErr> {
    decode_payables_types_postspec_v(c.payload)
}

pub fn decode_payables_types_registerspec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::RegisterSpec, ApiErr> {
    Ok(crate::finance::payables::types::RegisterSpec {
        header_id: uuid_field(v, "header_id")?,
        vendor_reference: string_field(v, "vendor_reference")?,
        vendor_invoice_date: date_field(v, "vendor_invoice_date")?,
        evidence_id: opt_uuid_field(v, "evidence_id")?,
        beneficiary_id: opt_uuid_field(v, "beneficiary_id")?,
        allow_ref_collision: bool_field(v, "allow_ref_collision")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_registerspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::RegisterSpec, ApiErr> {
    decode_payables_types_registerspec_v(c.payload)
}

pub fn decode_payables_types_resolveduplicatespec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::ResolveDuplicateSpec, ApiErr> {
    Ok(crate::finance::payables::types::ResolveDuplicateSpec {
        bill_id: uuid_field(v, "bill_id")?,
        decision: string_field(v, "decision")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_resolveduplicatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::ResolveDuplicateSpec, ApiErr> {
    decode_payables_types_resolveduplicatespec_v(c.payload)
}

pub fn decode_payables_types_submitspec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::SubmitSpec, ApiErr> {
    Ok(crate::finance::payables::types::SubmitSpec {
        bill_id: uuid_field(v, "bill_id")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_submitspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::SubmitSpec, ApiErr> {
    decode_payables_types_submitspec_v(c.payload)
}

pub fn decode_payables_types_closespec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::CloseSpec, ApiErr> {
    Ok(crate::finance::payables::types::CloseSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_closespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::CloseSpec, ApiErr> {
    decode_payables_types_closespec_v(c.payload)
}

pub fn decode_holdspec_v(v: &Value) -> Result<crate::finance::payables::types::HoldSpec, ApiErr> {
    Ok(crate::finance::payables::types::HoldSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        reason: string_field(v, "reason")?,
        due_at: opt_datetime_field(v, "due_at")?,
    })
}

#[allow(dead_code)]
pub fn decode_holdspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::HoldSpec, ApiErr> {
    decode_holdspec_v(c.payload)
}

pub fn decode_payables_types_materializespec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::MaterializeSpec, ApiErr> {
    Ok(crate::finance::payables::types::MaterializeSpec {
        header_id: uuid_field(v, "header_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_materializespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::MaterializeSpec, ApiErr> {
    decode_payables_types_materializespec_v(c.payload)
}

pub fn decode_releaseholdspec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::ReleaseHoldSpec, ApiErr> {
    Ok(crate::finance::payables::types::ReleaseHoldSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        resolution: string_field(v, "resolution")?,
    })
}

#[allow(dead_code)]
pub fn decode_releaseholdspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::ReleaseHoldSpec, ApiErr> {
    decode_releaseholdspec_v(c.payload)
}

pub fn decode_payables_types_writeoffspec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::WriteOffSpec, ApiErr> {
    Ok(crate::finance::payables::types::WriteOffSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_types_writeoffspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::types::WriteOffSpec, ApiErr> {
    decode_payables_types_writeoffspec_v(c.payload)
}

pub fn decode_settlements_types_reversespec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::ReverseSpec, ApiErr> {
    Ok(crate::finance::settlements::types::ReverseSpec {
        allocation_id: uuid_field(v, "allocation_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_settlements_types_reversespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::ReverseSpec, ApiErr> {
    decode_settlements_types_reversespec_v(c.payload)
}

pub fn decode_approvespec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::ApproveSpec, ApiErr> {
    Ok(crate::finance::settlements::types::ApproveSpec {
        intent_id: uuid_field(v, "intent_id")?,
        decision: string_field(v, "decision")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_approvespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::ApproveSpec, ApiErr> {
    decode_approvespec_v(c.payload)
}

pub fn decode_chargebackspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::ChargebackSpec, ApiErr> {
    Ok(crate::finance::settlements::types::ChargebackSpec {
        original_payment_id: uuid_field(v, "original_payment_id")?,
        book_id: uuid_field(v, "book_id")?,
        source_ref: string_field(v, "source_ref")?,
        amount: money_field(v, "amount")?,
        accounting_date: date_field(v, "accounting_date")?,
        evidence_id: opt_uuid_field(v, "evidence_id")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_chargebackspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::ChargebackSpec, ApiErr> {
    decode_chargebackspec_v(c.payload)
}

/// The income tax on a payment or a receipt: `{section, withheld_amount,
/// certificate_ref}`. Absent and `null` both mean none.
pub fn decode_withholding_input(
    v: &Value,
    field: &str,
) -> Result<Option<crate::finance::settlements::withholding::WithholdingInput>, ApiErr> {
    let Some(stated) = opt_value_field(v, field)? else {
        return Ok(None);
    };
    closed_object(
        &stated,
        field,
        &["section", "withheld_amount", "certificate_ref"],
    )?;
    let named = |e: ApiErr| e.field(field);
    Ok(Some(
        crate::finance::settlements::withholding::WithholdingInput {
            section: string_field(&stated, "section").map_err(named)?,
            withheld_amount: opt_money_field(&stated, "withheld_amount").map_err(named)?,
            certificate_ref: opt_string_field(&stated, "certificate_ref").map_err(named)?,
        },
    ))
}

/// What a correction says about the tax: nothing when the key is absent (the
/// original's is carried forward), and "none" when it is `null`.
#[allow(clippy::option_option)]
pub fn decode_corrected_withholding(
    v: &Value,
) -> Result<Option<Option<crate::finance::settlements::withholding::WithholdingInput>>, ApiErr> {
    if v.get("corrected_withholding").is_none() {
        return Ok(None);
    }
    decode_withholding_input(v, "corrected_withholding").map(Some)
}

pub fn decode_recordspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::RecordSpec, ApiErr> {
    Ok(crate::finance::settlements::types::RecordSpec {
        source_ref: string_field(v, "source_ref")?,
        amount: money_field(v, "amount")?,
        currency: string_field(v, "currency")?,
        party_id: uuid_field(v, "party_id")?,
        book_id: uuid_field(v, "book_id")?,
        funding_account_id: uuid_field(v, "funding_account_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        channel: enum_field::<crate::finance::settlements::types::PaymentChannel>(v, "channel")?,
        evidence_id: opt_uuid_field(v, "evidence_id")?,
        provider_source: dec_opt_field(v, "provider_source", decode_providersource_v)?,
        beneficiary_id: opt_uuid_field(v, "beneficiary_id")?,
        targets: list_field(v, "targets", decode_paymenttarget_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_recordspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::RecordSpec, ApiErr> {
    decode_recordspec_v(c.payload)
}

pub fn decode_settlements_types_preparespec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::PrepareSpec, ApiErr> {
    Ok(crate::finance::settlements::types::PrepareSpec {
        party_id: uuid_field(v, "party_id")?,
        book_id: uuid_field(v, "book_id")?,
        targets: list_field(v, "targets", decode_paymenttarget_v)?,
        beneficiary_id: opt_uuid_field(v, "beneficiary_id")?,
        funding_account_id: uuid_field(v, "funding_account_id")?,
        value_date: date_field(v, "value_date")?,
        connector: enum_field::<crate::finance::settlements::types::IntentConnector>(
            v,
            "connector",
        )?,
        paid_by: opt_enum_field::<crate::finance::settlements::types::PaidBy>(v, "paid_by")?,
        paid_reference: opt_string_field(v, "paid_reference")?,
        ttl_secs: opt_i64_field(v, "ttl_secs")?,
    })
}

#[allow(dead_code)]
pub fn decode_settlements_types_preparespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::PrepareSpec, ApiErr> {
    decode_settlements_types_preparespec_v(c.payload)
}

pub fn decode_refundspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::RefundSpec, ApiErr> {
    Ok(crate::finance::settlements::types::RefundSpec {
        original_payment_id: uuid_field(v, "original_payment_id")?,
        book_id: uuid_field(v, "book_id")?,
        source_ref: string_field(v, "source_ref")?,
        amount: money_field(v, "amount")?,
        accounting_date: date_field(v, "accounting_date")?,
        evidence_id: opt_uuid_field(v, "evidence_id")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_refundspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::RefundSpec, ApiErr> {
    decode_refundspec_v(c.payload)
}

pub fn decode_releasespec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::ReleaseSpec, ApiErr> {
    Ok(crate::finance::settlements::types::ReleaseSpec {
        intent_id: uuid_field(v, "intent_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        paid_reference: opt_string_field(v, "paid_reference")?,
    })
}

#[allow(dead_code)]
pub fn decode_releasespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::ReleaseSpec, ApiErr> {
    decode_releasespec_v(c.payload)
}

pub fn decode_unappliedapplyspec_v(
    v: &Value,
) -> Result<crate::finance::settlements::types::UnappliedApplySpec, ApiErr> {
    Ok(crate::finance::settlements::types::UnappliedApplySpec {
        payment_id: uuid_field(v, "payment_id")?,
        book_id: uuid_field(v, "book_id")?,
        expected_version: opt_i64_field(v, "expected_version")?,
        targets: list_field(v, "targets", decode_paymenttarget_v)?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_unappliedapplyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::settlements::types::UnappliedApplySpec, ApiErr> {
    decode_unappliedapplyspec_v(c.payload)
}

pub fn decode_budgetclosespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::BudgetCloseSpec, ApiErr> {
    Ok(crate::finance::procurement::types::BudgetCloseSpec {
        budget_id: uuid_field(v, "budget_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_budgetclosespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::BudgetCloseSpec, ApiErr> {
    decode_budgetclosespec_v(c.payload)
}

pub fn decode_procurement_types_budgetcreatespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::BudgetCreateSpec, ApiErr> {
    Ok(crate::finance::procurement::types::BudgetCreateSpec {
        name: string_field(v, "name")?,
        book_id: opt_uuid_field(v, "book_id")?,
        currency: string_field(v, "currency")?,
        enforcement: string_field(v, "enforcement")?,
        period_start: date_field(v, "period_start")?,
        period_end: date_field(v, "period_end")?,
        limit_amount: money_field(v, "limit_amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_procurement_types_budgetcreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::BudgetCreateSpec, ApiErr> {
    decode_procurement_types_budgetcreatespec_v(c.payload)
}

pub fn decode_matchapplyspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::matching::types::MatchApplySpec, ApiErr> {
    Ok(
        crate::finance::procurement::matching::types::MatchApplySpec {
            bill_id: uuid_field(v, "bill_id")?,
            lines: list_field(v, "lines", decode_matchapplylinespec_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_matchapplyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::matching::types::MatchApplySpec, ApiErr> {
    decode_matchapplyspec_v(c.payload)
}

pub fn decode_matchapplylinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::matching::types::MatchApplyLineSpec, ApiErr> {
    Ok(
        crate::finance::procurement::matching::types::MatchApplyLineSpec {
            bill_line_id: uuid_field(v, "bill_line_id")?,
            po_line_id: uuid_field(v, "po_line_id")?,
            mode: enum_field::<crate::finance::procurement::matching::types::MatchMode>(v, "mode")?,
            allocations: list_field(v, "allocations", decode_receiptallocspec_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_matchapplylinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::matching::types::MatchApplyLineSpec, ApiErr> {
    decode_matchapplylinespec_v(c.payload)
}

pub fn decode_receiptallocspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::matching::types::ReceiptAllocSpec, ApiErr> {
    Ok(
        crate::finance::procurement::matching::types::ReceiptAllocSpec {
            receipt_line_id: uuid_field(v, "receipt_line_id")?,
            qty: decimal_field(v, "qty")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_receiptallocspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::matching::types::ReceiptAllocSpec, ApiErr> {
    decode_receiptallocspec_v(c.payload)
}

pub fn decode_matchdecidespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::matching::types::MatchDecideSpec, ApiErr> {
    Ok(
        crate::finance::procurement::matching::types::MatchDecideSpec {
            match_id: uuid_field(v, "match_id")?,
            decision: string_field(v, "decision")?,
            reason: opt_string_field(v, "reason")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_matchdecidespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::matching::types::MatchDecideSpec, ApiErr> {
    decode_matchdecidespec_v(c.payload)
}

pub fn decode_matchpolicyspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::matching::types::MatchPolicySpec, ApiErr> {
    Ok(
        crate::finance::procurement::matching::types::MatchPolicySpec {
            book_id: opt_uuid_field(v, "book_id")?,
            price_tolerance_pct: money_field(v, "price_tolerance_pct")?,
            qty_tolerance_pct: decimal_field(v, "qty_tolerance_pct")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_matchpolicyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::matching::types::MatchPolicySpec, ApiErr> {
    decode_matchpolicyspec_v(c.payload)
}

pub fn decode_stockreceivespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::matching::types::StockReceiveSpec, ApiErr> {
    Ok(
        crate::finance::procurement::matching::types::StockReceiveSpec {
            receipt_id: uuid_field(v, "receipt_id")?,
            warehouse_id: opt_uuid_field(v, "warehouse_id")?,
            book_id: uuid_field(v, "book_id")?,
            accounting_date: date_field(v, "accounting_date")?,
            offset_account_number: string_field(v, "offset_account_number")?,
            lines: list_field(v, "lines", decode_stockreceivelinespec_v)?,
            accrue_only: opt_list_field(v, "accrue_only", |x| match x {
                Value::String(s) => Uuid::parse_str(s.trim())
                    .map_err(|_| ApiErr::invalid_field("accrue_only", "invalid_uuid")),
                _ => Err(ApiErr::invalid_field("accrue_only", "expected_string")),
            })?
            .unwrap_or_default(),
        },
    )
}

#[allow(dead_code)]
pub fn decode_stockreceivespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::matching::types::StockReceiveSpec, ApiErr> {
    decode_stockreceivespec_v(c.payload)
}

pub fn decode_stockreceivelinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::matching::types::StockReceiveLineSpec, ApiErr> {
    Ok(
        crate::finance::procurement::matching::types::StockReceiveLineSpec {
            receipt_line_id: uuid_field(v, "receipt_line_id")?,
            item_id: uuid_field(v, "item_id")?,
            location_id: opt_uuid_field(v, "location_id")?,
            uom: opt_string_field(v, "uom")?,
            unit_cost: opt_money_field(v, "unit_cost")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_stockreceivelinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::matching::types::StockReceiveLineSpec, ApiErr> {
    decode_stockreceivelinespec_v(c.payload)
}

pub fn decode_pocancelspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::PoCancelSpec, ApiErr> {
    Ok(crate::finance::procurement::types::PoCancelSpec {
        po_id: uuid_field(v, "po_id")?,
        lines: list_field(v, "lines", decode_pocancellinespec_v)?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_pocancelspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::PoCancelSpec, ApiErr> {
    decode_pocancelspec_v(c.payload)
}

pub fn decode_pocancellinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::PoCancelLineSpec, ApiErr> {
    Ok(crate::finance::procurement::types::PoCancelLineSpec {
        po_line_id: uuid_field(v, "po_line_id")?,
        cancel_qty: decimal_field(v, "cancel_qty")?,
    })
}

#[allow(dead_code)]
pub fn decode_pocancellinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::PoCancelLineSpec, ApiErr> {
    decode_pocancellinespec_v(c.payload)
}

pub fn decode_pocreatespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::PoCreateSpec, ApiErr> {
    Ok(crate::finance::procurement::types::PoCreateSpec {
        book_id: opt_uuid_field(v, "book_id")?,
        party_id: uuid_field(v, "party_id")?,
        budget_id: opt_uuid_field(v, "budget_id")?,
        currency: string_field(v, "currency")?,
        po_ref: opt_string_field(v, "po_ref")?,
        lines: list_field(v, "lines", decode_polinespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_pocreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::PoCreateSpec, ApiErr> {
    decode_pocreatespec_v(c.payload)
}

pub fn decode_polinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::PoLineSpec, ApiErr> {
    Ok(crate::finance::procurement::types::PoLineSpec {
        requisition_line_id: opt_uuid_field(v, "requisition_line_id")?,
        line_kind: string_field(v, "line_kind")?,
        description: string_field(v, "description")?,
        catalog_item_id: opt_uuid_field(v, "catalog_item_id")?,
        uom_code: opt_string_field(v, "uom_code")?,
        ordered_qty: decimal_field(v, "ordered_qty")?,
        unit_price: money_field(v, "unit_price")?,
        over_tolerance_pct: money_field(v, "over_tolerance_pct")?,
        account_id: opt_uuid_field(v, "account_id")?,
        dimension_set_id: opt_uuid_field(v, "dimension_set_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_polinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::PoLineSpec, ApiErr> {
    decode_polinespec_v(c.payload)
}

pub fn decode_podecidespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::PoDecideSpec, ApiErr> {
    Ok(crate::finance::procurement::types::PoDecideSpec {
        po_id: uuid_field(v, "po_id")?,
        decision: string_field(v, "decision")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_podecidespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::PoDecideSpec, ApiErr> {
    decode_podecidespec_v(c.payload)
}

pub fn decode_markbilledspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::MarkBilledSpec, ApiErr> {
    Ok(crate::finance::procurement::types::MarkBilledSpec {
        po_id: uuid_field(v, "po_id")?,
        invoice_ref: string_field(v, "invoice_ref")?,
        lines: list_field(v, "lines", decode_markbilledlinespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_markbilledspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::MarkBilledSpec, ApiErr> {
    decode_markbilledspec_v(c.payload)
}

pub fn decode_markbilledlinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::MarkBilledLineSpec, ApiErr> {
    Ok(crate::finance::procurement::types::MarkBilledLineSpec {
        po_line_id: uuid_field(v, "po_line_id")?,
        billed_qty: decimal_field(v, "billed_qty")?,
    })
}

#[allow(dead_code)]
pub fn decode_markbilledlinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::MarkBilledLineSpec, ApiErr> {
    decode_markbilledlinespec_v(c.payload)
}

pub fn decode_markpaidspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::MarkPaidSpec, ApiErr> {
    Ok(crate::finance::procurement::types::MarkPaidSpec {
        po_id: uuid_field(v, "po_id")?,
        settlement_ref: string_field(v, "settlement_ref")?,
        lines: list_field(v, "lines", decode_markpaidlinespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_markpaidspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::MarkPaidSpec, ApiErr> {
    decode_markpaidspec_v(c.payload)
}

pub fn decode_markpaidlinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::MarkPaidLineSpec, ApiErr> {
    Ok(crate::finance::procurement::types::MarkPaidLineSpec {
        po_line_id: uuid_field(v, "po_line_id")?,
        paid_amount: money_field(v, "paid_amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_markpaidlinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::MarkPaidLineSpec, ApiErr> {
    decode_markpaidlinespec_v(c.payload)
}

pub fn decode_poretrycommitspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::PoRetryCommitSpec, ApiErr> {
    Ok(crate::finance::procurement::types::PoRetryCommitSpec {
        po_id: uuid_field(v, "po_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_poretrycommitspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::PoRetryCommitSpec, ApiErr> {
    decode_poretrycommitspec_v(c.payload)
}

pub fn decode_posubmitspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::PoSubmitSpec, ApiErr> {
    Ok(crate::finance::procurement::types::PoSubmitSpec {
        po_id: uuid_field(v, "po_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_posubmitspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::PoSubmitSpec, ApiErr> {
    decode_posubmitspec_v(c.payload)
}

pub fn decode_receipttolerancedecidespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::ReceiptToleranceDecideSpec, ApiErr> {
    Ok(
        crate::finance::procurement::types::ReceiptToleranceDecideSpec {
            receipt_id: uuid_field(v, "receipt_id")?,
            decision: string_field(v, "decision")?,
            reason: opt_string_field(v, "reason")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_receipttolerancedecidespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::ReceiptToleranceDecideSpec, ApiErr> {
    decode_receipttolerancedecidespec_v(c.payload)
}

pub fn decode_receiptrecordspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::ReceiptRecordSpec, ApiErr> {
    Ok(crate::finance::procurement::types::ReceiptRecordSpec {
        po_id: uuid_field(v, "po_id")?,
        doc_kind: string_field(v, "doc_kind")?,
        receipt_ref: string_field(v, "receipt_ref")?,
        doc_date: date_field(v, "doc_date")?,
        evidence_id: opt_uuid_field(v, "evidence_id")?,
        lines: list_field(v, "lines", decode_receiptlinespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_receiptrecordspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::ReceiptRecordSpec, ApiErr> {
    decode_receiptrecordspec_v(c.payload)
}

pub fn decode_receiptreceivespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::ReceiptReceiveSpec, ApiErr> {
    Ok(crate::finance::procurement::types::ReceiptReceiveSpec {
        record: decode_receiptrecordspec_v(v)?,
        warehouse_id: opt_uuid_field(v, "warehouse_id")?,
        location_id: opt_uuid_field(v, "location_id")?,
        book_id: uuid_field(v, "book_id")?,
        grni_account_number: opt_string_field(v, "grni_account_number")?,
        stock_adjustment_account_number: opt_string_field(v, "stock_adjustment_account_number")?,
    })
}

#[allow(dead_code)]
pub fn decode_receiptreceivespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::ReceiptReceiveSpec, ApiErr> {
    decode_receiptreceivespec_v(c.payload)
}

pub fn decode_receiptlinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::ReceiptLineSpec, ApiErr> {
    Ok(crate::finance::procurement::types::ReceiptLineSpec {
        po_line_id: uuid_field(v, "po_line_id")?,
        quantity: decimal_field(v, "quantity")?,
    })
}

#[allow(dead_code)]
pub fn decode_receiptlinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::ReceiptLineSpec, ApiErr> {
    decode_receiptlinespec_v(c.payload)
}

pub fn decode_requisitioncancelspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::RequisitionCancelSpec, ApiErr> {
    Ok(crate::finance::procurement::types::RequisitionCancelSpec {
        requisition_id: uuid_field(v, "requisition_id")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_requisitioncancelspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::RequisitionCancelSpec, ApiErr> {
    decode_requisitioncancelspec_v(c.payload)
}

pub fn decode_requisitionconvertspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::RequisitionConvertSpec, ApiErr> {
    Ok(crate::finance::procurement::types::RequisitionConvertSpec {
        requisition_id: uuid_field(v, "requisition_id")?,
        party_id: uuid_field(v, "party_id")?,
        lines: list_field(v, "lines", decode_polinespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_requisitionconvertspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::RequisitionConvertSpec, ApiErr> {
    decode_requisitionconvertspec_v(c.payload)
}

pub fn decode_requisitioncreatespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::RequisitionCreateSpec, ApiErr> {
    Ok(crate::finance::procurement::types::RequisitionCreateSpec {
        book_id: opt_uuid_field(v, "book_id")?,
        budget_id: opt_uuid_field(v, "budget_id")?,
        party_id: opt_uuid_field(v, "party_id")?,
        currency: string_field(v, "currency")?,
        needed_by: opt_date_field(v, "needed_by")?,
        justification: opt_string_field(v, "justification")?,
        lines: list_field(v, "lines", decode_requisitionlinespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_requisitioncreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::RequisitionCreateSpec, ApiErr> {
    decode_requisitioncreatespec_v(c.payload)
}

pub fn decode_requisitionlinespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::RequisitionLineSpec, ApiErr> {
    Ok(crate::finance::procurement::types::RequisitionLineSpec {
        line_kind: string_field(v, "line_kind")?,
        description: string_field(v, "description")?,
        catalog_item_id: opt_uuid_field(v, "catalog_item_id")?,
        uom_code: opt_string_field(v, "uom_code")?,
        quantity: decimal_field(v, "quantity")?,
        estimated_unit_price: money_field(v, "estimated_unit_price")?,
        account_id: opt_uuid_field(v, "account_id")?,
        dimension_set_id: opt_uuid_field(v, "dimension_set_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_requisitionlinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::RequisitionLineSpec, ApiErr> {
    decode_requisitionlinespec_v(c.payload)
}

pub fn decode_requisitiondecidespec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::RequisitionDecideSpec, ApiErr> {
    Ok(crate::finance::procurement::types::RequisitionDecideSpec {
        requisition_id: uuid_field(v, "requisition_id")?,
        decision: string_field(v, "decision")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_requisitiondecidespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::RequisitionDecideSpec, ApiErr> {
    decode_requisitiondecidespec_v(c.payload)
}

pub fn decode_requisitionretryspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::RequisitionRetrySpec, ApiErr> {
    Ok(crate::finance::procurement::types::RequisitionRetrySpec {
        requisition_id: uuid_field(v, "requisition_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_requisitionretryspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::RequisitionRetrySpec, ApiErr> {
    decode_requisitionretryspec_v(c.payload)
}

pub fn decode_requisitionsubmitspec_v(
    v: &Value,
) -> Result<crate::finance::procurement::types::RequisitionSubmitSpec, ApiErr> {
    Ok(crate::finance::procurement::types::RequisitionSubmitSpec {
        requisition_id: uuid_field(v, "requisition_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_requisitionsubmitspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::procurement::types::RequisitionSubmitSpec, ApiErr> {
    decode_requisitionsubmitspec_v(c.payload)
}

pub fn decode_allocationrunspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::AllocationRunSpec, ApiErr> {
    Ok(crate::finance::projects::types::AllocationRunSpec {
        driver_id: uuid_field(v, "driver_id")?,
        pool_amount: money_field(v, "pool_amount")?,
        currency: string_field(v, "currency")?,
        source_ref: string_field(v, "source_ref")?,
        as_of: date_field(v, "as_of")?,
    })
}

#[allow(dead_code)]
pub fn decode_allocationrunspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::AllocationRunSpec, ApiErr> {
    decode_allocationrunspec_v(c.payload)
}

pub fn decode_budgettransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::BudgetTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::BudgetTransitionSpec {
        budget_id: uuid_field(v, "budget_id")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_budgettransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::BudgetTransitionSpec, ApiErr> {
    decode_budgettransitionspec_v(c.payload)
}

pub fn decode_projects_types_budgetcreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::BudgetCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::BudgetCreateSpec {
        project_id: uuid_field(v, "project_id")?,
        name: string_field(v, "name")?,
        currency: string_field(v, "currency")?,
        enforcement: string_field(v, "enforcement")?,
        period_start: date_field(v, "period_start")?,
        period_end: date_field(v, "period_end")?,
        limit_amount: money_field(v, "limit_amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_projects_types_budgetcreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::BudgetCreateSpec, ApiErr> {
    decode_projects_types_budgetcreatespec_v(c.payload)
}

pub fn decode_commitmenttransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::CommitmentTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::CommitmentTransitionSpec {
        commitment_id: uuid_field(v, "commitment_id")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_commitmenttransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::CommitmentTransitionSpec, ApiErr> {
    decode_commitmenttransitionspec_v(c.payload)
}

pub fn decode_commitmentconsumespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::CommitmentConsumeSpec, ApiErr> {
    Ok(crate::finance::projects::types::CommitmentConsumeSpec {
        commitment_id: uuid_field(v, "commitment_id")?,
        amount: money_field(v, "amount")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_commitmentconsumespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::CommitmentConsumeSpec, ApiErr> {
    decode_commitmentconsumespec_v(c.payload)
}

pub fn decode_commitmentcreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::CommitmentCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::CommitmentCreateSpec {
        project_id: uuid_field(v, "project_id")?,
        budget_id: opt_uuid_field(v, "budget_id")?,
        approval_id: opt_uuid_field(v, "approval_id")?,
        party_id: opt_uuid_field(v, "party_id")?,
        description: string_field(v, "description")?,
        currency: string_field(v, "currency")?,
        amount: money_field(v, "amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_commitmentcreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::CommitmentCreateSpec, ApiErr> {
    decode_commitmentcreatespec_v(c.payload)
}

pub fn decode_commitmentreleasespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::CommitmentReleaseSpec, ApiErr> {
    Ok(crate::finance::projects::types::CommitmentReleaseSpec {
        commitment_id: uuid_field(v, "commitment_id")?,
        amount: opt_money_field(v, "amount")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_commitmentreleasespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::CommitmentReleaseSpec, ApiErr> {
    decode_commitmentreleasespec_v(c.payload)
}

pub fn decode_costentrycreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::CostEntryCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::CostEntryCreateSpec {
        project_id: uuid_field(v, "project_id")?,
        cost_center_id: opt_uuid_field(v, "cost_center_id")?,
        supplier_party_id: opt_uuid_field(v, "supplier_party_id")?,
        entry_date: date_field(v, "entry_date")?,
        description: string_field(v, "description")?,
        currency: string_field(v, "currency")?,
        amount: money_field(v, "amount")?,
        classification: string_field(v, "classification")?,
        dedupe_key: string_field(v, "dedupe_key")?,
    })
}

#[allow(dead_code)]
pub fn decode_costentrycreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::CostEntryCreateSpec, ApiErr> {
    decode_costentrycreatespec_v(c.payload)
}

pub fn decode_costentrytransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::CostEntryTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::CostEntryTransitionSpec {
        cost_entry_id: uuid_field(v, "cost_entry_id")?,
        transition: string_field(v, "transition")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_costentrytransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::CostEntryTransitionSpec, ApiErr> {
    decode_costentrytransitionspec_v(c.payload)
}

pub fn decode_costcentercreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::CostCenterCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::CostCenterCreateSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
        manager_id: opt_uuid_field(v, "manager_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_costcentercreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::CostCenterCreateSpec, ApiErr> {
    decode_costcentercreatespec_v(c.payload)
}

pub fn decode_drivercreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::DriverCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::DriverCreateSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
        spec: value_field(v, "spec")?,
    })
}

#[allow(dead_code)]
pub fn decode_drivercreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::DriverCreateSpec, ApiErr> {
    decode_drivercreatespec_v(c.payload)
}

pub fn decode_entrybillingspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::EntryBillingSpec, ApiErr> {
    Ok(crate::finance::projects::types::EntryBillingSpec {
        entry_kind: string_field(v, "entry_kind")?,
        entry_id: uuid_field(v, "entry_id")?,
        billed_ref: string_field(v, "billed_ref")?,
    })
}

#[allow(dead_code)]
pub fn decode_entrybillingspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::EntryBillingSpec, ApiErr> {
    decode_entrybillingspec_v(c.payload)
}

pub fn decode_milestonecreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::MilestoneCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::MilestoneCreateSpec {
        project_id: uuid_field(v, "project_id")?,
        seq: i32_field(v, "seq")?,
        name: string_field(v, "name")?,
        due_date: opt_date_field(v, "due_date")?,
        amount: opt_money_field(v, "amount")?,
        currency: opt_string_field(v, "currency")?,
    })
}

#[allow(dead_code)]
pub fn decode_milestonecreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::MilestoneCreateSpec, ApiErr> {
    decode_milestonecreatespec_v(c.payload)
}

pub fn decode_milestonetransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::MilestoneTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::MilestoneTransitionSpec {
        milestone_id: uuid_field(v, "milestone_id")?,
        transition: string_field(v, "transition")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_milestonetransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::MilestoneTransitionSpec, ApiErr> {
    decode_milestonetransitionspec_v(c.payload)
}

pub fn decode_projectcreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::ProjectCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::ProjectCreateSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
        book_id: opt_uuid_field(v, "book_id")?,
        customer_party_id: opt_uuid_field(v, "customer_party_id")?,
        cost_center_id: opt_uuid_field(v, "cost_center_id")?,
        default_rate_profile_id: opt_uuid_field(v, "default_rate_profile_id")?,
        currency: string_field(v, "currency")?,
        start_date: opt_date_field(v, "start_date")?,
        end_date: opt_date_field(v, "end_date")?,
        privacy: string_field(v, "privacy")?,
    })
}

#[allow(dead_code)]
pub fn decode_projectcreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::ProjectCreateSpec, ApiErr> {
    decode_projectcreatespec_v(c.payload)
}

pub fn decode_projecttransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::ProjectTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::ProjectTransitionSpec {
        project_id: uuid_field(v, "project_id")?,
        transition: string_field(v, "transition")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_projecttransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::ProjectTransitionSpec, ApiErr> {
    decode_projecttransitionspec_v(c.payload)
}

pub fn decode_rateprofilecreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::RateProfileCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::RateProfileCreateSpec {
        name: string_field(v, "name")?,
        currency: string_field(v, "currency")?,
    })
}

#[allow(dead_code)]
pub fn decode_rateprofilecreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::RateProfileCreateSpec, ApiErr> {
    decode_rateprofilecreatespec_v(c.payload)
}

pub fn decode_rateversioncreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::RateVersionCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::RateVersionCreateSpec {
        rate_profile_id: uuid_field(v, "rate_profile_id")?,
        effective_from: date_field(v, "effective_from")?,
        effective_to: opt_date_field(v, "effective_to")?,
        lines: list_field(v, "lines", decode_ratelinespec_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_rateversioncreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::RateVersionCreateSpec, ApiErr> {
    decode_rateversioncreatespec_v(c.payload)
}

pub fn decode_ratelinespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::RateLineSpec, ApiErr> {
    Ok(crate::finance::projects::types::RateLineSpec {
        rate_key: string_field(v, "rate_key")?,
        unit_price: money_field(v, "unit_price")?,
    })
}

#[allow(dead_code)]
pub fn decode_ratelinespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::RateLineSpec, ApiErr> {
    decode_ratelinespec_v(c.payload)
}

pub fn decode_rateversiontransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::RateVersionTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::RateVersionTransitionSpec {
        rate_version_id: uuid_field(v, "rate_version_id")?,
        transition: string_field(v, "transition")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_rateversiontransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::RateVersionTransitionSpec, ApiErr> {
    decode_rateversiontransitionspec_v(c.payload)
}

pub fn decode_templateversionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TemplateVersionSpec, ApiErr> {
    Ok(crate::finance::projects::types::TemplateVersionSpec {
        template_id: uuid_field(v, "template_id")?,
        effective_from: date_field(v, "effective_from")?,
        spec: value_field(v, "spec")?,
    })
}

#[allow(dead_code)]
pub fn decode_templateversionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TemplateVersionSpec, ApiErr> {
    decode_templateversionspec_v(c.payload)
}

pub fn decode_templatecancelspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TemplateCancelSpec, ApiErr> {
    Ok(crate::finance::projects::types::TemplateCancelSpec {
        template_id: uuid_field(v, "template_id")?,
        effective: string_field(v, "effective")?,
        as_of: date_field(v, "as_of")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_templatecancelspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TemplateCancelSpec, ApiErr> {
    decode_templatecancelspec_v(c.payload)
}

pub fn decode_templatecreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TemplateCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::TemplateCreateSpec {
        code: string_field(v, "code")?,
        book_id: uuid_field(v, "book_id")?,
        project_id: opt_uuid_field(v, "project_id")?,
        party_id: uuid_field(v, "party_id")?,
        document_kind: string_field(v, "document_kind")?,
        generation_mode: string_field(v, "generation_mode")?,
        currency: string_field(v, "currency")?,
        frequency: string_field(v, "frequency")?,
        start_date: date_field(v, "start_date")?,
        end_date: opt_date_field(v, "end_date")?,
        cycles_total: opt_i32_field(v, "cycles_total")?,
        renewal: string_field(v, "renewal")?,
        renewal_cycles: opt_i32_field(v, "renewal_cycles")?,
        max_renewals: opt_i32_field(v, "max_renewals")?,
        spec: value_field(v, "spec")?,
    })
}

#[allow(dead_code)]
pub fn decode_templatecreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TemplateCreateSpec, ApiErr> {
    decode_templatecreatespec_v(c.payload)
}

pub fn decode_occurrencegeneratespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::OccurrenceGenerateSpec, ApiErr> {
    Ok(crate::finance::projects::types::OccurrenceGenerateSpec {
        template_id: uuid_field(v, "template_id")?,
        occurrence_key: opt_string_field(v, "occurrence_key")?,
    })
}

#[allow(dead_code)]
pub fn decode_occurrencegeneratespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::OccurrenceGenerateSpec, ApiErr> {
    decode_occurrencegeneratespec_v(c.payload)
}

pub fn decode_templaterenewspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TemplateRenewSpec, ApiErr> {
    Ok(crate::finance::projects::types::TemplateRenewSpec {
        template_id: uuid_field(v, "template_id")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_templaterenewspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TemplateRenewSpec, ApiErr> {
    decode_templaterenewspec_v(c.payload)
}

pub fn decode_occurrencerepairspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::OccurrenceRepairSpec, ApiErr> {
    Ok(crate::finance::projects::types::OccurrenceRepairSpec {
        template_id: uuid_field(v, "template_id")?,
        occurrence_key: string_field(v, "occurrence_key")?,
    })
}

#[allow(dead_code)]
pub fn decode_occurrencerepairspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::OccurrenceRepairSpec, ApiErr> {
    decode_occurrencerepairspec_v(c.payload)
}

pub fn decode_recurringscanspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::RecurringScanSpec, ApiErr> {
    Ok(crate::finance::projects::types::RecurringScanSpec {
        template_id: opt_uuid_field(v, "template_id")?,
        as_of: date_field(v, "as_of")?,
        enqueue: bool_field(v, "enqueue")?,
    })
}

#[allow(dead_code)]
pub fn decode_recurringscanspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::RecurringScanSpec, ApiErr> {
    decode_recurringscanspec_v(c.payload)
}

pub fn decode_templatetransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TemplateTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::TemplateTransitionSpec {
        template_id: uuid_field(v, "template_id")?,
        transition: string_field(v, "transition")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_templatetransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TemplateTransitionSpec, ApiErr> {
    decode_templatetransitionspec_v(c.payload)
}

pub fn decode_usagerecordspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::UsageRecordSpec, ApiErr> {
    Ok(crate::finance::projects::types::UsageRecordSpec {
        template_id: uuid_field(v, "template_id")?,
        period_key: string_field(v, "period_key")?,
        usage_key: string_field(v, "usage_key")?,
        quantity: decimal_field(v, "quantity")?,
        uom_code: opt_string_field(v, "uom_code")?,
        memo: opt_string_field(v, "memo")?,
    })
}

#[allow(dead_code)]
pub fn decode_usagerecordspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::UsageRecordSpec, ApiErr> {
    decode_usagerecordspec_v(c.payload)
}

pub fn decode_timeentrycreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TimeEntryCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::TimeEntryCreateSpec {
        project_id: uuid_field(v, "project_id")?,
        cost_center_id: opt_uuid_field(v, "cost_center_id")?,
        worker_principal_id: uuid_field(v, "worker_principal_id")?,
        worker_kind: string_field(v, "worker_kind")?,
        rate_key: string_field(v, "rate_key")?,
        work_date: date_field(v, "work_date")?,
        hours: decimal_field(v, "hours")?,
        classification: string_field(v, "classification")?,
        memo: opt_string_field(v, "memo")?,
    })
}

#[allow(dead_code)]
pub fn decode_timeentrycreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TimeEntryCreateSpec, ApiErr> {
    decode_timeentrycreatespec_v(c.payload)
}

pub fn decode_timeentrypricespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TimeEntryPriceSpec, ApiErr> {
    Ok(crate::finance::projects::types::TimeEntryPriceSpec {
        time_entry_id: uuid_field(v, "time_entry_id")?,
        rate_profile_id: opt_uuid_field(v, "rate_profile_id")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_timeentrypricespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TimeEntryPriceSpec, ApiErr> {
    decode_timeentrypricespec_v(c.payload)
}

pub fn decode_timeentrytransitionspec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::TimeEntryTransitionSpec, ApiErr> {
    Ok(crate::finance::projects::types::TimeEntryTransitionSpec {
        time_entry_id: uuid_field(v, "time_entry_id")?,
        transition: string_field(v, "transition")?,
        expected_version: i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_timeentrytransitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::TimeEntryTransitionSpec, ApiErr> {
    decode_timeentrytransitionspec_v(c.payload)
}

pub fn decode_wipevaluatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::WipEvaluateSpec, ApiErr> {
    Ok(crate::finance::projects::types::WipEvaluateSpec {
        project_id: uuid_field(v, "project_id")?,
        policy_id: uuid_field(v, "policy_id")?,
        as_of: date_field(v, "as_of")?,
    })
}

#[allow(dead_code)]
pub fn decode_wipevaluatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::WipEvaluateSpec, ApiErr> {
    decode_wipevaluatespec_v(c.payload)
}

pub fn decode_wiprecognizespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::WipRecognizeSpec, ApiErr> {
    Ok(crate::finance::projects::types::WipRecognizeSpec {
        project_id: uuid_field(v, "project_id")?,
        policy_id: uuid_field(v, "policy_id")?,
        as_of: date_field(v, "as_of")?,
        approval_id: uuid_field(v, "approval_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_wiprecognizespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::WipRecognizeSpec, ApiErr> {
    decode_wiprecognizespec_v(c.payload)
}

pub fn decode_wippolicycreatespec_v(
    v: &Value,
) -> Result<crate::finance::projects::types::WipPolicyCreateSpec, ApiErr> {
    Ok(crate::finance::projects::types::WipPolicyCreateSpec {
        code: string_field(v, "code")?,
        name: string_field(v, "name")?,
        method: string_field(v, "method")?,
    })
}

#[allow(dead_code)]
pub fn decode_wippolicycreatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::projects::types::WipPolicyCreateSpec, ApiErr> {
    decode_wippolicycreatespec_v(c.payload)
}

pub fn decode_receivables_types_applyspec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::ApplySpec, ApiErr> {
    Ok(crate::finance::receivables::types::ApplySpec {
        source: dec_field(v, "source", decode_receivables_types_settlementsourcespec_v)?,
        targets: list_field(v, "targets", decode_receivables_types_applytarget_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_receivables_types_applyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::ApplySpec, ApiErr> {
    decode_receivables_types_applyspec_v(c.payload)
}

pub fn decode_receivables_types_applytarget_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::ApplyTarget, ApiErr> {
    Ok(crate::finance::receivables::types::ApplyTarget {
        open_item_id: uuid_field(v, "open_item_id")?,
        amount: money_field(v, "amount")?,
    })
}

#[allow(dead_code)]
pub fn decode_receivables_types_applytarget(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::ApplyTarget, ApiErr> {
    decode_receivables_types_applytarget_v(c.payload)
}

pub fn decode_receivables_types_reversespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::ReverseSpec, ApiErr> {
    Ok(crate::finance::receivables::types::ReverseSpec {
        allocation_id: uuid_field(v, "allocation_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_receivables_types_reversespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::ReverseSpec, ApiErr> {
    decode_receivables_types_reversespec_v(c.payload)
}

pub fn decode_receivables_types_closespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::CloseSpec, ApiErr> {
    Ok(crate::finance::receivables::types::CloseSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_receivables_types_closespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::CloseSpec, ApiErr> {
    decode_receivables_types_closespec_v(c.payload)
}

pub fn decode_disputespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::DisputeSpec, ApiErr> {
    Ok(crate::finance::receivables::types::DisputeSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        reason: string_field(v, "reason")?,
        due_at: opt_datetime_field(v, "due_at")?,
    })
}

#[allow(dead_code)]
pub fn decode_disputespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::DisputeSpec, ApiErr> {
    decode_disputespec_v(c.payload)
}

pub fn decode_receivables_types_materializespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::MaterializeSpec, ApiErr> {
    Ok(crate::finance::receivables::types::MaterializeSpec {
        header_id: uuid_field(v, "header_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_receivables_types_materializespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::MaterializeSpec, ApiErr> {
    decode_receivables_types_materializespec_v(c.payload)
}

pub fn decode_promisespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::PromiseSpec, ApiErr> {
    Ok(crate::finance::receivables::types::PromiseSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        promised_date: date_field(v, "promised_date")?,
        note: opt_string_field(v, "note")?,
    })
}

#[allow(dead_code)]
pub fn decode_promisespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::PromiseSpec, ApiErr> {
    decode_promisespec_v(c.payload)
}

pub fn decode_resolvedisputespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::ResolveDisputeSpec, ApiErr> {
    Ok(crate::finance::receivables::types::ResolveDisputeSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        resolution: string_field(v, "resolution")?,
    })
}

#[allow(dead_code)]
pub fn decode_resolvedisputespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::ResolveDisputeSpec, ApiErr> {
    decode_resolvedisputespec_v(c.payload)
}

pub fn decode_receivables_types_writeoffspec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::WriteOffSpec, ApiErr> {
    Ok(crate::finance::receivables::types::WriteOffSpec {
        open_item_id: uuid_field(v, "open_item_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_receivables_types_writeoffspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::WriteOffSpec, ApiErr> {
    decode_receivables_types_writeoffspec_v(c.payload)
}

pub fn decode_convertquotespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::ConvertQuoteSpec, ApiErr> {
    Ok(crate::finance::receivables::types::ConvertQuoteSpec {
        quote_header_id: uuid_field(v, "quote_header_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_convertquotespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::types::ConvertQuoteSpec, ApiErr> {
    decode_convertquotespec_v(c.payload)
}

pub fn decode_reconciliation_service_adjustmentspec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::AdjustmentSpec, ApiErr> {
    Ok(
        crate::finance::reconciliation::service::types::AdjustmentSpec {
            session_id: uuid_field(v, "session_id")?,
            bank_line_id: uuid_field(v, "bank_line_id")?,
            classification: enum_field::<
                crate::finance::reconciliation::service::types::AdjustmentKind,
            >(v, "classification")?,
            counterpart_account_id: uuid_field(v, "counterpart_account_id")?,
            reason: string_field(v, "reason")?,
            evidence_id: opt_uuid_field(v, "evidence_id")?,
            approval_id: opt_uuid_field(v, "approval_id")?,
            accounting_date: opt_date_field(v, "accounting_date")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_reconciliation_service_adjustmentspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::AdjustmentSpec, ApiErr> {
    decode_reconciliation_service_adjustmentspec_v(c.payload)
}

pub fn decode_generatespec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::GenerateSpec, ApiErr> {
    Ok(
        crate::finance::reconciliation::service::types::GenerateSpec {
            session_id: uuid_field(v, "session_id")?,
            policy: dec_field(v, "policy", decode_tolerancepolicy_v)?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_generatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::GenerateSpec, ApiErr> {
    decode_generatespec_v(c.payload)
}

pub fn decode_ignorespec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::IgnoreSpec, ApiErr> {
    Ok(crate::finance::reconciliation::service::types::IgnoreSpec {
        session_id: uuid_field(v, "session_id")?,
        bank_line_id: uuid_field(v, "bank_line_id")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_ignorespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::IgnoreSpec, ApiErr> {
    decode_ignorespec_v(c.payload)
}

pub fn decode_parkspec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::ParkSpec, ApiErr> {
    Ok(crate::finance::reconciliation::service::types::ParkSpec {
        session_id: uuid_field(v, "session_id")?,
        bank_line_id: uuid_field(v, "bank_line_id")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_parkspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::ParkSpec, ApiErr> {
    decode_parkspec_v(c.payload)
}

pub fn decode_commitspec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::CommitSpec, ApiErr> {
    Ok(crate::finance::reconciliation::service::types::CommitSpec {
        match_id: uuid_field(v, "match_id")?,
        expected_version: opt_i64_field(v, "expected_version")?,
        accounting_date: opt_date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_commitspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::CommitSpec, ApiErr> {
    decode_commitspec_v(c.payload)
}

pub fn decode_confirmspec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::ConfirmSpec, ApiErr> {
    Ok(
        crate::finance::reconciliation::service::types::ConfirmSpec {
            match_id: uuid_field(v, "match_id")?,
            expected_version: opt_i64_field(v, "expected_version")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_confirmspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::ConfirmSpec, ApiErr> {
    decode_confirmspec_v(c.payload)
}

pub fn decode_rejectspec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::RejectSpec, ApiErr> {
    Ok(crate::finance::reconciliation::service::types::RejectSpec {
        match_id: uuid_field(v, "match_id")?,
        reason: opt_string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_rejectspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::RejectSpec, ApiErr> {
    decode_rejectspec_v(c.payload)
}

pub fn decode_reconciliation_service_reversespec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::ReverseSpec, ApiErr> {
    Ok(
        crate::finance::reconciliation::service::types::ReverseSpec {
            match_id: uuid_field(v, "match_id")?,
            expected_version: opt_i64_field(v, "expected_version")?,
            accounting_date: date_field(v, "accounting_date")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_reconciliation_service_reversespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::ReverseSpec, ApiErr> {
    decode_reconciliation_service_reversespec_v(c.payload)
}

pub fn decode_reconciliation_service_closespec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::CloseSpec, ApiErr> {
    Ok(crate::finance::reconciliation::service::types::CloseSpec {
        session_id: uuid_field(v, "session_id")?,
        expected_version: opt_i64_field(v, "expected_version")?,
    })
}

#[allow(dead_code)]
pub fn decode_reconciliation_service_closespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::CloseSpec, ApiErr> {
    decode_reconciliation_service_closespec_v(c.payload)
}

pub fn decode_opensessionspec_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::service::types::OpenSessionSpec, ApiErr> {
    Ok(
        crate::finance::reconciliation::service::types::OpenSessionSpec {
            bank_account_id: uuid_field(v, "bank_account_id")?,
            window_start: date_field(v, "window_start")?,
            window_end: date_field(v, "window_end")?,
            opening_balance: money_field(v, "opening_balance")?,
            closing_balance: money_field(v, "closing_balance")?,
            statement_reference: opt_string_field(v, "statement_reference")?,
        },
    )
}

#[allow(dead_code)]
pub fn decode_opensessionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::service::types::OpenSessionSpec, ApiErr> {
    decode_opensessionspec_v(c.payload)
}

pub fn decode_executebillingspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::ExecuteBillingSpec, ApiErr> {
    Ok(crate::finance::revenue::types::ExecuteBillingSpec {
        contract_id: uuid_field(v, "contract_id")?,
        billing_event_id: uuid_field(v, "billing_event_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
        document_ref: opt_string_field(v, "document_ref")?,
    })
}

#[allow(dead_code)]
pub fn decode_executebillingspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::ExecuteBillingSpec, ApiErr> {
    decode_executebillingspec_v(c.payload)
}

pub fn decode_revenue_types_activatespec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::ActivateSpec, ApiErr> {
    Ok(crate::finance::revenue::types::ActivateSpec {
        contract_id: uuid_field(v, "contract_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_revenue_types_activatespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::ActivateSpec, ApiErr> {
    decode_revenue_types_activatespec_v(c.payload)
}

pub fn decode_revenue_types_cancelspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::CancelSpec, ApiErr> {
    Ok(crate::finance::revenue::types::CancelSpec {
        contract_id: uuid_field(v, "contract_id")?,
        reason: string_field(v, "reason")?,
    })
}

#[allow(dead_code)]
pub fn decode_revenue_types_cancelspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::CancelSpec, ApiErr> {
    decode_revenue_types_cancelspec_v(c.payload)
}

pub fn decode_completespec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::CompleteSpec, ApiErr> {
    Ok(crate::finance::revenue::types::CompleteSpec {
        contract_id: uuid_field(v, "contract_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_completespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::CompleteSpec, ApiErr> {
    decode_completespec_v(c.payload)
}

pub fn decode_createcontractspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::CreateContractSpec, ApiErr> {
    Ok(crate::finance::revenue::types::CreateContractSpec {
        code: string_field(v, "code")?,
        party_id: opt_uuid_field(v, "party_id")?,
        currency: string_field(v, "currency")?,
        recognition_profile: string_field(v, "recognition_profile")?,
        transaction_price: string_field(v, "transaction_price")?,
        obligations: list_field(v, "obligations", decode_obligationspec_v)?,
        billing_schedule: list_field(v, "billing_schedule", decode_billingeventspec_v)?,
        deferral_account_number: string_field(v, "deferral_account_number")?,
        revenue_account_number: string_field(v, "revenue_account_number")?,
        billing_account_number: string_field(v, "billing_account_number")?,
        source_refs: list_field(v, "source_refs", decode_commands_envelope_sourceref_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_createcontractspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::CreateContractSpec, ApiErr> {
    decode_createcontractspec_v(c.payload)
}

pub fn decode_obligationspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::ObligationSpec, ApiErr> {
    Ok(crate::finance::revenue::types::ObligationSpec {
        obligation_key: string_field(v, "obligation_key")?,
        description: string_field(v, "description")?,
        allocated_price: string_field(v, "allocated_price")?,
        service_start: date_field(v, "service_start")?,
        service_end: date_field(v, "service_end")?,
    })
}

#[allow(dead_code)]
pub fn decode_obligationspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::ObligationSpec, ApiErr> {
    decode_obligationspec_v(c.payload)
}

pub fn decode_billingeventspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::BillingEventSpec, ApiErr> {
    Ok(crate::finance::revenue::types::BillingEventSpec {
        billing_date: date_field(v, "billing_date")?,
        amount: string_field(v, "amount")?,
        document_ref: opt_string_field(v, "document_ref")?,
    })
}

#[allow(dead_code)]
pub fn decode_billingeventspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::BillingEventSpec, ApiErr> {
    decode_billingeventspec_v(c.payload)
}

pub fn decode_commands_envelope_sourceref_v(
    v: &Value,
) -> Result<crate::finance::commands::envelope::SourceRef, ApiErr> {
    Ok(crate::finance::commands::envelope::SourceRef {
        kind: string_field(v, "kind")?,
        id: string_field(v, "id")?,
        version: opt_string_field(v, "version")?,
    })
}

#[allow(dead_code)]
pub fn decode_commands_envelope_sourceref(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::commands::envelope::SourceRef, ApiErr> {
    decode_commands_envelope_sourceref_v(c.payload)
}

pub fn decode_modifyspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::ModifySpec, ApiErr> {
    Ok(crate::finance::revenue::types::ModifySpec {
        contract_id: uuid_field(v, "contract_id")?,
        expected_version_no: i64_field(v, "expected_version_no")?,
        effective_date: date_field(v, "effective_date")?,
        modification_kind: string_field(v, "modification_kind")?,
        recognition_profile: string_field(v, "recognition_profile")?,
        transaction_price: string_field(v, "transaction_price")?,
        obligations: list_field(v, "obligations", decode_obligationspec_v)?,
        billing_schedule: list_field(v, "billing_schedule", decode_billingeventspec_v)?,
        deferral_account_number: string_field(v, "deferral_account_number")?,
        revenue_account_number: string_field(v, "revenue_account_number")?,
        billing_account_number: string_field(v, "billing_account_number")?,
        source_refs: list_field(v, "source_refs", decode_commands_envelope_sourceref_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_modifyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::ModifySpec, ApiErr> {
    decode_modifyspec_v(c.payload)
}

pub fn decode_positionspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::PositionSpec, ApiErr> {
    Ok(crate::finance::revenue::types::PositionSpec {
        contract_id: uuid_field(v, "contract_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_positionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::PositionSpec, ApiErr> {
    decode_positionspec_v(c.payload)
}

pub fn decode_issuecreditspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::IssueCreditSpec, ApiErr> {
    Ok(crate::finance::revenue::types::IssueCreditSpec {
        contract_id: uuid_field(v, "contract_id")?,
        book_id: uuid_field(v, "book_id")?,
        credit_date: date_field(v, "credit_date")?,
        amount: string_field(v, "amount")?,
        reason: string_field(v, "reason")?,
        document_ref: opt_string_field(v, "document_ref")?,
    })
}

#[allow(dead_code)]
pub fn decode_issuecreditspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::IssueCreditSpec, ApiErr> {
    decode_issuecreditspec_v(c.payload)
}

pub fn decode_executerecognitionspec_v(
    v: &Value,
) -> Result<crate::finance::revenue::types::ExecuteRecognitionSpec, ApiErr> {
    Ok(crate::finance::revenue::types::ExecuteRecognitionSpec {
        contract_id: uuid_field(v, "contract_id")?,
        occurrence_id: uuid_field(v, "occurrence_id")?,
        book_id: uuid_field(v, "book_id")?,
        accounting_date: date_field(v, "accounting_date")?,
    })
}

#[allow(dead_code)]
pub fn decode_executerecognitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::ExecuteRecognitionSpec, ApiErr> {
    decode_executerecognitionspec_v(c.payload)
}

pub fn decode_scanspec_v(v: &Value) -> Result<crate::finance::revenue::types::ScanSpec, ApiErr> {
    Ok(crate::finance::revenue::types::ScanSpec {
        contract_id: opt_uuid_field(v, "contract_id")?,
        kind: string_field(v, "kind")?,
        as_of: date_field(v, "as_of")?,
        enqueue: bool_field(v, "enqueue")?,
    })
}

#[allow(dead_code)]
pub fn decode_scanspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::revenue::types::ScanSpec, ApiErr> {
    decode_scanspec_v(c.payload)
}

pub fn decode_simulation_types_applyspec_v(
    v: &Value,
) -> Result<crate::finance::simulation::types::ApplySpec, ApiErr> {
    Ok(crate::finance::simulation::types::ApplySpec {
        scenario_id: uuid_field(v, "scenario_id")?,
        approver_spec: crate::finance::workflow::approval::caller_spec(value_field(
            v,
            "approver_spec",
        )?),
        ttl_secs: opt_i64_field(v, "ttl_secs")?,
        request_nonce: i64_field(v, "request_nonce")?,
    })
}

#[allow(dead_code)]
pub fn decode_simulation_types_applyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::simulation::types::ApplySpec, ApiErr> {
    decode_simulation_types_applyspec_v(c.payload)
}

pub fn decode_openspec_v(v: &Value) -> Result<crate::finance::simulation::types::OpenSpec, ApiErr> {
    Ok(crate::finance::simulation::types::OpenSpec {
        manifest_id: uuid_field(v, "manifest_id")?,
        label: string_field(v, "label")?,
        assumptions: value_field(v, "assumptions")?,
        limits: dec_opt_field(v, "limits", decode_simulationlimits_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_openspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::simulation::types::OpenSpec, ApiErr> {
    decode_openspec_v(c.payload)
}

pub fn decode_simulationlimits_v(
    v: &Value,
) -> Result<crate::finance::simulation::types::SimulationLimits, ApiErr> {
    Ok(crate::finance::simulation::types::SimulationLimits {
        max_baseline_lines: i64_field(v, "max_baseline_lines")?,
        max_hypothetical_lines: i64_field(v, "max_hypothetical_lines")?,
        max_batches: i64_field(v, "max_batches")?,
        max_statement_ms: opt_i64_field(v, "max_statement_ms")?,
    })
}

#[allow(dead_code)]
pub fn decode_simulationlimits(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::simulation::types::SimulationLimits, ApiErr> {
    decode_simulationlimits_v(c.payload)
}

pub fn decode_simulation_types_postspec_v(
    v: &Value,
) -> Result<crate::finance::simulation::types::PostSpec, ApiErr> {
    Ok(crate::finance::simulation::types::PostSpec {
        scenario_id: uuid_field(v, "scenario_id")?,
        journal_payload: value_field(v, "journal_payload")?,
        source_refs: list_field(v, "source_refs", decode_commands_envelope_sourceref_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_simulation_types_postspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::simulation::types::PostSpec, ApiErr> {
    decode_simulation_types_postspec_v(c.payload)
}

pub fn decode_runspec_v(v: &Value) -> Result<crate::finance::simulation::types::RunSpec, ApiErr> {
    Ok(crate::finance::simulation::types::RunSpec {
        scenario_id: uuid_field(v, "scenario_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_runspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::simulation::types::RunSpec, ApiErr> {
    decode_runspec_v(c.payload)
}

pub fn decode_capturespec_v(
    v: &Value,
) -> Result<crate::finance::temporal::types::CaptureSpec, ApiErr> {
    Ok(crate::finance::temporal::types::CaptureSpec {
        report_kind: string_field(v, "report_kind")?,
        book_id: opt_uuid_field(v, "book_id")?,
        window_from: opt_date_field(v, "window_from")?,
        accounting_cutoff: date_field(v, "accounting_cutoff")?,
    })
}

#[allow(dead_code)]
pub fn decode_capturespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::temporal::types::CaptureSpec, ApiErr> {
    decode_capturespec_v(c.payload)
}

pub fn decode_assumptionspec_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::AssumptionSpec, ApiErr> {
    Ok(crate::finance::treasury::types::AssumptionSpec {
        kind: string_field(v, "kind")?,
        amount: money_field(v, "amount")?,
        currency: crate::finance::context::values::CurrencyCode::parse(&string_field(
            v, "currency",
        )?)
        .map_err(|_| ApiErr::invalid_field("currency", "invalid_currency"))?,
        expected_date: date_field(v, "expected_date")?,
        source_label: string_field(v, "source_label")?,
        source_as_of: date_field(v, "source_as_of")?,
        party_id: opt_uuid_field(v, "party_id")?,
        note: opt_string_field(v, "note")?,
    })
}

#[allow(dead_code)]
pub fn decode_assumptionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::AssumptionSpec, ApiErr> {
    decode_assumptionspec_v(c.payload)
}

pub fn decode_withdrawspec_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::WithdrawSpec, ApiErr> {
    Ok(crate::finance::treasury::types::WithdrawSpec {
        assumption_id: uuid_field(v, "assumption_id")?,
        note: opt_string_field(v, "note")?,
    })
}

#[allow(dead_code)]
pub fn decode_withdrawspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::WithdrawSpec, ApiErr> {
    decode_withdrawspec_v(c.payload)
}

pub fn decode_cashaccountspec_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::CashAccountSpec, ApiErr> {
    Ok(crate::finance::treasury::types::CashAccountSpec {
        cash_key: string_field(v, "cash_key")?,
        account_id: uuid_field(v, "account_id")?,
        bank_account_id: opt_uuid_field(v, "bank_account_id")?,
        role: string_field(v, "role")?,
        currency: crate::finance::context::values::CurrencyCode::parse(&string_field(
            v, "currency",
        )?)
        .map_err(|_| ApiErr::invalid_field("currency", "invalid_currency"))?,
        restricted_amount: money_field(v, "restricted_amount")?,
        restricted_reason: opt_string_field(v, "restricted_reason")?,
        status: string_field(v, "status")?,
    })
}

#[allow(dead_code)]
pub fn decode_cashaccountspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::CashAccountSpec, ApiErr> {
    decode_cashaccountspec_v(c.payload)
}

pub fn decode_forecastspec_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::ForecastSpec, ApiErr> {
    Ok(crate::finance::treasury::types::ForecastSpec {
        as_of: date_field(v, "as_of")?,
        source_max_age_secs: i64_field(v, "source_max_age_secs")?,
        notes: opt_string_field(v, "notes")?,
    })
}

#[allow(dead_code)]
pub fn decode_forecastspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::ForecastSpec, ApiErr> {
    decode_forecastspec_v(c.payload)
}

pub fn decode_scenariospec_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::ScenarioSpec, ApiErr> {
    Ok(crate::finance::treasury::types::ScenarioSpec {
        base_run_id: uuid_field(v, "base_run_id")?,
        label: string_field(v, "label")?,
        model: dec_field(v, "model", decode_scenariomodel_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_scenariospec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::ScenarioSpec, ApiErr> {
    decode_scenariospec_v(c.payload)
}

pub fn decode_scenariomodel_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::ScenarioModel, ApiErr> {
    Ok(crate::finance::treasury::types::ScenarioModel {
        receipt_haircut_percent: decimal_field(v, "receipt_haircut_percent")?,
        payment_delay_weeks: i32_field(v, "payment_delay_weeks")?,
        extra_outflows: list_field(v, "extra_outflows", decode_scenariooutflow_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_scenariomodel(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::ScenarioModel, ApiErr> {
    decode_scenariomodel_v(c.payload)
}

pub fn decode_scenariooutflow_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::ScenarioOutflow, ApiErr> {
    Ok(crate::finance::treasury::types::ScenarioOutflow {
        week_index: i32_field(v, "week_index")?,
        amount: money_field(v, "amount")?,
        note: string_field(v, "note")?,
    })
}

#[allow(dead_code)]
pub fn decode_scenariooutflow(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::ScenarioOutflow, ApiErr> {
    decode_scenariooutflow_v(c.payload)
}

pub fn decode_treasury_types_applyspec_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::ApplySpec, ApiErr> {
    Ok(crate::finance::treasury::types::ApplySpec {
        suggestion_id: uuid_field(v, "suggestion_id")?,
        connector: enum_field::<crate::finance::settlements::types::IntentConnector>(
            v,
            "connector",
        )?,
        ttl_secs: opt_i64_field(v, "ttl_secs")?,
    })
}

#[allow(dead_code)]
pub fn decode_treasury_types_applyspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::ApplySpec, ApiErr> {
    decode_treasury_types_applyspec_v(c.payload)
}

pub fn decode_suggestionspec_v(
    v: &Value,
) -> Result<crate::finance::treasury::types::SuggestionSpec, ApiErr> {
    Ok(crate::finance::treasury::types::SuggestionSpec {
        kind: string_field(v, "kind")?,
        forecast_run_id: opt_uuid_field(v, "forecast_run_id")?,
        party_id: uuid_field(v, "party_id")?,
        beneficiary_id: uuid_field(v, "beneficiary_id")?,
        funding_account_id: uuid_field(v, "funding_account_id")?,
        value_date: date_field(v, "value_date")?,
        targets: list_field(v, "targets", decode_paymenttarget_v)?,
        note: opt_string_field(v, "note")?,
    })
}

#[allow(dead_code)]
pub fn decode_suggestionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::treasury::types::SuggestionSpec, ApiErr> {
    decode_suggestionspec_v(c.payload)
}

pub fn decode_newapproval_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::NewApproval, ApiErr> {
    Ok(crate::finance::workflow::types::NewApproval {
        operation: string_field(v, "operation")?,
        contract_version: i32_field(v, "contract_version")?,
        bound_digest: string_field(v, "bound_digest")?,
        source_kind: opt_string_field(v, "source_kind")?,
        source_id: opt_string_field(v, "source_id")?,
        source_version: opt_i64_field(v, "source_version")?,
        amount: opt_string_field(v, "amount")?,
        currency: opt_string_field(v, "currency")?,
        beneficiary_id: opt_uuid_field(v, "beneficiary_id")?,
        beneficiary_revision: opt_i64_field(v, "beneficiary_revision")?,
        policy_versions: value_field(v, "policy_versions")?,
        approver_spec: value_field(v, "approver_spec")?,
        ttl_secs: opt_i64_field(v, "ttl_secs")?,
        impact_preview: value_field(v, "impact_preview")?,
        proposal_ref: opt_string_field(v, "proposal_ref")?,
        request_nonce: i64_field(v, "request_nonce")?,
        create_work_item: bool_field(v, "create_work_item")?,
        book_id: opt_uuid_field(v, "book_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_newapproval(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::NewApproval, ApiErr> {
    decode_newapproval_v(c.payload)
}

pub fn decode_executeinput_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::ExecuteInput, ApiErr> {
    Ok(crate::finance::workflow::types::ExecuteInput {
        intent: value_field(v, "intent")?,
        preview_id: opt_uuid_field(v, "preview_id")?,
        approval_id: opt_uuid_field(v, "approval_id")?,
        observed: dec_field(v, "observed", decode_observedfacts_v)?,
    })
}

#[allow(dead_code)]
pub fn decode_executeinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::ExecuteInput, ApiErr> {
    decode_executeinput_v(c.payload)
}

pub fn decode_observedfacts_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::ObservedFacts, ApiErr> {
    Ok(crate::finance::workflow::types::ObservedFacts {
        source_version: opt_i64_field(v, "source_version")?,
        beneficiary_revision: opt_i64_field(v, "beneficiary_revision")?,
    })
}

#[allow(dead_code)]
pub fn decode_observedfacts(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::ObservedFacts, ApiErr> {
    decode_observedfacts_v(c.payload)
}

pub fn decode_workflow_types_policyinput_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::PolicyInput, ApiErr> {
    Ok(crate::finance::workflow::types::PolicyInput {
        command_type: string_field(v, "command_type")?,
        contract_version: i32_field(v, "contract_version")?,
        book_id: opt_uuid_field(v, "book_id")?,
        target: opt_value_field(v, "target")?,
        payload_digest: string_field(v, "payload_digest")?,
        facts: value_field(v, "facts")?,
    })
}

#[allow(dead_code)]
pub fn decode_workflow_types_policyinput(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::PolicyInput, ApiErr> {
    decode_workflow_types_policyinput_v(c.payload)
}

pub fn decode_newpolicyset_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::NewPolicySet, ApiErr> {
    Ok(crate::finance::workflow::types::NewPolicySet {
        name: string_field(v, "name")?,
        description: opt_string_field(v, "description")?,
        default_effect: enum_field::<crate::finance::workflow::types::PolicyEffect>(
            v,
            "default_effect",
        )?,
        rules: list_field(v, "rules", decode_newpolicyrule_v)?,
        activate: bool_field(v, "activate")?,
    })
}

#[allow(dead_code)]
pub fn decode_newpolicyset(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::NewPolicySet, ApiErr> {
    decode_newpolicyset_v(c.payload)
}

pub fn decode_newpolicyrule_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::NewPolicyRule, ApiErr> {
    Ok(crate::finance::workflow::types::NewPolicyRule {
        rule_key: string_field(v, "rule_key")?,
        name: string_field(v, "name")?,
        ordinal: i32_field(v, "ordinal")?,
        effect: enum_field::<crate::finance::workflow::types::PolicyEffect>(v, "effect")?,
        condition: value_field(v, "condition")?,
        approval_spec: opt_value_field(v, "approval_spec")?,
    })
}

#[allow(dead_code)]
pub fn decode_newpolicyrule(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::NewPolicyRule, ApiErr> {
    decode_newpolicyrule_v(c.payload)
}

pub fn decode_newpreview_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::NewPreview, ApiErr> {
    Ok(crate::finance::workflow::types::NewPreview {
        command_type: string_field(v, "command_type")?,
        contract_version: i32_field(v, "contract_version")?,
        book_id: opt_uuid_field(v, "book_id")?,
        bound_digest: string_field(v, "bound_digest")?,
        target: opt_value_field(v, "target")?,
        intended_effects: value_field(v, "intended_effects")?,
        plan_extra: value_field(v, "plan_extra")?,
        evidence_refs: value_field(v, "evidence_refs")?,
        policy_set_name: string_field(v, "policy_set_name")?,
        policy_facts: value_field(v, "policy_facts")?,
        ttl_secs: opt_i64_field(v, "ttl_secs")?,
    })
}

#[allow(dead_code)]
pub fn decode_newpreview(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::NewPreview, ApiErr> {
    decode_newpreview_v(c.payload)
}

pub fn decode_newworkitem_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::NewWorkItem, ApiErr> {
    Ok(crate::finance::workflow::types::NewWorkItem {
        item_type: string_field(v, "item_type")?,
        book_id: opt_uuid_field(v, "book_id")?,
        source_kind: opt_string_field(v, "source_kind")?,
        source_id: opt_string_field(v, "source_id")?,
        source_version: opt_i64_field(v, "source_version")?,
        title_key: string_field(v, "title_key")?,
        safe_parameters: value_field(v, "safe_parameters")?,
        reason_code: opt_string_field(v, "reason_code")?,
        priority: i32_field(v, "priority")?,
        due_at: opt_datetime_field(v, "due_at")?,
        queue: string_field(v, "queue")?,
        available_actions: value_field(v, "available_actions")?,
        blocked_reasons: value_field(v, "blocked_reasons")?,
        evidence_refs: value_field(v, "evidence_refs")?,
        required: bool_field(v, "required")?,
        dedupe_key: string_field(v, "dedupe_key")?,
    })
}

#[allow(dead_code)]
pub fn decode_newworkitem(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::NewWorkItem, ApiErr> {
    decode_newworkitem_v(c.payload)
}

pub fn decode_transitionspec_v(
    v: &Value,
) -> Result<crate::finance::workflow::types::TransitionSpec, ApiErr> {
    Ok(crate::finance::workflow::types::TransitionSpec {
        to: enum_field::<crate::finance::workflow::types::WorkItemStatus>(v, "to")?,
        worker: opt_string_field(v, "worker")?,
        fencing: opt_i64_field(v, "fencing")?,
        resolution: opt_string_field(v, "resolution")?,
        snoozed_until: opt_datetime_field(v, "snoozed_until")?,
        blocked_reasons: opt_value_field(v, "blocked_reasons")?,
    })
}

#[allow(dead_code)]
pub fn decode_transitionspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::workflow::types::TransitionSpec, ApiErr> {
    decode_transitionspec_v(c.payload)
}

pub fn decode_findingquery_v(
    v: &Value,
) -> Result<crate::finance::controls::types::FindingQuery, ApiErr> {
    Ok(crate::finance::controls::types::FindingQuery {
        state: opt_enum_field::<crate::finance::controls::types::FindingState>(v, "state")?,
        control_key: opt_string_field(v, "control_key")?,
        limit: i64_field(v, "limit")?,
    })
}

#[allow(dead_code)]
pub fn decode_findingquery(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::controls::types::FindingQuery, ApiErr> {
    decode_findingquery_v(c.payload)
}

pub fn decode_billfilter_v(
    v: &Value,
) -> Result<crate::finance::payables::rows::BillFilter, ApiErr> {
    Ok(crate::finance::payables::rows::BillFilter {
        party_id: opt_uuid_field(v, "party_id")?,
        lifecycle: opt_enum_field::<crate::finance::payables::types::BillLifecycle>(
            v,
            "lifecycle",
        )?,
        cursor: opt_string_field(v, "cursor")?,
        limit: i64_field(v, "limit")?,
    })
}

#[allow(dead_code)]
pub fn decode_billfilter(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::rows::BillFilter, ApiErr> {
    decode_billfilter_v(c.payload)
}

pub fn decode_payables_rows_openitemfilter_v(
    v: &Value,
) -> Result<crate::finance::payables::rows::OpenItemFilter, ApiErr> {
    Ok(crate::finance::payables::rows::OpenItemFilter {
        party_id: opt_uuid_field(v, "party_id")?,
        lifecycle: opt_enum_field::<crate::finance::payables::types::OpenItemLifecycle>(
            v,
            "lifecycle",
        )?,
        hold_state: opt_enum_field::<crate::finance::payables::types::HoldState>(v, "hold_state")?,
        cursor: opt_string_field(v, "cursor")?,
        limit: i64_field(v, "limit")?,
    })
}

#[allow(dead_code)]
pub fn decode_payables_rows_openitemfilter(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::payables::rows::OpenItemFilter, ApiErr> {
    decode_payables_rows_openitemfilter_v(c.payload)
}

pub fn decode_receivables_rows_openitemfilter_v(
    v: &Value,
) -> Result<crate::finance::receivables::rows::OpenItemFilter, ApiErr> {
    Ok(crate::finance::receivables::rows::OpenItemFilter {
        party_id: opt_uuid_field(v, "party_id")?,
        lifecycle: opt_enum_field::<crate::finance::receivables::types::OpenItemLifecycle>(
            v,
            "lifecycle",
        )?,
        dispute_state: opt_enum_field::<crate::finance::receivables::types::DisputeState>(
            v,
            "dispute_state",
        )?,
        cursor: opt_string_field(v, "cursor")?,
        limit: i64_field(v, "limit")?,
    })
}

#[allow(dead_code)]
pub fn decode_receivables_rows_openitemfilter(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::receivables::rows::OpenItemFilter, ApiErr> {
    decode_receivables_rows_openitemfilter_v(c.payload)
}

pub fn decode_agingspec_v(
    v: &Value,
) -> Result<crate::finance::reporting::sme::types::AgingSpec, ApiErr> {
    Ok(crate::finance::reporting::sme::types::AgingSpec {
        as_of: date_field(v, "as_of")?,
        party_id: opt_uuid_field(v, "party_id")?,
        book_id: opt_uuid_field(v, "book_id")?,
        currency: opt_string_field(v, "currency")?,
        bucket_days: opt_list_field(v, "bucket_days", i64_v)?,
        limit: i64_field(v, "limit")?,
        cursor: opt_string_field(v, "cursor")?,
    })
}

#[allow(dead_code)]
pub fn decode_agingspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reporting::sme::types::AgingSpec, ApiErr> {
    decode_agingspec_v(c.payload)
}

pub fn decode_statementspec_v(
    v: &Value,
) -> Result<crate::finance::reporting::sme::types::StatementSpec, ApiErr> {
    Ok(crate::finance::reporting::sme::types::StatementSpec {
        party_id: uuid_field(v, "party_id")?,
        from: date_field(v, "from")?,
        to: date_field(v, "to")?,
        book_id: opt_uuid_field(v, "book_id")?,
        currency: opt_string_field(v, "currency")?,
        limit: i64_field(v, "limit")?,
        cursor: opt_string_field(v, "cursor")?,
    })
}

#[allow(dead_code)]
pub fn decode_statementspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reporting::sme::types::StatementSpec, ApiErr> {
    decode_statementspec_v(c.payload)
}

pub fn decode_tieoutspec_v(
    v: &Value,
) -> Result<crate::finance::reporting::sme::types::TieOutSpec, ApiErr> {
    Ok(crate::finance::reporting::sme::types::TieOutSpec {
        as_of: date_field(v, "as_of")?,
        book_id: opt_uuid_field(v, "book_id")?,
        currency: opt_string_field(v, "currency")?,
    })
}

#[allow(dead_code)]
pub fn decode_tieoutspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reporting::sme::types::TieOutSpec, ApiErr> {
    decode_tieoutspec_v(c.payload)
}

pub fn decode_moneysnapshotspec_v(
    v: &Value,
) -> Result<crate::finance::reporting::sme::types::MoneySnapshotSpec, ApiErr> {
    Ok(crate::finance::reporting::sme::types::MoneySnapshotSpec {
        as_of: date_field(v, "as_of")?,
        book_id: opt_uuid_field(v, "book_id")?,
        currency: opt_string_field(v, "currency")?,
    })
}

#[allow(dead_code)]
pub fn decode_moneysnapshotspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reporting::sme::types::MoneySnapshotSpec, ApiErr> {
    decode_moneysnapshotspec_v(c.payload)
}

pub fn decode_activityspec_v(
    v: &Value,
) -> Result<crate::finance::temporal::types::ActivitySpec, ApiErr> {
    Ok(crate::finance::temporal::types::ActivitySpec {
        book_id: opt_uuid_field(v, "book_id")?,
        from: opt_date_field(v, "from")?,
        to: date_field(v, "to")?,
        manifest_id: opt_uuid_field(v, "manifest_id")?,
        account_id: opt_uuid_field(v, "account_id")?,
        currency: opt_string_field(v, "currency")?,
        cursor: opt_string_field(v, "cursor")?,
        limit: opt_i64_field(v, "limit")?,
    })
}

#[allow(dead_code)]
pub fn decode_activityspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::temporal::types::ActivitySpec, ApiErr> {
    decode_activityspec_v(c.payload)
}

pub fn decode_linesspec_v(v: &Value) -> Result<crate::finance::temporal::types::LinesSpec, ApiErr> {
    Ok(crate::finance::temporal::types::LinesSpec {
        book_id: opt_uuid_field(v, "book_id")?,
        from: opt_date_field(v, "from")?,
        to: opt_date_field(v, "to")?,
        manifest_id: opt_uuid_field(v, "manifest_id")?,
        account_id: opt_uuid_field(v, "account_id")?,
        currency: opt_string_field(v, "currency")?,
        cursor: opt_string_field(v, "cursor")?,
        limit: opt_i64_field(v, "limit")?,
    })
}

#[allow(dead_code)]
pub fn decode_linesspec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::temporal::types::LinesSpec, ApiErr> {
    decode_linesspec_v(c.payload)
}

pub fn decode_lineagespec_v(
    v: &Value,
) -> Result<crate::finance::temporal::types::LineageSpec, ApiErr> {
    Ok(crate::finance::temporal::types::LineageSpec {
        journal_id: opt_uuid_field(v, "journal_id")?,
        line_id: opt_uuid_field(v, "line_id")?,
        manifest_id: opt_uuid_field(v, "manifest_id")?,
        account_id: opt_uuid_field(v, "account_id")?,
        bound_at_manifest: bool_field(v, "bound_at_manifest")?,
    })
}

#[allow(dead_code)]
pub fn decode_lineagespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::temporal::types::LineageSpec, ApiErr> {
    decode_lineagespec_v(c.payload)
}

pub fn decode_coveragespec_v(
    v: &Value,
) -> Result<crate::finance::temporal::types::CoverageSpec, ApiErr> {
    Ok(crate::finance::temporal::types::CoverageSpec {
        book_id: opt_uuid_field(v, "book_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_coveragespec(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::temporal::types::CoverageSpec, ApiErr> {
    decode_coveragespec_v(c.payload)
}

pub fn decode_consmember_v(
    v: &Value,
) -> Result<crate::finance::consolidation::types::ConsMember, ApiErr> {
    Ok(crate::finance::consolidation::types::ConsMember {
        member_id: uuid_field(v, "member_id")?,
        cons_group_id: uuid_field(v, "cons_group_id")?,
        source_entity_id: uuid_field(v, "source_entity_id")?,
        source_tenant_id: uuid_field(v, "source_tenant_id")?,
        source_book_id: uuid_field(v, "source_book_id")?,
        ownership_pct: money_field(v, "ownership_pct")?,
        effective_from: date_field(v, "effective_from")?,
        effective_to: opt_date_field(v, "effective_to")?,
        included: bool_field(v, "included")?,
        status: enum_field::<crate::finance::consolidation::types::MemberStatus>(v, "status")?,
        authorized_by: uuid_field(v, "authorized_by")?,
        authorized_principal_kind: string_field(v, "authorized_principal_kind")?,
        authorized_membership_id: uuid_field(v, "authorized_membership_id")?,
        authorized_version: i32_field(v, "authorized_version")?,
        version: i64_field(v, "version")?,
        created_command_id: uuid_field(v, "created_command_id")?,
    })
}

#[allow(dead_code)]
pub fn decode_consmember(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::consolidation::types::ConsMember, ApiErr> {
    decode_consmember_v(c.payload)
}

pub fn decode_lease_v(v: &Value) -> Result<crate::finance::jobs::types::Lease, ApiErr> {
    Ok(crate::finance::jobs::types::Lease {
        owner: string_field(v, "owner")?,
        fencing: i64_field(v, "fencing")?,
        lease_ms: i64_field(v, "lease_ms")?,
    })
}

#[allow(dead_code)]
pub fn decode_lease(c: &wire::Cmd<'_>) -> Result<crate::finance::jobs::types::Lease, ApiErr> {
    decode_lease_v(c.payload)
}

pub fn decode_creditsource_v(
    v: &Value,
) -> Result<crate::finance::settlements::corrections::types::CreditSource, ApiErr> {
    let kind = string_field(v, "kind")?;
    match kind.as_str() {
        "ar_credit_note" => Ok(
            crate::finance::settlements::corrections::types::CreditSource::ArCreditNote {
                header_id: uuid_field(v, "header_id")?,
            },
        ),
        "ap_debit_note" => Ok(
            crate::finance::settlements::corrections::types::CreditSource::ApDebitNote {
                header_id: uuid_field(v, "header_id")?,
            },
        ),
        _ => Err(ApiErr::invalid_field("kind", "unknown_variant")),
    }
}

pub fn decode_payables_types_settlementsourcespec_v(
    v: &Value,
) -> Result<crate::finance::payables::types::SettlementSourceSpec, ApiErr> {
    let kind = string_field(v, "kind")?;
    match kind.as_str() {
        "payment" => Ok(
            crate::finance::payables::types::SettlementSourceSpec::Payment {
                source_ref: string_field(v, "source_ref")?,
                declared_total: money_field(v, "declared_total")?,
                accounting_date: date_field(v, "accounting_date")?,
                beneficiary_id: opt_uuid_field(v, "beneficiary_id")?,
            },
        ),
        "debit_note" => Ok(
            crate::finance::payables::types::SettlementSourceSpec::DebitNote {
                debit_header_id: uuid_field(v, "debit_header_id")?,
            },
        ),
        _ => Err(ApiErr::invalid_field("kind", "unknown_variant")),
    }
}

pub fn decode_receivables_types_settlementsourcespec_v(
    v: &Value,
) -> Result<crate::finance::receivables::types::SettlementSourceSpec, ApiErr> {
    let kind = string_field(v, "kind")?;
    match kind.as_str() {
        "receipt" => Ok(
            crate::finance::receivables::types::SettlementSourceSpec::Receipt {
                source_ref: string_field(v, "source_ref")?,
                declared_total: money_field(v, "declared_total")?,
                accounting_date: date_field(v, "accounting_date")?,
            },
        ),
        "credit_note" => Ok(
            crate::finance::receivables::types::SettlementSourceSpec::CreditNote {
                credit_header_id: uuid_field(v, "credit_header_id")?,
            },
        ),
        _ => Err(ApiErr::invalid_field("kind", "unknown_variant")),
    }
}

/// reconciliation::engine::policy::TolerancePolicy — private fields; the
/// validating constructor is the only construction point.
pub fn decode_tolerancepolicy_v(
    v: &Value,
) -> Result<crate::finance::reconciliation::engine::TolerancePolicy, ApiErr> {
    let enabled_rules: std::collections::BTreeSet<
        crate::finance::reconciliation::engine::MatchRule,
    > = list_field(v, "enabled_rules", |x| {
        enum_v::<crate::finance::reconciliation::engine::MatchRule>(x)
    })?
    .into_iter()
    .collect();
    crate::finance::reconciliation::engine::TolerancePolicy::new(
        string_field(v, "policy_id")?,
        string_field(v, "policy_version")?,
        money_field(v, "amount_tolerance")?,
        u32::try_from(i64_field(v, "date_window_days")?)
            .map_err(|_| ApiErr::invalid_field("date_window_days", "int_range"))?,
        usize::try_from(i64_field(v, "window_size")?)
            .map_err(|_| ApiErr::invalid_field("window_size", "int_range"))?,
        usize::try_from(i64_field(v, "max_group_size")?)
            .map_err(|_| ApiErr::invalid_field("max_group_size", "int_range"))?,
        usize::try_from(i64_field(v, "max_candidates_per_anchor")?)
            .map_err(|_| ApiErr::invalid_field("max_candidates_per_anchor", "int_range"))?,
        usize::try_from(i64_field(v, "max_subset_evaluations")?)
            .map_err(|_| ApiErr::invalid_field("max_subset_evaluations", "int_range"))?,
        enabled_rules,
    )
    .map_err(|e| ApiErr::invalid_field("policy", format!("invalid_policy:{e:?}")))
}
pub fn decode_tolerancepolicy(
    c: &wire::Cmd<'_>,
) -> Result<crate::finance::reconciliation::engine::TolerancePolicy, ApiErr> {
    decode_tolerancepolicy_v(c.payload)
}
impl ParseEnum for crate::finance::reconciliation::engine::MatchRule {
    fn parse_wire(s: &str) -> Option<Self> {
        use crate::finance::reconciliation::engine::MatchRule as M;
        match s {
            "one_to_one" | "OneToOne" | "oneToOne" => Some(M::OneToOne),
            "partial_one_to_one" | "PartialOneToOne" | "partialOneToOne" => {
                Some(M::PartialOneToOne)
            }
            "one_to_many" | "OneToMany" | "oneToMany" => Some(M::OneToMany),
            "many_to_one" | "ManyToOne" | "manyToOne" => Some(M::ManyToOne),
            "many_to_many" | "ManyToMany" | "manyToMany" => Some(M::ManyToMany),
            _ => None,
        }
    }
}
