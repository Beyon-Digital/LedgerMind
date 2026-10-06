//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::api::v2::wire;

/// Canonical row/result -> JSON. Field-level money renders through

/// `render::format_money`; timestamps through `format_utc_isoformat`.

pub trait RowJson {
    fn into_json(self) -> Value;
}

impl RowJson for Value {
    fn into_json(self) -> Value {
        self
    }
}

impl RowJson for String {
    fn into_json(self) -> Value {
        Value::String(self)
    }
}

impl RowJson for &str {
    fn into_json(self) -> Value {
        Value::String(self.to_string())
    }
}

impl RowJson for bool {
    fn into_json(self) -> Value {
        Value::Bool(self)
    }
}

impl RowJson for i64 {
    fn into_json(self) -> Value {
        Value::from(self)
    }
}

impl RowJson for i32 {
    fn into_json(self) -> Value {
        Value::from(self as i64)
    }
}

impl RowJson for u32 {
    fn into_json(self) -> Value {
        Value::from(self as i64)
    }
}

impl RowJson for u64 {
    fn into_json(self) -> Value {
        Value::from(self as i64)
    }
}

impl RowJson for usize {
    fn into_json(self) -> Value {
        Value::from(self as i64)
    }
}

impl RowJson for Uuid {
    fn into_json(self) -> Value {
        wire::uuid_json(&self)
    }
}

impl RowJson for Decimal {
    fn into_json(self) -> Value {
        wire::money_json(&self)
    }
}

impl RowJson for crate::finance::context::values::AccountingDate {
    fn into_json(self) -> Value {
        wire::date_json(&self)
    }
}

impl RowJson for NaiveDate {
    fn into_json(self) -> Value {
        wire::naive_date_json(&self)
    }
}

impl RowJson for DateTime<Utc> {
    fn into_json(self) -> Value {
        wire::dt_json(&self)
    }
}

impl<T: RowJson> RowJson for Option<T> {
    fn into_json(self) -> Value {
        self.map(RowJson::into_json).unwrap_or(Value::Null)
    }
}

impl<T: RowJson> RowJson for Vec<T> {
    fn into_json(self) -> Value {
        Value::Array(self.into_iter().map(RowJson::into_json).collect())
    }
}

impl<T: RowJson> RowJson for Box<T> {
    fn into_json(self) -> Value {
        (*self).into_json()
    }
}

impl RowJson for () {
    fn into_json(self) -> Value {
        Value::Null
    }
}

impl<T: RowJson> RowJson for BTreeMap<String, T>
where
    T: RowJson,
{
    fn into_json(self) -> Value {
        Value::Object(self.into_iter().map(|(k, v)| (k, v.into_json())).collect())
    }
}

impl<T: RowJson> RowJson for BTreeMap<Uuid, T>
where
    T: RowJson,
{
    fn into_json(self) -> Value {
        Value::Object(
            self.into_iter()
                .map(|(k, v)| (k.to_string(), v.into_json()))
                .collect(),
        )
    }
}

impl<A: RowJson, B: RowJson> RowJson for (A, B) {
    fn into_json(self) -> Value {
        Value::Array(vec![self.0.into_json(), self.1.into_json()])
    }
}

impl<A: RowJson, B: RowJson, C: RowJson> RowJson for (A, B, C) {
    fn into_json(self) -> Value {
        Value::Array(vec![
            self.0.into_json(),
            self.1.into_json(),
            self.2.into_json(),
        ])
    }
}

impl RowJson for crate::finance::controls::types::DefinitionView {
    fn into_json(self) -> Value {
        json!({
            "control_id": wire::uuid_json(&self.control_id),
            "control_key": Value::String(self.control_key),
            "name": Value::String(self.name),
            "source_kind": Value::String(self.source_kind),
            "severity": Value::String(self.severity),
            "owner": Value::String(self.owner),
            "queue": Value::String(self.queue),
            "enabled": Value::Bool(self.enabled),
            "required": Value::Bool(self.required),
            "description": Value::String(self.description),
            "version": Value::from(self.version as i64),
            "policy_revision": Value::from(self.policy_revision as i64),
            "policy_effective_from": match self.policy_effective_from { Some(x) => wire::naive_date_json(&x), None => Value::Null },
            "policy_params": match self.policy_params { Some(x) => x, None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::copilot::sme::types::SmeAnswer {
    fn into_json(self) -> Value {
        json!({
            "tool": Value::String(self.tool.to_string()),
            "snapshot_at": Value::String(self.snapshot_at),
            "read_cutoff": match self.read_cutoff { Some(x) => x, None => Value::Null },
            "facts": Value::Array(self.facts.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "unavailable": Value::Array(self.unavailable.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "next_cursor": match self.next_cursor { Some(x) => Value::String(x), None => Value::Null },
            "has_more": Value::Bool(self.has_more)
        })
    }
}

impl RowJson for crate::finance::copilot::sme::types::SmeFact {
    fn into_json(self) -> Value {
        json!({
            "kind": Value::String(self.kind.to_string()),
            "citation": Value::String(self.citation),
            "source": self.source,
            "date": match self.date { Some(x) => Value::String(x), None => Value::Null },
            "currency": match self.currency { Some(x) => Value::String(x), None => Value::Null },
            "detail": self.detail
        })
    }
}

impl RowJson for crate::finance::copilot::sme::types::UnavailableEntry {
    fn into_json(self) -> Value {
        json!({
            "reference": Value::String(self.reference),
            "reason": Value::String(self.reason)
        })
    }
}

impl RowJson for crate::finance::evidence::types::EvidenceObject {
    fn into_json(self) -> Value {
        json!({
            "evidence_id": wire::uuid_json(&self.evidence_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "document_type": Value::String(self.document_type),
            "origin_channel": Value::String(self.origin_channel.as_str().to_string()),
            "received_at": wire::dt_json(&self.received_at),
            "retention_class": Value::String(self.retention_class.as_str().to_string()),
            "source_media_object_id": match self.source_media_object_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "source_bucket": Value::String(self.source_bucket),
            "source_object_key": Value::String(self.source_object_key),
            "checksum_sha256": Value::String(self.checksum_sha256),
            "source_owner_kind": Value::String(self.source_owner_kind),
            "source_owner_id": wire::uuid_json(&self.source_owner_id),
            "encryption_status": Value::String(self.encryption_status.as_str().to_string()),
            "scan_status": Value::String(self.scan_status.as_str().to_string()),
            "detail": self.detail,
            "legal_hold": Value::Bool(self.legal_hold),
            "redacted_at": match self.redacted_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "redaction_reason": match self.redaction_reason { Some(x) => Value::String(x), None => Value::Null },
            "created_by_kind": Value::String(self.created_by_kind),
            "created_by_id": wire::uuid_json(&self.created_by_id),
            "created_at": wire::dt_json(&self.created_at),
            "row_version": Value::from(self.row_version as i64)
        })
    }
}

impl RowJson for crate::finance::evidence::types::ObjectPage {
    fn into_json(self) -> Value {
        json!({
            "objects": Value::Array(self.objects.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "next_cursor": match self.next_cursor { Some(x) => Value::String(x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::evidence::versions::VersionPage {
    fn into_json(self) -> Value {
        json!({
            "versions": Value::Array(self.versions.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "next_cursor": match self.next_cursor { Some(x) => Value::String(x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::evidence::types::EvidenceVersion {
    fn into_json(self) -> Value {
        json!({
            "version_id": wire::uuid_json(&self.version_id),
            "evidence_id": wire::uuid_json(&self.evidence_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "version_no": Value::from(self.version_no as i64),
            "content_checksum": Value::String(self.content_checksum),
            "size_bytes": match self.size_bytes { Some(x) => Value::from(x), None => Value::Null },
            "media_object_id": match self.media_object_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "parser_name": match self.parser_name { Some(x) => Value::String(x), None => Value::Null },
            "parser_version": match self.parser_version { Some(x) => Value::String(x), None => Value::Null },
            "detail": self.detail,
            "created_by_kind": Value::String(self.created_by_kind),
            "created_by_id": wire::uuid_json(&self.created_by_id),
            "created_at": wire::dt_json(&self.created_at)
        })
    }
}

impl RowJson for crate::finance::evidence::extraction::RunPage {
    fn into_json(self) -> Value {
        json!({
            "runs": Value::Array(self.runs.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "next_cursor": match self.next_cursor { Some(x) => Value::String(x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::evidence::types::ExtractionRun {
    fn into_json(self) -> Value {
        json!({
            "run_id": wire::uuid_json(&self.run_id),
            "evidence_id": wire::uuid_json(&self.evidence_id),
            "evidence_version_id": wire::uuid_json(&self.evidence_version_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "parser_name": Value::String(self.parser_name),
            "parser_version": Value::String(self.parser_version),
            "model_name": match self.model_name { Some(x) => Value::String(x), None => Value::Null },
            "model_version": match self.model_version { Some(x) => Value::String(x), None => Value::Null },
            "status": Value::String(self.status.as_str().to_string()),
            "extracted_fields": self.extracted_fields,
            "field_confidences": self.field_confidences,
            "source_refs": self.source_refs,
            "warnings": self.warnings,
            "corrected_fields": match self.corrected_fields { Some(x) => x, None => Value::Null },
            "review_decision": match self.review_decision { Some(x) => Value::String(x.as_str().to_string()), None => Value::Null },
            "reviewed_by_kind": match self.reviewed_by_kind { Some(x) => Value::String(x), None => Value::Null },
            "reviewed_by_id": match self.reviewed_by_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reviewed_at": match self.reviewed_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "created_by_kind": Value::String(self.created_by_kind),
            "created_by_id": wire::uuid_json(&self.created_by_id),
            "created_at": wire::dt_json(&self.created_at)
        })
    }
}

impl RowJson for crate::finance::intercompany::types::OperationView {
    fn into_json(self) -> Value {
        json!({
            "row": RowJson::into_json(self.row),
            "partial": Value::Bool(self.partial),
            "counterpart_committed": Value::Bool(self.counterpart_committed)
        })
    }
}

impl RowJson for crate::finance::intercompany::types::IcOperation {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "operation_id".to_string(),
            wire::uuid_json(&self.operation_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "correlation_id".to_string(),
            Value::String(self.correlation_id),
        );
        o.insert(
            "recorded_side".to_string(),
            Value::String(self.recorded_side.as_str().to_string()),
        );
        o.insert(
            "counterpart_entity_id".to_string(),
            wire::uuid_json(&self.counterpart_entity_id),
        );
        o.insert(
            "counterpart_tenant_id".to_string(),
            wire::uuid_json(&self.counterpart_tenant_id),
        );
        o.insert(
            "operation_kind".to_string(),
            Value::String(self.operation_kind.as_str().to_string()),
        );
        o.insert(
            "transaction_currency".to_string(),
            Value::String(self.transaction_currency),
        );
        o.insert(
            "transaction_amount".to_string(),
            wire::money_json(&self.transaction_amount),
        );
        o.insert(
            "accounting_date".to_string(),
            wire::date_json(&self.accounting_date),
        );
        o.insert("book_id".to_string(), wire::uuid_json(&self.book_id));
        o.insert("debit_role".to_string(), Value::String(self.debit_role));
        o.insert("credit_role".to_string(), Value::String(self.credit_role));
        o.insert(
            "rate_version_id".to_string(),
            match self.rate_version_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "state".to_string(),
            Value::String(self.state.as_str().to_string()),
        );
        o.insert(
            "intent_digest".to_string(),
            Value::String(self.intent_digest),
        );
        o.insert(
            "prepared_by".to_string(),
            wire::uuid_json(&self.prepared_by),
        );
        o.insert(
            "prepared_command_id".to_string(),
            wire::uuid_json(&self.prepared_command_id),
        );
        o.insert(
            "approval_id".to_string(),
            match self.approval_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "committed_journal_id".to_string(),
            match self.committed_journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "committed_command_id".to_string(),
            match self.committed_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "committed_at".to_string(),
            match self.committed_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "compensation_journal_id".to_string(),
            match self.compensation_journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "compensation_command_id".to_string(),
            match self.compensation_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "failure_code".to_string(),
            match self.failure_code {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "failure_reason".to_string(),
            match self.failure_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        o.insert("detail".to_string(), self.detail);
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        Value::Object(o)
    }
}

impl RowJson for crate::finance::inventory::types::Item {
    fn into_json(self) -> Value {
        json!({
            "item_id": wire::uuid_json(&self.item_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "sku": Value::String(self.sku),
            "name": Value::String(self.name),
            "base_uom": Value::String(self.base_uom),
            "stock_policy": Value::String(self.stock_policy.as_str().to_string()),
            "inventory_account_id": wire::uuid_json(&self.inventory_account_id),
            "cogs_account_id": wire::uuid_json(&self.cogs_account_id),
            "adjustment_account_id": wire::uuid_json(&self.adjustment_account_id),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "row_version": Value::from(self.row_version),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at)
        })
    }
}

impl RowJson for crate::finance::inventory::types::StockBalance {
    fn into_json(self) -> Value {
        json!({
            "entity_id": wire::uuid_json(&self.entity_id),
            "item_id": wire::uuid_json(&self.item_id),
            "warehouse_id": wire::uuid_json(&self.warehouse_id),
            "location_id": wire::uuid_json(&self.location_id),
            "qty_physical": Value::String(self.qty_physical.normalize().to_string()),
            "qty_reserved": Value::String(self.qty_reserved.normalize().to_string()),
            "value": wire::money_json(&self.value),
            "unit_cost": wire::money_json(&self.unit_cost),
            "last_movement_seq": Value::from(self.last_movement_seq),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::inventory::types::StockMovement {
    fn into_json(self) -> Value {
        json!({
            "movement_id": wire::uuid_json(&self.movement_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "item_id": wire::uuid_json(&self.item_id),
            "warehouse_id": wire::uuid_json(&self.warehouse_id),
            "location_id": wire::uuid_json(&self.location_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "adjustment_kind": match self.adjustment_kind { Some(x) => Value::String(x.as_str().to_string()), None => Value::Null },
            "qty_delta": Value::String(self.qty_delta.normalize().to_string()),
            "value_delta": wire::money_json(&self.value_delta),
            "unit_cost": wire::money_json(&self.unit_cost),
            "qty_after": Value::String(self.qty_after.normalize().to_string()),
            "value_after": wire::money_json(&self.value_after),
            "accounting_date": wire::date_json(&self.accounting_date),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reservation_id": match self.reservation_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "transfer_id": match self.transfer_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "source_movement_id": match self.source_movement_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "source_document_id": match self.source_document_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "source_line_id": match self.source_line_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "costing_policy_id": wire::uuid_json(&self.costing_policy_id),
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": wire::dt_json(&self.created_at)
        })
    }
}

impl RowJson for crate::finance::inventory::types::Reservation {
    fn into_json(self) -> Value {
        json!({
            "reservation_id": wire::uuid_json(&self.reservation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "item_id": wire::uuid_json(&self.item_id),
            "warehouse_id": wire::uuid_json(&self.warehouse_id),
            "location_id": wire::uuid_json(&self.location_id),
            "source_document_id": match self.source_document_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "qty_initial": Value::String(self.qty_initial.normalize().to_string()),
            "qty_outstanding": Value::String(self.qty_outstanding.normalize().to_string()),
            "state": Value::String(self.state.as_str().to_string()),
            "expires_on": match self.expires_on { Some(x) => wire::date_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at)
        })
    }
}

impl RowJson for crate::finance::inventory::types::Transfer {
    fn into_json(self) -> Value {
        json!({
            "transfer_id": wire::uuid_json(&self.transfer_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "item_id": wire::uuid_json(&self.item_id),
            "from_warehouse_id": wire::uuid_json(&self.from_warehouse_id),
            "from_location_id": wire::uuid_json(&self.from_location_id),
            "to_warehouse_id": wire::uuid_json(&self.to_warehouse_id),
            "to_location_id": wire::uuid_json(&self.to_location_id),
            "source_document_id": match self.source_document_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "qty_shipped": Value::String(self.qty_shipped.normalize().to_string()),
            "qty_received": Value::String(self.qty_received.normalize().to_string()),
            "qty_returned": Value::String(self.qty_returned.normalize().to_string()),
            "value_shipped": wire::money_json(&self.value_shipped),
            "value_received": wire::money_json(&self.value_received),
            "unit_cost": wire::money_json(&self.unit_cost),
            "costing_policy_id": wire::uuid_json(&self.costing_policy_id),
            "state": Value::String(self.state.as_str().to_string()),
            "dispatch_date": wire::date_json(&self.dispatch_date),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::inventory::types::CostingPolicy {
    fn into_json(self) -> Value {
        json!({
            "policy_id": wire::uuid_json(&self.policy_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "method": Value::String(self.method.as_str().to_string()),
            "version": Value::from(self.version as i64),
            "is_active": Value::Bool(self.is_active),
            "effective_from": wire::date_json(&self.effective_from)
        })
    }
}

impl RowJson for crate::finance::payables::service::BillDetail {
    fn into_json(self) -> Value {
        json!({
            "bill": RowJson::into_json(self.bill),
            "events": Value::Array(self.events.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::payables::types::Bill {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert("bill_id".to_string(), wire::uuid_json(&self.bill_id));
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert("header_id".to_string(), wire::uuid_json(&self.header_id));
        o.insert("party_id".to_string(), wire::uuid_json(&self.party_id));
        o.insert(
            "book_id".to_string(),
            match self.book_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "vendor_reference".to_string(),
            Value::String(self.vendor_reference),
        );
        o.insert(
            "vendor_ref_norm".to_string(),
            Value::String(self.vendor_ref_norm),
        );
        o.insert(
            "ref_serial".to_string(),
            Value::from(self.ref_serial as i64),
        );
        o.insert(
            "vendor_invoice_date".to_string(),
            wire::date_json(&self.vendor_invoice_date),
        );
        o.insert(
            "received_channel".to_string(),
            Value::String(self.received_channel),
        );
        o.insert(
            "evidence_id".to_string(),
            match self.evidence_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert(
            "declared_total".to_string(),
            wire::money_json(&self.declared_total),
        );
        o.insert(
            "beneficiary_id".to_string(),
            match self.beneficiary_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "beneficiary_revision".to_string(),
            match self.beneficiary_revision {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "lifecycle".to_string(),
            Value::String(self.lifecycle.as_str().to_string()),
        );
        o.insert(
            "duplicate_state".to_string(),
            Value::String(self.duplicate_state.as_str().to_string()),
        );
        o.insert(
            "duplicate_work_item_id".to_string(),
            match self.duplicate_work_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "duplicate_of_bill_id".to_string(),
            match self.duplicate_of_bill_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "approval_id".to_string(),
            match self.approval_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "planned_accounting_date".to_string(),
            match self.planned_accounting_date {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert("request_nonce".to_string(), Value::from(self.request_nonce));
        o.insert(
            "document_number".to_string(),
            match self.document_number {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "issue_journal_id".to_string(),
            match self.issue_journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "snapshot_digest".to_string(),
            match self.snapshot_digest {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "open_item_id".to_string(),
            match self.open_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("event_seq".to_string(), Value::from(self.event_seq));
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::payables::types::BillEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "bill_id": wire::uuid_json(&self.bill_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "detail": self.detail,
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::payables::service::OpenItemDetail {
    fn into_json(self) -> Value {
        json!({
            "item": RowJson::into_json(self.item),
            "allocations": Value::Array(self.allocations.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "events": Value::Array(self.events.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::payables::types::OpenItem {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "open_item_id".to_string(),
            wire::uuid_json(&self.open_item_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "origin_header_id".to_string(),
            wire::uuid_json(&self.origin_header_id),
        );
        o.insert(
            "bill_id".to_string(),
            match self.bill_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("party_id".to_string(), wire::uuid_json(&self.party_id));
        o.insert("book_id".to_string(), wire::uuid_json(&self.book_id));
        o.insert(
            "document_number".to_string(),
            Value::String(self.document_number),
        );
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert(
            "original_amount".to_string(),
            wire::money_json(&self.original_amount),
        );
        o.insert(
            "posted_date".to_string(),
            wire::date_json(&self.posted_date),
        );
        o.insert("due_date".to_string(), wire::date_json(&self.due_date));
        o.insert(
            "early_discount_percent".to_string(),
            match self.early_discount_percent {
                Some(x) => wire::money_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "early_discount_before".to_string(),
            match self.early_discount_before {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "control_account_id".to_string(),
            wire::uuid_json(&self.control_account_id),
        );
        o.insert(
            "control_account_number".to_string(),
            Value::String(self.control_account_number),
        );
        o.insert(
            "issue_journal_id".to_string(),
            wire::uuid_json(&self.issue_journal_id),
        );
        o.insert(
            "snapshot_digest".to_string(),
            Value::String(self.snapshot_digest),
        );
        o.insert(
            "beneficiary_id".to_string(),
            match self.beneficiary_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "beneficiary_revision".to_string(),
            match self.beneficiary_revision {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "lifecycle".to_string(),
            Value::String(self.lifecycle.as_str().to_string()),
        );
        o.insert(
            "hold_state".to_string(),
            Value::String(self.hold_state.as_str().to_string()),
        );
        o.insert(
            "hold_reason".to_string(),
            match self.hold_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "hold_work_item_id".to_string(),
            match self.hold_work_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "allocated_total".to_string(),
            wire::money_json(&self.allocated_total),
        );
        o.insert(
            "open_amount".to_string(),
            wire::money_json(&self.open_amount),
        );
        o.insert("event_seq".to_string(), Value::from(self.event_seq));
        o.insert(
            "settled_at".to_string(),
            match self.settled_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "closed_at".to_string(),
            match self.closed_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "closed_command_id".to_string(),
            match self.closed_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "close_kind".to_string(),
            match self.close_kind {
                Some(x) => Value::String(x.as_str().to_string()),
                None => Value::Null,
            },
        );
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::payables::types::AllocationEvent {
    fn into_json(self) -> Value {
        json!({
            "allocation_id": wire::uuid_json(&self.allocation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "open_item_id": wire::uuid_json(&self.open_item_id),
            "settlement_id": wire::uuid_json(&self.settlement_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "accounting_date": wire::date_json(&self.accounting_date),
            "payment_id": match self.payment_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reverses_allocation_id": match self.reverses_allocation_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::payables::types::OpenItemEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "open_item_id": wire::uuid_json(&self.open_item_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "detail": self.detail,
            "allocation_id": match self.allocation_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::payables::service::SettlementDetail {
    fn into_json(self) -> Value {
        json!({
            "settlement": RowJson::into_json(self.settlement),
            "allocations": Value::Array(self.allocations.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::payables::types::SettlementSource {
    fn into_json(self) -> Value {
        json!({
            "settlement_id": wire::uuid_json(&self.settlement_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "kind": Value::String(self.kind.as_str().to_string()),
            "source_ref": Value::String(self.source_ref),
            "party_id": wire::uuid_json(&self.party_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "currency": Value::String(self.currency),
            "declared_total": wire::money_json(&self.declared_total),
            "allocated_total": wire::money_json(&self.allocated_total),
            "residual": wire::money_json(&self.residual),
            "accounting_date": wire::date_json(&self.accounting_date),
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "beneficiary_id": match self.beneficiary_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "beneficiary_revision": match self.beneficiary_revision { Some(x) => Value::from(x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::payables::service::VendorStatement {
    fn into_json(self) -> Value {
        json!({
            "items": Value::Array(self.items.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "settlements": Value::Array(self.settlements.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::procurement::matching::types::MatchDetail {
    fn into_json(self) -> Value {
        json!({
            "link": RowJson::into_json(self.link),
            "lines": Value::Array(self.lines.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "consumptions": Value::Array(self.consumptions.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::procurement::matching::types::MatchLink {
    fn into_json(self) -> Value {
        json!({
            "match_id": wire::uuid_json(&self.match_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "bill_id": wire::uuid_json(&self.bill_id),
            "header_id": wire::uuid_json(&self.header_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "status": Value::String(self.status.as_str().to_string()),
            "work_item_id": match self.work_item_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "decided_command_id": match self.decided_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "decided_by_id": match self.decided_by_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::procurement::matching::types::MatchLine {
    fn into_json(self) -> Value {
        json!({
            "match_line_id": wire::uuid_json(&self.match_line_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "match_id": wire::uuid_json(&self.match_id),
            "bill_line_id": wire::uuid_json(&self.bill_line_id),
            "po_id": wire::uuid_json(&self.po_id),
            "po_line_id": wire::uuid_json(&self.po_line_id),
            "seq": Value::from(self.seq as i64),
            "mode": Value::String(self.mode.as_str().to_string()),
            "declared_qty": Value::String(self.declared_qty.normalize().to_string()),
            "billed_qty": Value::String(self.billed_qty.normalize().to_string()),
            "qty_variance": Value::String(self.qty_variance.normalize().to_string()),
            "qty_variance_pct": Value::String(self.qty_variance_pct.normalize().to_string()),
            "po_unit_price": wire::money_json(&self.po_unit_price),
            "bill_unit_price": wire::money_json(&self.bill_unit_price),
            "price_variance": wire::money_json(&self.price_variance),
            "price_variance_pct": wire::money_json(&self.price_variance_pct),
            "po_basis_amount": wire::money_json(&self.po_basis_amount),
            "bill_basis_amount": wire::money_json(&self.bill_basis_amount),
            "tolerance_state": Value::String(self.tolerance_state.as_str().to_string()),
            "proposed_allocations": self.proposed_allocations,
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::procurement::matching::types::MatchConsumption {
    fn into_json(self) -> Value {
        json!({
            "consumption_id": wire::uuid_json(&self.consumption_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "match_id": wire::uuid_json(&self.match_id),
            "match_line_id": wire::uuid_json(&self.match_line_id),
            "receipt_line_id": wire::uuid_json(&self.receipt_line_id),
            "po_line_id": wire::uuid_json(&self.po_line_id),
            "seq": Value::from(self.seq as i64),
            "qty": Value::String(self.qty.normalize().to_string()),
            "unit_price": wire::money_json(&self.unit_price),
            "receipt_value": wire::money_json(&self.receipt_value),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::procurement::matching::types::MatchTieOut {
    fn into_json(self) -> Value {
        json!({
            "book_id": wire::uuid_json(&self.book_id),
            "accrued_receipt_value": wire::money_json(&self.accrued_receipt_value),
            "billed_po_basis": wire::money_json(&self.billed_po_basis),
            "billed_bill_basis": wire::money_json(&self.billed_bill_basis),
            "unbilled_accrual": wire::money_json(&self.unbilled_accrual),
            "expected_grni_balance": wire::money_json(&self.expected_grni_balance),
            "gl_grni_balance": wire::money_json(&self.gl_grni_balance),
            "agrees": Value::Bool(self.agrees)
        })
    }
}

impl RowJson for crate::finance::procurement::service::RequisitionDetail {
    fn into_json(self) -> Value {
        json!({
            "requisition": RowJson::into_json(self.requisition),
            "lines": Value::Array(self.lines.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "events": Value::Array(self.events.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::procurement::types::Requisition {
    fn into_json(self) -> Value {
        json!({
            "requisition_id": wire::uuid_json(&self.requisition_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "budget_id": match self.budget_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "party_id": match self.party_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "requester_id": wire::uuid_json(&self.requester_id),
            "requester_kind": Value::String(self.requester_kind),
            "currency": Value::String(self.currency),
            "estimated_total": wire::money_json(&self.estimated_total),
            "needed_by": match self.needed_by { Some(x) => wire::date_json(&x), None => Value::Null },
            "justification": match self.justification { Some(x) => Value::String(x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "request_nonce": Value::from(self.request_nonce),
            "reserved_amount": wire::money_json(&self.reserved_amount),
            "converted_po_id": match self.converted_po_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::procurement::types::RequisitionLine {
    fn into_json(self) -> Value {
        json!({
            "requisition_line_id": wire::uuid_json(&self.requisition_line_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "requisition_id": wire::uuid_json(&self.requisition_id),
            "seq": Value::from(self.seq as i64),
            "line_kind": Value::String(self.line_kind.as_str().to_string()),
            "description": Value::String(self.description),
            "catalog_item_id": match self.catalog_item_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "uom_code": match self.uom_code { Some(x) => Value::String(x), None => Value::Null },
            "quantity": Value::String(self.quantity.normalize().to_string()),
            "estimated_unit_price": wire::money_json(&self.estimated_unit_price),
            "account_id": match self.account_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "dimension_set_id": match self.dimension_set_id { Some(x) => wire::uuid_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::procurement::types::RequisitionEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "requisition_id": wire::uuid_json(&self.requisition_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "detail": match self.detail { Some(x) => x, None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::procurement::service::PoDetail {
    fn into_json(self) -> Value {
        json!({
            "po": RowJson::into_json(self.po),
            "lines": Value::Array(self.lines.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "events": Value::Array(self.events.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::procurement::types::PurchaseOrder {
    fn into_json(self) -> Value {
        json!({
            "po_id": wire::uuid_json(&self.po_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "requisition_id": match self.requisition_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "party_id": wire::uuid_json(&self.party_id),
            "budget_id": match self.budget_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "po_ref": match self.po_ref { Some(x) => Value::String(x), None => Value::Null },
            "po_ref_norm": match self.po_ref_norm { Some(x) => Value::String(x), None => Value::Null },
            "currency": Value::String(self.currency),
            "committed_total": wire::money_json(&self.committed_total),
            "committed_amount": wire::money_json(&self.committed_amount),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "billing_state": Value::String(self.billing_state.as_str().to_string()),
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "request_nonce": Value::from(self.request_nonce),
            "closed_at": match self.closed_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "closed_command_id": match self.closed_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::procurement::types::PoLine {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert("po_line_id".to_string(), wire::uuid_json(&self.po_line_id));
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert("po_id".to_string(), wire::uuid_json(&self.po_id));
        o.insert(
            "requisition_line_id".to_string(),
            match self.requisition_line_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("seq".to_string(), Value::from(self.seq as i64));
        o.insert(
            "line_kind".to_string(),
            Value::String(self.line_kind.as_str().to_string()),
        );
        o.insert("description".to_string(), Value::String(self.description));
        o.insert(
            "catalog_item_id".to_string(),
            match self.catalog_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "uom_code".to_string(),
            match self.uom_code {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "ordered_qty".to_string(),
            Value::String(self.ordered_qty.normalize().to_string()),
        );
        o.insert("unit_price".to_string(), wire::money_json(&self.unit_price));
        o.insert(
            "extended_amount".to_string(),
            wire::money_json(&self.extended_amount),
        );
        o.insert(
            "received_qty".to_string(),
            Value::String(self.received_qty.normalize().to_string()),
        );
        o.insert(
            "returned_qty".to_string(),
            Value::String(self.returned_qty.normalize().to_string()),
        );
        o.insert(
            "billed_qty".to_string(),
            Value::String(self.billed_qty.normalize().to_string()),
        );
        o.insert(
            "billed_value".to_string(),
            wire::money_json(&self.billed_value),
        );
        o.insert("paid_value".to_string(), wire::money_json(&self.paid_value));
        o.insert(
            "cancelled_qty".to_string(),
            Value::String(self.cancelled_qty.normalize().to_string()),
        );
        o.insert(
            "over_tolerance_pct".to_string(),
            wire::money_json(&self.over_tolerance_pct),
        );
        o.insert(
            "receivable_ceiling".to_string(),
            wire::money_json(&self.receivable_ceiling),
        );
        o.insert(
            "breach_state".to_string(),
            Value::String(self.breach_state.as_str().to_string()),
        );
        o.insert(
            "breach_work_item_id".to_string(),
            match self.breach_work_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "account_id".to_string(),
            match self.account_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "dimension_set_id".to_string(),
            match self.dimension_set_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::procurement::types::PoEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "po_id": wire::uuid_json(&self.po_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "detail": match self.detail { Some(x) => x, None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::procurement::service::ReceiptDetail {
    fn into_json(self) -> Value {
        json!({
            "receipt": RowJson::into_json(self.receipt),
            "lines": Value::Array(self.lines.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "events": Value::Array(self.events.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::procurement::types::Receipt {
    fn into_json(self) -> Value {
        json!({
            "receipt_id": wire::uuid_json(&self.receipt_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "po_id": wire::uuid_json(&self.po_id),
            "doc_kind": Value::String(self.doc_kind.as_str().to_string()),
            "receipt_ref": Value::String(self.receipt_ref),
            "ref_norm": Value::String(self.ref_norm),
            "doc_date": wire::date_json(&self.doc_date),
            "recorded_by_id": wire::uuid_json(&self.recorded_by_id),
            "recorded_by_kind": Value::String(self.recorded_by_kind),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "tolerance_work_item_id": match self.tolerance_work_item_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "evidence_id": match self.evidence_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "decided_by_id": match self.decided_by_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "decided_at": match self.decided_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "decided_command_id": match self.decided_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::procurement::types::ReceiptLine {
    fn into_json(self) -> Value {
        json!({
            "receipt_line_id": wire::uuid_json(&self.receipt_line_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "receipt_id": wire::uuid_json(&self.receipt_id),
            "po_line_id": wire::uuid_json(&self.po_line_id),
            "seq": Value::from(self.seq as i64),
            "kind": Value::String(self.kind.as_str().to_string()),
            "quantity": Value::String(self.quantity.normalize().to_string()),
            "unit_price": wire::money_json(&self.unit_price),
            "value_amount": wire::money_json(&self.value_amount)
        })
    }
}

impl RowJson for crate::finance::procurement::types::ReceiptEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "receipt_id": wire::uuid_json(&self.receipt_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "detail": match self.detail { Some(x) => x, None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::procurement::service::BudgetDetail {
    fn into_json(self) -> Value {
        json!({
            "budget": RowJson::into_json(self.budget),
            "events": Value::Array(self.events.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::procurement::types::Budget {
    fn into_json(self) -> Value {
        json!({
            "budget_id": wire::uuid_json(&self.budget_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "name": Value::String(self.name),
            "currency": Value::String(self.currency),
            "enforcement": Value::String(self.enforcement.as_str().to_string()),
            "period_start": wire::date_json(&self.period_start),
            "period_end": wire::date_json(&self.period_end),
            "limit_amount": wire::money_json(&self.limit_amount),
            "reserved": wire::money_json(&self.reserved),
            "committed": wire::money_json(&self.committed),
            "accrued": wire::money_json(&self.accrued),
            "invoiced": wire::money_json(&self.invoiced),
            "paid": wire::money_json(&self.paid),
            "released": wire::money_json(&self.released),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::procurement::types::BudgetEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "budget_id": wire::uuid_json(&self.budget_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "from_stage": match self.from_stage { Some(x) => Value::String(x), None => Value::Null },
            "to_stage": Value::String(self.to_stage),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "source_kind": Value::String(self.source_kind),
            "source_id": Value::String(self.source_id),
            "dedupe_key": Value::String(self.dedupe_key),
            "detail": match self.detail { Some(x) => x, None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::receivables::service::OpenItemDetail {
    fn into_json(self) -> Value {
        json!({
            "item": RowJson::into_json(self.item),
            "allocations": Value::Array(self.allocations.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "events": Value::Array(self.events.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::receivables::types::OpenItem {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "open_item_id".to_string(),
            wire::uuid_json(&self.open_item_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "origin_header_id".to_string(),
            wire::uuid_json(&self.origin_header_id),
        );
        o.insert("party_id".to_string(), wire::uuid_json(&self.party_id));
        o.insert("book_id".to_string(), wire::uuid_json(&self.book_id));
        o.insert(
            "document_number".to_string(),
            Value::String(self.document_number),
        );
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert(
            "original_amount".to_string(),
            wire::money_json(&self.original_amount),
        );
        o.insert(
            "posted_date".to_string(),
            wire::date_json(&self.posted_date),
        );
        o.insert("due_date".to_string(), wire::date_json(&self.due_date));
        o.insert(
            "early_discount_percent".to_string(),
            match self.early_discount_percent {
                Some(x) => wire::money_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "early_discount_before".to_string(),
            match self.early_discount_before {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "control_account_id".to_string(),
            wire::uuid_json(&self.control_account_id),
        );
        o.insert(
            "control_account_number".to_string(),
            Value::String(self.control_account_number),
        );
        o.insert(
            "issue_journal_id".to_string(),
            wire::uuid_json(&self.issue_journal_id),
        );
        o.insert(
            "snapshot_digest".to_string(),
            Value::String(self.snapshot_digest),
        );
        o.insert(
            "lifecycle".to_string(),
            Value::String(self.lifecycle.as_str().to_string()),
        );
        o.insert(
            "dispute_state".to_string(),
            Value::String(self.dispute_state.as_str().to_string()),
        );
        o.insert(
            "dispute_reason".to_string(),
            match self.dispute_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "dispute_work_item_id".to_string(),
            match self.dispute_work_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "promised_date".to_string(),
            match self.promised_date {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "promise_note".to_string(),
            match self.promise_note {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "allocated_total".to_string(),
            wire::money_json(&self.allocated_total),
        );
        o.insert(
            "open_amount".to_string(),
            wire::money_json(&self.open_amount),
        );
        o.insert("event_seq".to_string(), Value::from(self.event_seq));
        o.insert(
            "settled_at".to_string(),
            match self.settled_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "closed_at".to_string(),
            match self.closed_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "closed_command_id".to_string(),
            match self.closed_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "close_kind".to_string(),
            match self.close_kind {
                Some(x) => Value::String(x.as_str().to_string()),
                None => Value::Null,
            },
        );
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::receivables::types::AllocationEvent {
    fn into_json(self) -> Value {
        json!({
            "allocation_id": wire::uuid_json(&self.allocation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "open_item_id": wire::uuid_json(&self.open_item_id),
            "settlement_id": wire::uuid_json(&self.settlement_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "accounting_date": wire::date_json(&self.accounting_date),
            "payment_id": match self.payment_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reverses_allocation_id": match self.reverses_allocation_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::receivables::types::OpenItemEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "open_item_id": wire::uuid_json(&self.open_item_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "detail": self.detail,
            "allocation_id": match self.allocation_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::receivables::service::SettlementDetail {
    fn into_json(self) -> Value {
        json!({
            "settlement": RowJson::into_json(self.settlement),
            "allocations": Value::Array(self.allocations.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::receivables::types::SettlementSource {
    fn into_json(self) -> Value {
        json!({
            "settlement_id": wire::uuid_json(&self.settlement_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "kind": Value::String(self.kind.as_str().to_string()),
            "source_ref": Value::String(self.source_ref),
            "party_id": wire::uuid_json(&self.party_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "currency": Value::String(self.currency),
            "declared_total": wire::money_json(&self.declared_total),
            "allocated_total": wire::money_json(&self.allocated_total),
            "residual": wire::money_json(&self.residual),
            "accounting_date": wire::date_json(&self.accounting_date),
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::settlements::types::PaymentRecord {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert("payment_id".to_string(), wire::uuid_json(&self.payment_id));
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "kind".to_string(),
            Value::String(self.kind.as_str().to_string()),
        );
        o.insert(
            "direction".to_string(),
            Value::String(self.direction.as_str().to_string()),
        );
        o.insert("party_id".to_string(), wire::uuid_json(&self.party_id));
        o.insert("book_id".to_string(), wire::uuid_json(&self.book_id));
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert("amount".to_string(), wire::money_json(&self.amount));
        o.insert(
            "accounting_date".to_string(),
            wire::date_json(&self.accounting_date),
        );
        o.insert(
            "funding_account_id".to_string(),
            wire::uuid_json(&self.funding_account_id),
        );
        o.insert("source_ref".to_string(), Value::String(self.source_ref));
        o.insert(
            "channel".to_string(),
            Value::String(self.channel.as_str().to_string()),
        );
        o.insert(
            "provider".to_string(),
            match self.provider {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "provider_event_id".to_string(),
            match self.provider_event_id {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "evidence_id".to_string(),
            match self.evidence_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "settlement_side".to_string(),
            Value::String(self.settlement_side.as_str().to_string()),
        );
        o.insert(
            "settlement_id".to_string(),
            wire::uuid_json(&self.settlement_id),
        );
        o.insert(
            "beneficiary_id".to_string(),
            match self.beneficiary_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "beneficiary_revision".to_string(),
            match self.beneficiary_revision {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "linked_payment_id".to_string(),
            match self.linked_payment_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "intent_id".to_string(),
            match self.intent_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "journal_id".to_string(),
            match self.journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "unapplied_amount".to_string(),
            wire::money_json(&self.unapplied_amount),
        );
        o.insert(
            "lifecycle".to_string(),
            Value::String(self.lifecycle.as_str().to_string()),
        );
        o.insert("event_seq".to_string(), Value::from(self.event_seq));
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert("created_at".to_string(), wire::dt_json(&self.created_at));
        o.insert("updated_at".to_string(), wire::dt_json(&self.updated_at));
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::settlements::types::PaymentIntent {
    fn into_json(self) -> Value {
        json!({
            "intent_id": wire::uuid_json(&self.intent_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "party_id": wire::uuid_json(&self.party_id),
            "book_id": wire::uuid_json(&self.book_id),
            "currency": Value::String(self.currency),
            "beneficiary_id": wire::uuid_json(&self.beneficiary_id),
            "beneficiary_revision": Value::from(self.beneficiary_revision),
            "funding_account_id": wire::uuid_json(&self.funding_account_id),
            "value_date": wire::date_json(&self.value_date),
            "connector": Value::String(self.connector.as_str().to_string()),
            "targets": self.targets,
            "total": wire::money_json(&self.total),
            "intent_digest": Value::String(self.intent_digest),
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "effect_id": match self.effect_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "payment_id": match self.payment_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::workflow::types::ApprovalRow {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "approval_id".to_string(),
            wire::uuid_json(&self.approval_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "book_id".to_string(),
            match self.book_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("request_nonce".to_string(), Value::from(self.request_nonce));
        o.insert("operation".to_string(), Value::String(self.operation));
        o.insert(
            "contract_version".to_string(),
            Value::from(self.contract_version as i64),
        );
        o.insert("bound_digest".to_string(), Value::String(self.bound_digest));
        o.insert(
            "source_kind".to_string(),
            match self.source_kind {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "source_id".to_string(),
            match self.source_id {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "source_version".to_string(),
            match self.source_version {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "amount".to_string(),
            match self.amount {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "currency".to_string(),
            match self.currency {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "beneficiary_id".to_string(),
            match self.beneficiary_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "beneficiary_revision".to_string(),
            match self.beneficiary_revision {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert("policy_versions".to_string(), self.policy_versions);
        o.insert("approver_spec".to_string(), self.approver_spec);
        o.insert(
            "expires_at".to_string(),
            match self.expires_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("impact_preview".to_string(), self.impact_preview);
        o.insert("requester".to_string(), self.requester);
        o.insert(
            "requester_membership_id".to_string(),
            match self.requester_membership_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "requester_auth_version".to_string(),
            match self.requester_auth_version {
                Some(x) => Value::from(x as i64),
                None => Value::Null,
            },
        );
        o.insert(
            "request_channel".to_string(),
            match self.request_channel {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "proposal_ref".to_string(),
            match self.proposal_ref {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "state".to_string(),
            Value::String(self.state.as_str().to_string()),
        );
        o.insert(
            "decided_at".to_string(),
            match self.decided_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "decision_reason".to_string(),
            match self.decision_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "consumed_command_id".to_string(),
            match self.consumed_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "work_item_id".to_string(),
            match self.work_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "evidence_id".to_string(),
            match self.evidence_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::workflow::types::ApprovalStepRow {
    fn into_json(self) -> Value {
        json!({
            "step_id": wire::uuid_json(&self.step_id),
            "approval_id": wire::uuid_json(&self.approval_id),
            "seq": Value::from(self.seq as i64),
            "actor": self.actor,
            "actor_membership_id": wire::uuid_json(&self.actor_membership_id),
            "authorization_version": Value::from(self.authorization_version as i64),
            "decision": Value::String(self.decision.as_str().to_string()),
            "reason": match self.reason { Some(x) => Value::String(x), None => Value::Null },
            "decided_at": match self.decided_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::workflow::types::WorkItemRow {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "work_item_id".to_string(),
            wire::uuid_json(&self.work_item_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "book_id".to_string(),
            match self.book_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("item_type".to_string(), Value::String(self.item_type));
        o.insert(
            "source_kind".to_string(),
            match self.source_kind {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "source_id".to_string(),
            match self.source_id {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "source_version".to_string(),
            match self.source_version {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert("title_key".to_string(), Value::String(self.title_key));
        o.insert("safe_parameters".to_string(), self.safe_parameters);
        o.insert(
            "reason_code".to_string(),
            match self.reason_code {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert("priority".to_string(), Value::from(self.priority as i64));
        o.insert(
            "due_at".to_string(),
            match self.due_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("queue".to_string(), Value::String(self.queue));
        o.insert(
            "status".to_string(),
            Value::String(self.status.as_str().to_string()),
        );
        o.insert("available_actions".to_string(), self.available_actions);
        o.insert("blocked_reasons".to_string(), self.blocked_reasons);
        o.insert("evidence_refs".to_string(), self.evidence_refs);
        o.insert("required".to_string(), Value::Bool(self.required));
        o.insert("dedupe_key".to_string(), Value::String(self.dedupe_key));
        o.insert("claimed_by".to_string(), self.claimed_by);
        o.insert(
            "lease_owner".to_string(),
            match self.lease_owner {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "lease_expiry".to_string(),
            match self.lease_expiry {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("fencing".to_string(), Value::from(self.fencing));
        o.insert(
            "snoozed_until".to_string(),
            match self.snoozed_until {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "resolved_by".to_string(),
            match self.resolved_by {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "resolved_at".to_string(),
            match self.resolved_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "resolution".to_string(),
            match self.resolution {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "resolution_command_id".to_string(),
            match self.resolution_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::workflow::types::ActionPreviewRow {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert("preview_id".to_string(), wire::uuid_json(&self.preview_id));
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "book_id".to_string(),
            match self.book_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "attempt_no".to_string(),
            Value::from(self.attempt_no as i64),
        );
        o.insert("principal".to_string(), self.principal);
        o.insert(
            "principal_id".to_string(),
            wire::uuid_json(&self.principal_id),
        );
        o.insert(
            "membership_id".to_string(),
            wire::uuid_json(&self.membership_id),
        );
        o.insert(
            "authorization_version".to_string(),
            Value::from(self.authorization_version as i64),
        );
        o.insert("command_type".to_string(), Value::String(self.command_type));
        o.insert(
            "contract_version".to_string(),
            Value::from(self.contract_version as i64),
        );
        o.insert("bound_digest".to_string(), Value::String(self.bound_digest));
        o.insert("target".to_string(), self.target);
        o.insert(
            "policy_set_id".to_string(),
            match self.policy_set_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "policy_revision".to_string(),
            match self.policy_revision {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "policy_decision_id".to_string(),
            match self.policy_decision_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "policy_outcome".to_string(),
            match self.policy_outcome {
                Some(x) => Value::String(x.as_str().to_string()),
                None => Value::Null,
            },
        );
        o.insert("plan".to_string(), self.plan);
        o.insert("intended_effects".to_string(), self.intended_effects);
        o.insert("evidence_refs".to_string(), self.evidence_refs);
        o.insert(
            "status".to_string(),
            Value::String(self.status.as_str().to_string()),
        );
        o.insert(
            "expires_at".to_string(),
            match self.expires_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "executed_command_id".to_string(),
            match self.executed_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "staleness_reason".to_string(),
            match self.staleness_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "evidence_id".to_string(),
            match self.evidence_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::workflow::types::PolicySetRow {
    fn into_json(self) -> Value {
        json!({
            "policy_set_id": wire::uuid_json(&self.policy_set_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "name": Value::String(self.name),
            "revision": Value::from(self.revision as i64),
            "status": Value::String(self.status.as_str().to_string()),
            "description": match self.description { Some(x) => Value::String(x), None => Value::Null },
            "default_effect": Value::String(self.default_effect.as_str().to_string()),
            "rules_digest": Value::String(self.rules_digest),
            "created_by": self.created_by,
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::workflow::types::PolicyDecisionRow {
    fn into_json(self) -> Value {
        json!({
            "decision_id": wire::uuid_json(&self.decision_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "policy_set_id": match self.policy_set_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "policy_revision": Value::String(self.policy_revision),
            "principal": self.principal,
            "membership_id": match self.membership_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "authorization_version": Value::from(self.authorization_version as i64),
            "scopes": self.scopes,
            "capabilities": self.capabilities,
            "command_type": Value::String(self.command_type),
            "contract_version": Value::from(self.contract_version as i64),
            "target": self.target,
            "payload_digest": Value::String(self.payload_digest),
            "channel": match self.channel { Some(x) => Value::String(x), None => Value::Null },
            "input_hash": Value::String(self.input_hash),
            "input_facts": self.input_facts,
            "outcome": Value::String(self.outcome.as_str().to_string()),
            "matched_rules": self.matched_rules,
            "explanation": self.explanation,
            "command_id": match self.command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::workflow::types::PolicyRuleRow {
    fn into_json(self) -> Value {
        json!({
            "rule_id": wire::uuid_json(&self.rule_id),
            "policy_set_id": wire::uuid_json(&self.policy_set_id),
            "ordinal": Value::from(self.ordinal as i64),
            "effect": Value::String(self.effect.as_str().to_string()),
            "rule_key": Value::String(self.rule_key),
            "name": Value::String(self.name),
            "condition": self.condition,
            "approval_spec": match self.approval_spec { Some(x) => x, None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::assets::types::ScheduleVersionRow {
    fn into_json(self) -> Value {
        json!({
            "schedule_version_id": wire::uuid_json(&self.schedule_version_id),
            "schedule_id": wire::uuid_json(&self.schedule_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "version": Value::from(self.version),
            "effective_from": wire::date_json(&self.effective_from),
            "method": Value::String(self.method),
            "spec": self.spec,
            "spec_digest": Value::String(self.spec_digest),
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::assets::types::ScheduleRow {
    fn into_json(self) -> Value {
        json!({
            "schedule_id": wire::uuid_json(&self.schedule_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "subject_kind": Value::String(self.subject_kind.as_str().to_string()),
            "subject_id": wire::uuid_json(&self.subject_id),
            "source_kind": Value::String(self.source_kind),
            "status": Value::String(self.status.as_str().to_string()),
            "current_version": Value::from(self.current_version),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::assets::types::LeaseProfileRow {
    fn into_json(self) -> Value {
        json!({
            "profile_id": wire::uuid_json(&self.profile_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "code": Value::String(self.code),
            "adapter": Value::String(self.adapter),
            "status": Value::String(self.status.as_str().to_string()),
            "capabilities": self.capabilities,
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::banking::types::BankImportRow {
    fn into_json(self) -> Value {
        json!({
            "import_id": wire::uuid_json(&self.import_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "bank_account_id": wire::uuid_json(&self.bank_account_id),
            "source_kind": Value::String(self.source_kind),
            "source_name": Value::String(self.source_name),
            "source_sha256": Value::String(self.source_sha256),
            "content_bytes": Value::from(self.content_bytes),
            "parser_name": Value::String(self.parser_name),
            "parser_version": Value::from(self.parser_version as i64),
            "mapping": self.mapping,
            "status": Value::String(self.status),
            "stats": self.stats,
            "assumptions": self.assumptions,
            "unmapped_fields": self.unmapped_fields,
            "evidence_id": match self.evidence_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::books::types::TreatmentMap {
    fn into_json(self) -> Value {
        json!({
            "treatment_map_id": wire::uuid_json(&self.treatment_map_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "source_kind": Value::String(self.source_kind),
            "version": Value::from(self.version as i64),
            "status": Value::String(self.status.as_str().to_string()),
            "name": Value::String(self.name),
            "description": Value::String(self.description),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::close::types::CloseDefinition {
    fn into_json(self) -> Value {
        json!({
            "definition_id": wire::uuid_json(&self.definition_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "owner": Value::String(self.owner),
            "required_signoffs": Value::from(self.required_signoffs as i64),
            "exception_policy": self.exception_policy,
            "status": Value::String(self.status.as_str().to_string()),
            "version": Value::from(self.version as i64),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::close::types::DefinitionCheck {
    fn into_json(self) -> Value {
        json!({
            "check_key": Value::String(self.check_key),
            "ordinal": Value::from(self.ordinal as i64),
            "kind": Value::String(self.kind.as_str().to_string()),
            "level": Value::String(self.level.as_str().to_string()),
            "params": self.params,
            "evidence_required": Value::Bool(self.evidence_required),
            "waivable": Value::Bool(self.waivable)
        })
    }
}

impl RowJson for crate::finance::close::types::CloseRun {
    fn into_json(self) -> Value {
        json!({
            "run_id": wire::uuid_json(&self.run_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "fiscal_period_id": wire::uuid_json(&self.fiscal_period_id),
            "definition_id": wire::uuid_json(&self.definition_id),
            "definition_version": Value::from(self.definition_version as i64),
            "status": Value::String(self.status.as_str().to_string()),
            "commit_snapshot_id": match self.commit_snapshot_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "committed_command_id": match self.committed_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reopened_command_id": match self.reopened_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reopen_reason": match self.reopen_reason { Some(x) => Value::String(x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::close::types::ReadinessSnapshot {
    fn into_json(self) -> Value {
        json!({
            "snapshot_id": wire::uuid_json(&self.snapshot_id),
            "run_id": wire::uuid_json(&self.run_id),
            "definition_version": Value::from(self.definition_version as i64),
            "book_head": Value::from(self.book_head),
            "for_commit": Value::Bool(self.for_commit),
            "evaluator_kind": Value::String(self.evaluator_kind),
            "evaluator_id": wire::uuid_json(&self.evaluator_id),
            "command_id": wire::uuid_json(&self.command_id),
            "evaluated_at": Value::String(self.evaluated_at)
        })
    }
}

impl RowJson for crate::finance::commands::types::AuditEvent {
    fn into_json(self) -> Value {
        json!({
            "audit_id": wire::uuid_json(&self.audit_id),
            "command_id": match self.command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "phase": Value::String(self.phase),
            "outcome": Value::String(self.outcome.as_str().to_string()),
            "operation": match self.operation { Some(x) => Value::String(x), None => Value::Null },
            "idempotency_key": match self.idempotency_key { Some(x) => Value::String(x), None => Value::Null },
            "payload_digest": match self.payload_digest { Some(x) => Value::String(x), None => Value::Null },
            "principal_kind": match self.principal_kind { Some(x) => Value::String(x), None => Value::Null },
            "principal_id": match self.principal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "membership_id": match self.membership_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "entity_id": match self.entity_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "tenant_id": match self.tenant_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "channel": match self.channel { Some(x) => Value::String(x), None => Value::Null },
            "claim_id": match self.claim_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "error_code": match self.error_code { Some(x) => Value::String(x), None => Value::Null },
            "error_reason": match self.error_reason { Some(x) => Value::String(x), None => Value::Null },
            "state_before_digest": match self.state_before_digest { Some(x) => Value::String(x), None => Value::Null },
            "state_after_digest": match self.state_after_digest { Some(x) => Value::String(x), None => Value::Null },
            "correlation_id": match self.correlation_id { Some(x) => Value::String(x), None => Value::Null },
            "causation_id": match self.causation_id { Some(x) => Value::String(x), None => Value::Null },
            "detail": match self.detail { Some(x) => x, None => Value::Null },
            "recorded_at": match self.recorded_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::commands::types::CommandEffect {
    fn into_json(self) -> Value {
        json!({
            "effect_id": wire::uuid_json(&self.effect_id),
            "command_id": wire::uuid_json(&self.command_id),
            "ordinal": Value::from(self.ordinal as i64),
            "effect_kind": Value::String(self.effect_kind),
            "effect_key": Value::String(self.effect_key),
            "target_book_id": match self.target_book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "target": match self.target { Some(x) => Value::String(x), None => Value::Null },
            "request_digest": Value::String(self.request_digest),
            "outcome": Value::String(self.outcome.as_str().to_string()),
            "result_ref": match self.result_ref { Some(x) => Value::String(x), None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::commands::types::CommandReceipt {
    fn into_json(self) -> Value {
        json!({
            "command_id": wire::uuid_json(&self.command_id),
            "operation": Value::String(self.operation),
            "contract_version": Value::from(self.contract_version as i64),
            "idempotency_key": Value::String(self.idempotency_key),
            "payload_digest": Value::String(self.payload_digest),
            "principal_kind": Value::String(self.principal_kind),
            "principal_id": wire::uuid_json(&self.principal_id),
            "membership_id": match self.membership_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "claim_id": match self.claim_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "channel": Value::String(self.channel),
            "state": Value::String(self.state.as_str().to_string()),
            "result": match self.result { Some(x) => x, None => Value::Null },
            "error_code": match self.error_code { Some(x) => Value::String(x), None => Value::Null },
            "error_reason": match self.error_reason { Some(x) => Value::String(x), None => Value::Null },
            "business_ids": self.business_ids,
            "correlation_id": match self.correlation_id { Some(x) => Value::String(x), None => Value::Null },
            "causation_id": match self.causation_id { Some(x) => Value::String(x), None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "completed_at": match self.completed_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::commercial::documents::types::DocumentSeries {
    fn into_json(self) -> Value {
        json!({
            "series_id": wire::uuid_json(&self.series_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "kind": Value::String(self.kind.as_str().to_string()),
            "code": Value::String(self.code),
            "label": Value::String(self.label),
            "prefix": Value::String(self.prefix),
            "fiscal_profile": Value::String(self.fiscal_profile.as_str().to_string()),
            "numbering_scope": Value::String(self.numbering_scope.as_str().to_string()),
            "next_number_start": Value::from(self.next_number_start),
            "requires_approval": Value::Bool(self.requires_approval),
            "is_active": Value::Bool(self.is_active),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::commercial::documents::types::DocumentHeader {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert("header_id".to_string(), wire::uuid_json(&self.header_id));
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "kind".to_string(),
            Value::String(self.kind.as_str().to_string()),
        );
        o.insert(
            "status".to_string(),
            Value::String(self.status.as_str().to_string()),
        );
        o.insert(
            "party_id".to_string(),
            match self.party_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "book_id".to_string(),
            match self.book_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "series_id".to_string(),
            match self.series_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "document_number".to_string(),
            match self.document_number {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "temporary_ref".to_string(),
            Value::String(self.temporary_ref),
        );
        o.insert(
            "fiscal_year_key".to_string(),
            match self.fiscal_year_key {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "sequence_number".to_string(),
            match self.sequence_number {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "accounting_date".to_string(),
            match self.accounting_date {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "issue_date".to_string(),
            match self.issue_date {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "due_date".to_string(),
            match self.due_date {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert(
            "payment_terms_id".to_string(),
            match self.payment_terms_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "doc_discount_percent".to_string(),
            match self.doc_discount_percent {
                Some(x) => wire::money_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "doc_discount_amount".to_string(),
            match self.doc_discount_amount {
                Some(x) => wire::money_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "original_header_id".to_string(),
            match self.original_header_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "independent_credit_reason".to_string(),
            match self.independent_credit_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "corrected_by_header_id".to_string(),
            match self.corrected_by_header_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "calc_version".to_string(),
            match self.calc_version {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "policy_version".to_string(),
            match self.policy_version {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "snapshot_digest".to_string(),
            match self.snapshot_digest {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "snapshot_object_key".to_string(),
            match self.snapshot_object_key {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "evidence_id".to_string(),
            match self.evidence_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "issued_command_id".to_string(),
            match self.issued_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "issued_at".to_string(),
            match self.issued_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "issued_by_kind".to_string(),
            match self.issued_by_kind {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "issued_by_id".to_string(),
            match self.issued_by_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "journal_id".to_string(),
            match self.journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "void_command_id".to_string(),
            match self.void_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "voided_at".to_string(),
            match self.voided_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "void_journal_id".to_string(),
            match self.void_journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "void_reason".to_string(),
            match self.void_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "extended_total".to_string(),
            wire::money_json(&self.extended_total),
        );
        o.insert(
            "discount_total".to_string(),
            wire::money_json(&self.discount_total),
        );
        o.insert("net_total".to_string(), wire::money_json(&self.net_total));
        o.insert("tax_total".to_string(), wire::money_json(&self.tax_total));
        o.insert(
            "gross_total".to_string(),
            wire::money_json(&self.gross_total),
        );
        o.insert(
            "rounding_residual".to_string(),
            wire::money_json(&self.rounding_residual),
        );
        o.insert("memo".to_string(), Value::String(self.memo));
        o.insert(
            "source_channel".to_string(),
            Value::String(self.source_channel),
        );
        o.insert("detail".to_string(), self.detail);
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_by_kind".to_string(),
            Value::String(self.created_by_kind),
        );
        o.insert(
            "created_by_id".to_string(),
            wire::uuid_json(&self.created_by_id),
        );
        o.insert("created_at".to_string(), wire::dt_json(&self.created_at));
        o.insert("updated_at".to_string(), wire::dt_json(&self.updated_at));
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::commercial::documents::types::DocumentLine {
    fn into_json(self) -> Value {
        json!({
            "line_id": wire::uuid_json(&self.line_id),
            "header_id": wire::uuid_json(&self.header_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "ordinal": Value::from(self.ordinal as i64),
            "description": Value::String(self.description),
            "catalog_item_id": match self.catalog_item_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "account_id": match self.account_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "quantity": Value::String(self.quantity.normalize().to_string()),
            "unit_price": wire::money_json(&self.unit_price),
            "discount_percent": Value::String(self.discount_percent.normalize().to_string()),
            "extended": wire::money_json(&self.extended),
            "line_discount": wire::money_json(&self.line_discount),
            "doc_discount_share": Value::String(self.doc_discount_share.normalize().to_string()),
            "tax_base": wire::money_json(&self.tax_base),
            "net_amount": wire::money_json(&self.net_amount),
            "tax_amount": wire::money_json(&self.tax_amount),
            "gross_amount": wire::money_json(&self.gross_amount),
            "tax_code": match self.tax_code { Some(x) => Value::String(x), None => Value::Null },
            "tax_mode": match self.tax_mode { Some(x) => serde_json::to_value(x).unwrap_or(Value::Null), None => Value::Null },
            "uom_code": match self.uom_code { Some(x) => Value::String(x), None => Value::Null },
            "source_line_ref": match self.source_line_ref { Some(x) => Value::String(x), None => Value::Null },
            "dimension_set_id": match self.dimension_set_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "detail": self.detail,
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::commercial::master_data::types::AccountRoleMapping {
    fn into_json(self) -> Value {
        json!({
            "account_role_mapping_id": wire::uuid_json(&self.account_role_mapping_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "account_role": Value::String(self.account_role.as_str().to_string()),
            "account_id": wire::uuid_json(&self.account_id),
            "currency": match self.currency { Some(x) => Value::String(x), None => Value::Null },
            "priority": Value::from(self.priority as i64),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::commercial::master_data::types::BeneficiaryDetail {
    fn into_json(self) -> Value {
        json!({
            "beneficiary_id": wire::uuid_json(&self.beneficiary_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "party_id": wire::uuid_json(&self.party_id),
            "label": Value::String(self.label),
            "currency": Value::String(self.currency),
            "account_display": Value::String(self.account_display),
            "secret_ref": Value::String(self.secret_ref),
            "detail_hash": Value::String(self.detail_hash),
            "status": Value::String(self.status.as_str().to_string()),
            "current_revision": Value::from(self.current_revision),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::commercial::master_data::types::CatalogItem {
    fn into_json(self) -> Value {
        json!({
            "catalog_item_id": wire::uuid_json(&self.catalog_item_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "sku": Value::String(self.sku),
            "label": Value::String(self.label),
            "description": Value::String(self.description),
            "item_kind": Value::String(self.item_kind.as_str().to_string()),
            "uom_code": match self.uom_code { Some(x) => Value::String(x), None => Value::Null },
            "status": Value::String(self.status.as_str().to_string()),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::commercial::master_data::catalog::UnitOfMeasure {
    fn into_json(self) -> Value {
        json!({
            "entity_id": wire::uuid_json(&self.entity_id),
            "uom_code": Value::String(self.uom_code),
            "label": Value::String(self.label),
            "dimension": Value::String(self.dimension.as_str().to_string()),
            "base_ratio": Value::String(self.base_ratio),
            "created_at": wire::dt_json(&self.created_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::commercial::master_data::types::Price {
    fn into_json(self) -> Value {
        json!({
            "price_id": wire::uuid_json(&self.price_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "catalog_item_id": wire::uuid_json(&self.catalog_item_id),
            "price_list": Value::String(self.price_list),
            "currency": Value::String(self.currency),
            "unit_price": Value::String(self.unit_price),
            "valid_from": Value::String(self.valid_from),
            "valid_to": match self.valid_to { Some(x) => Value::String(x), None => Value::Null },
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::commercial::master_data::types::Party {
    fn into_json(self) -> Value {
        json!({
            "party_id": wire::uuid_json(&self.party_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "display_name": Value::String(self.display_name),
            "party_kind": Value::String(self.party_kind.as_str().to_string()),
            "external_ref": match self.external_ref { Some(x) => Value::String(x), None => Value::Null },
            "status": Value::String(self.status.as_str().to_string()),
            "notes": Value::String(self.notes),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_by_kind": Value::String(self.created_by_kind),
            "created_by_id": wire::uuid_json(&self.created_by_id),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::consolidation::types::ConsGroup {
    fn into_json(self) -> Value {
        json!({
            "cons_group_id": wire::uuid_json(&self.cons_group_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "reporting_currency": Value::String(self.reporting_currency),
            "rate_version_id": match self.rate_version_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "rounding_account": match self.rounding_account { Some(x) => Value::String(x), None => Value::Null },
            "status": Value::String(self.status.as_str().to_string()),
            "next_group_seq": Value::from(self.next_group_seq),
            "version": Value::from(self.version),
            "created_by": wire::uuid_json(&self.created_by),
            "created_command_id": wire::uuid_json(&self.created_command_id)
        })
    }
}

impl RowJson for crate::finance::consolidation::types::ConsMember {
    fn into_json(self) -> Value {
        json!({
            "member_id": wire::uuid_json(&self.member_id),
            "cons_group_id": wire::uuid_json(&self.cons_group_id),
            "source_entity_id": wire::uuid_json(&self.source_entity_id),
            "source_tenant_id": wire::uuid_json(&self.source_tenant_id),
            "source_book_id": wire::uuid_json(&self.source_book_id),
            "ownership_pct": wire::money_json(&self.ownership_pct),
            "effective_from": wire::date_json(&self.effective_from),
            "effective_to": match self.effective_to { Some(x) => wire::date_json(&x), None => Value::Null },
            "included": Value::Bool(self.included),
            "status": Value::String(self.status.as_str().to_string()),
            "authorized_by": wire::uuid_json(&self.authorized_by),
            "authorized_principal_kind": Value::String(self.authorized_principal_kind),
            "authorized_membership_id": wire::uuid_json(&self.authorized_membership_id),
            "authorized_version": Value::from(self.authorized_version as i64),
            "version": Value::from(self.version),
            "created_command_id": wire::uuid_json(&self.created_command_id)
        })
    }
}

impl RowJson for crate::finance::consolidation::types::ConsMapping {
    fn into_json(self) -> Value {
        json!({
            "cons_group_id": wire::uuid_json(&self.cons_group_id),
            "source_entity_id": wire::uuid_json(&self.source_entity_id),
            "source_account_number": Value::String(self.source_account_number),
            "group_account_number": Value::String(self.group_account_number),
            "status": Value::String(self.status),
            "version": Value::from(self.version)
        })
    }
}

impl RowJson for crate::finance::consolidation::types::ConsEliminationRule {
    fn into_json(self) -> Value {
        json!({
            "rule_id": wire::uuid_json(&self.rule_id),
            "cons_group_id": wire::uuid_json(&self.cons_group_id),
            "kind": Value::String(self.kind.as_str().to_string()),
            "due_to_group_account": Value::String(self.due_to_group_account),
            "due_from_group_account": Value::String(self.due_from_group_account),
            "status": Value::String(self.status.as_str().to_string()),
            "created_by": wire::uuid_json(&self.created_by),
            "reviewed_by": match self.reviewed_by { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "version": Value::from(self.version)
        })
    }
}

impl RowJson for crate::finance::consolidation::types::ConsRunSource {
    fn into_json(self) -> Value {
        json!({
            "run_id": wire::uuid_json(&self.run_id),
            "member_id": wire::uuid_json(&self.member_id),
            "source_entity_id": wire::uuid_json(&self.source_entity_id),
            "source_tenant_id": match self.source_tenant_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "source_book_id": wire::uuid_json(&self.source_book_id),
            "status": Value::String(self.status.as_str().to_string()),
            "reason": match self.reason { Some(x) => Value::String(x), None => Value::Null },
            "cutoff_date": wire::date_json(&self.cutoff_date),
            "head_seq": match self.head_seq { Some(x) => Value::from(x), None => Value::Null },
            "book_kind": match self.book_kind { Some(x) => Value::String(x), None => Value::Null },
            "book_lifecycle": match self.book_lifecycle { Some(x) => Value::String(x), None => Value::Null },
            "book_version": match self.book_version { Some(x) => Value::from(x as i64), None => Value::Null },
            "book_currency": match self.book_currency { Some(x) => Value::String(x), None => Value::Null },
            "book_policy_version": match self.book_policy_version { Some(x) => Value::String(x), None => Value::Null },
            "entity_config_version": match self.entity_config_version { Some(x) => Value::from(x as i64), None => Value::Null },
            "authorized_membership_id": match self.authorized_membership_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "authorized_version": match self.authorized_version { Some(x) => Value::from(x as i64), None => Value::Null },
            "mapping_digest": match self.mapping_digest { Some(x) => Value::String(x), None => Value::Null },
            "journals_read": Value::from(self.journals_read as i64),
            "lines_read": Value::from(self.lines_read as i64),
            "ic_rows_read": Value::from(self.ic_rows_read as i64),
            "observed_at": Value::String(self.observed_at)
        })
    }
}

impl RowJson for crate::finance::treasury::sources::SourceStatus {
    fn into_json(self) -> Value {
        json!({
            "kind": Value::String(self.kind),
            "watermark": match self.watermark { Some(x) => wire::dt_json(&x), None => Value::Null },
            "state": Value::String(self.state),
            "stale": Value::Bool(self.stale),
            "item_count": Value::from(self.item_count)
        })
    }
}

impl RowJson for crate::finance::consolidation::snapshot::SourceSnapshot {
    fn into_json(self) -> Value {
        json!({
            "head_before": Value::from(self.head_before),
            "head_after": Value::from(self.head_after),
            "book_kind": Value::String(self.book_kind),
            "book_lifecycle": Value::String(self.book_lifecycle),
            "book_version": Value::from(self.book_version as i64),
            "book_currency": Value::String(self.book_currency),
            "book_policy_version": match self.book_policy_version { Some(x) => Value::String(x), None => Value::Null },
            "entity_config_version": Value::from(self.entity_config_version as i64),
            "functional_currency": Value::String(self.functional_currency),
            "journals": Value::Array(self.journals.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "ic_operations": Value::Array(self.ic_operations.into_iter().map(|x| RowJson::into_json(x)).collect()),
            "ic_accounts": Value::Array(self.ic_accounts.into_iter().map(|x| Value::Array(vec![Value::String(x.0), wire::uuid_json(&x.1), Value::String(x.2)])).collect())
        })
    }
}

impl RowJson for crate::finance::consolidation::snapshot::SourceJournal {
    fn into_json(self) -> Value {
        json!({
            "journal_id": wire::uuid_json(&self.journal_id),
            "head_seq": Value::from(self.head_seq),
            "accounting_date": wire::date_json(&self.accounting_date),
            "description": Value::String(self.description),
            "source_event_id": wire::uuid_json(&self.source_event_id),
            "command_id": wire::uuid_json(&self.command_id),
            "lines": Value::Array(self.lines.into_iter().map(|x| RowJson::into_json(x)).collect())
        })
    }
}

impl RowJson for crate::finance::consolidation::snapshot::SourceLine {
    fn into_json(self) -> Value {
        json!({
            "line_id": wire::uuid_json(&self.line_id),
            "ordinal": Value::from(self.ordinal as i64),
            "account_number": Value::String(self.account_number),
            "debit": wire::money_json(&self.debit),
            "credit": wire::money_json(&self.credit),
            "functional_currency": Value::String(self.functional_currency)
        })
    }
}

impl RowJson for crate::finance::consolidation::snapshot::IcRow {
    fn into_json(self) -> Value {
        json!({
            "operation_id": wire::uuid_json(&self.operation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "correlation_id": Value::String(self.correlation_id),
            "recorded_side": Value::String(self.recorded_side),
            "counterpart_entity_id": wire::uuid_json(&self.counterpart_entity_id),
            "state": Value::String(self.state),
            "committed_journal_id": match self.committed_journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "compensation_journal_id": match self.compensation_journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "book_id": wire::uuid_json(&self.book_id)
        })
    }
}

impl RowJson for crate::finance::context::books::Book {
    fn into_json(self) -> Value {
        json!({
            "id": wire::uuid_json(&self.id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "kind": Value::String(self.kind.as_str().to_string()),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "version": Value::from(self.version as i64)
        })
    }
}

impl RowJson for crate::finance::context::calendar::FiscalPeriod {
    fn into_json(self) -> Value {
        json!({
            "id": wire::uuid_json(&self.id),
            "fiscal_year_id": wire::uuid_json(&self.fiscal_year_id),
            "book_id": wire::uuid_json(&self.book_id),
            "seq": Value::from(self.seq as i64),
            "name": Value::String(self.name),
            "start_date": wire::date_json(&self.start_date),
            "end_date": wire::date_json(&self.end_date),
            "state": Value::String(self.state.as_str().to_string()),
            "closed_by_operation": match self.closed_by_operation { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "open_operation_id": match self.open_operation_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reopen_reason": match self.reopen_reason { Some(x) => Value::String(x), None => Value::Null },
            "version": Value::from(self.version as i64)
        })
    }
}

impl RowJson for crate::finance::context::entity::LegalEntityProfile {
    fn into_json(self) -> Value {
        json!({
            "entity_id": wire::uuid_json(&self.entity_id),
            "display_name": Value::String(self.display_name),
            "legal_name": Value::String(self.legal_name),
            "functional_currency": Value::String(self.functional_currency.as_str().to_string()),
            "accounting_timezone": Value::String(self.accounting_timezone),
            "profile_kind": Value::String(self.profile_kind),
            "profile_version": Value::String(self.profile_version),
            "country_pack_version": Value::String(self.country_pack_version),
            "primary_book_id": match self.primary_book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "first_posted_at": match self.first_posted_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "migration_state": Value::String(self.migration_state),
            "version": Value::from(self.version as i64)
        })
    }
}

impl RowJson for crate::finance::expenses::types::ExpenseClaim {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert("claim_id".to_string(), wire::uuid_json(&self.claim_id));
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "employee_party_id".to_string(),
            wire::uuid_json(&self.employee_party_id),
        );
        o.insert("book_id".to_string(), wire::uuid_json(&self.book_id));
        o.insert(
            "claim_reference".to_string(),
            Value::String(self.claim_reference),
        );
        o.insert(
            "claim_ref_norm".to_string(),
            Value::String(self.claim_ref_norm),
        );
        o.insert(
            "ref_serial".to_string(),
            Value::from(self.ref_serial as i64),
        );
        o.insert(
            "report_date".to_string(),
            wire::date_json(&self.report_date),
        );
        o.insert(
            "received_channel".to_string(),
            Value::String(self.received_channel),
        );
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert(
            "card_party_id".to_string(),
            match self.card_party_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "beneficiary_id".to_string(),
            match self.beneficiary_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "beneficiary_revision".to_string(),
            match self.beneficiary_revision {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "memo".to_string(),
            match self.memo {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "line_count".to_string(),
            Value::from(self.line_count as i64),
        );
        o.insert(
            "personal_total".to_string(),
            wire::money_json(&self.personal_total),
        );
        o.insert("card_total".to_string(), wire::money_json(&self.card_total));
        o.insert(
            "mileage_total".to_string(),
            wire::money_json(&self.mileage_total),
        );
        o.insert(
            "policy_set_name".to_string(),
            match self.policy_set_name {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "policy_decision_id".to_string(),
            match self.policy_decision_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "policy_outcome".to_string(),
            match self.policy_outcome {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "policy_revision".to_string(),
            match self.policy_revision {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "lifecycle".to_string(),
            Value::String(self.lifecycle.as_str().to_string()),
        );
        o.insert(
            "duplicate_state".to_string(),
            Value::String(self.duplicate_state.as_str().to_string()),
        );
        o.insert(
            "duplicate_work_item_id".to_string(),
            match self.duplicate_work_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "duplicate_of_claim_id".to_string(),
            match self.duplicate_of_claim_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "approval_id".to_string(),
            match self.approval_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "planned_accounting_date".to_string(),
            match self.planned_accounting_date {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert("request_nonce".to_string(), Value::from(self.request_nonce));
        o.insert(
            "employee_header_id".to_string(),
            match self.employee_header_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "card_header_id".to_string(),
            match self.card_header_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "employee_document_number".to_string(),
            match self.employee_document_number {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "card_document_number".to_string(),
            match self.card_document_number {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "employee_journal_id".to_string(),
            match self.employee_journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "card_journal_id".to_string(),
            match self.card_journal_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "employee_open_item_id".to_string(),
            match self.employee_open_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "card_open_item_id".to_string(),
            match self.card_open_item_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "reimbursed_total".to_string(),
            wire::money_json(&self.reimbursed_total),
        );
        o.insert(
            "reimbursement_state".to_string(),
            Value::String(self.reimbursement_state.as_str().to_string()),
        );
        o.insert(
            "reimbursed_at".to_string(),
            match self.reimbursed_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("event_seq".to_string(), Value::from(self.event_seq));
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::expenses::types::ClaimLine {
    fn into_json(self) -> Value {
        json!({
            "line_id": wire::uuid_json(&self.line_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "claim_id": wire::uuid_json(&self.claim_id),
            "ordinal": Value::from(self.ordinal as i64),
            "description": Value::String(self.description),
            "expense_date": wire::date_json(&self.expense_date),
            "category": Value::String(self.category),
            "paid_by": Value::String(self.paid_by.as_str().to_string()),
            "amount": wire::money_json(&self.amount),
            "quantity": match self.quantity { Some(x) => wire::money_json(&x), None => Value::Null },
            "rate_id": match self.rate_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "account_id": match self.account_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "tax_code": match self.tax_code { Some(x) => Value::String(x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::expenses::types::ClaimReceipt {
    fn into_json(self) -> Value {
        json!({
            "receipt_id": wire::uuid_json(&self.receipt_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "claim_id": wire::uuid_json(&self.claim_id),
            "line_id": match self.line_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "evidence_id": match self.evidence_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "media_object_id": match self.media_object_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "checksum_sha256": match self.checksum_sha256 { Some(x) => Value::String(x), None => Value::Null },
            "receipt_number": match self.receipt_number { Some(x) => Value::String(x), None => Value::Null },
            "issued_date": match self.issued_date { Some(x) => wire::date_json(&x), None => Value::Null },
            "amount": match self.amount { Some(x) => wire::money_json(&x), None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::expenses::types::PolicyProfile {
    fn into_json(self) -> Value {
        json!({
            "profile_id": wire::uuid_json(&self.profile_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "name": Value::String(self.name),
            "revision": Value::from(self.revision as i64),
            "status": Value::String(self.status.as_str().to_string()),
            "description": match self.description { Some(x) => Value::String(x), None => Value::Null },
            "activated_at": match self.activated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::expenses::types::PolicyRate {
    fn into_json(self) -> Value {
        json!({
            "rate_id": wire::uuid_json(&self.rate_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "profile_id": wire::uuid_json(&self.profile_id),
            "rate_kind": Value::String(self.rate_kind.as_str().to_string()),
            "category": match self.category { Some(x) => Value::String(x), None => Value::Null },
            "currency": Value::String(self.currency),
            "rate": Value::String(self.rate.normalize().to_string()),
            "unit": Value::String(self.unit),
            "effective_from": wire::date_json(&self.effective_from),
            "effective_to": match self.effective_to { Some(x) => wire::date_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::expenses::types::CardClearing {
    fn into_json(self) -> Value {
        json!({
            "clearing_id": wire::uuid_json(&self.clearing_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "claim_id": wire::uuid_json(&self.claim_id),
            "card_party_id": wire::uuid_json(&self.card_party_id),
            "card_header_id": wire::uuid_json(&self.card_header_id),
            "card_open_item_id": wire::uuid_json(&self.card_open_item_id),
            "card_journal_id": wire::uuid_json(&self.card_journal_id),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "state": Value::String(self.state.as_str().to_string()),
            "cleared_payment_id": match self.cleared_payment_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "cleared_command_id": match self.cleared_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "cleared_at": match self.cleared_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::fx::types::RateVersion {
    fn into_json(self) -> Value {
        json!({
            "rate_version_id": wire::uuid_json(&self.rate_version_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "source": Value::String(self.source.as_str().to_string()),
            "source_name": Value::String(self.source_name),
            "version_label": Value::String(self.version_label),
            "effective_date": wire::date_json(&self.effective_date),
            "approved_by_kind": match self.approved_by_kind { Some(x) => Value::String(x), None => Value::Null },
            "approved_by_id": match self.approved_by_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "detail": self.detail,
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "seq": Value::from(self.seq)
        })
    }
}

impl RowJson for crate::finance::fx::types::StoredRate {
    fn into_json(self) -> Value {
        json!({
            "rate_id": wire::uuid_json(&self.rate_id),
            "rate_version_id": wire::uuid_json(&self.rate_version_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "base_currency": Value::String(self.base_currency),
            "quote_currency": Value::String(self.quote_currency),
            "rate": Value::String(self.rate.normalize().to_string()),
            "value_date": wire::date_json(&self.value_date),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::fx::types::Conversion {
    fn into_json(self) -> Value {
        json!({
            "conversion_id": wire::uuid_json(&self.conversion_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "purpose": Value::String(self.purpose.as_str().to_string()),
            "rate_version_id": wire::uuid_json(&self.rate_version_id),
            "rate_id": wire::uuid_json(&self.rate_id),
            "direction": Value::String(match self.direction { crate::finance::context::values::ConversionDirection::BaseToQuote => "BaseToQuote", crate::finance::context::values::ConversionDirection::QuoteToBase => "QuoteToBase" }.to_string()),
            "source_currency": Value::String(self.source_currency),
            "source_amount": wire::money_json(&self.source_amount),
            "functional_currency": Value::String(self.functional_currency),
            "functional_amount": wire::money_json(&self.functional_amount),
            "item_carry_delta": wire::money_json(&self.item_carry_delta),
            "advance_delta": wire::money_json(&self.advance_delta),
            "recognized": wire::money_json(&self.recognized),
            "rounding_mode": Value::String(self.rounding_mode),
            "rounding_residual": wire::money_json(&self.rounding_residual),
            "value_date": wire::date_json(&self.value_date),
            "subject_kind": Value::String(self.subject_kind.as_str().to_string()),
            "subject_id": wire::uuid_json(&self.subject_id),
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "detail": self.detail
        })
    }
}

impl RowJson for crate::finance::fx::types::RevaluationRun {
    fn into_json(self) -> Value {
        json!({
            "revaluation_id": wire::uuid_json(&self.revaluation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "policy_version": Value::String(self.policy_version),
            "as_of_date": wire::date_json(&self.as_of_date),
            "rate_version_id": wire::uuid_json(&self.rate_version_id),
            "status": Value::String(self.status.as_str().to_string()),
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reversal_journal_id": match self.reversal_journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "reversed_at": match self.reversed_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "reversed_command_id": match self.reversed_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version),
            "detail": self.detail
        })
    }
}

impl RowJson for crate::finance::fx::types::RevaluationLine {
    fn into_json(self) -> Value {
        json!({
            "line_id": wire::uuid_json(&self.line_id),
            "revaluation_id": wire::uuid_json(&self.revaluation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "side": Value::String(self.side),
            "open_item_id": wire::uuid_json(&self.open_item_id),
            "currency": Value::String(self.currency),
            "transaction_open": wire::money_json(&self.transaction_open),
            "prior_carry": wire::money_json(&self.prior_carry),
            "revalued_carry": wire::money_json(&self.revalued_carry),
            "adjustment": wire::money_json(&self.adjustment),
            "rate_version_id": wire::uuid_json(&self.rate_version_id),
            "rate_id": wire::uuid_json(&self.rate_id),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::integrations::document_delivery::types::RenderArtifact {
    fn into_json(self) -> Value {
        json!({
            "artifact_id": wire::uuid_json(&self.artifact_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "header_id": wire::uuid_json(&self.header_id),
            "document_kind": Value::String(self.document_kind),
            "document_number": Value::String(self.document_number),
            "snapshot_digest": Value::String(self.snapshot_digest),
            "render_template": Value::String(self.render_template),
            "template_version": Value::from(self.template_version as i64),
            "locale": Value::String(self.locale),
            "mime_type": Value::String(self.mime_type),
            "content_hash": Value::String(self.content_hash),
            "body": Value::String(self.body),
            "evidence_id": wire::uuid_json(&self.evidence_id),
            "created_command_id": match self.created_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::integrations::document_delivery::types::DeliveryIntent {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert("intent_id".to_string(), wire::uuid_json(&self.intent_id));
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert("header_id".to_string(), wire::uuid_json(&self.header_id));
        o.insert(
            "document_kind".to_string(),
            Value::String(self.document_kind),
        );
        o.insert(
            "document_number".to_string(),
            Value::String(self.document_number),
        );
        o.insert(
            "snapshot_digest".to_string(),
            Value::String(self.snapshot_digest),
        );
        o.insert(
            "channel".to_string(),
            Value::String(self.channel.as_str().to_string()),
        );
        o.insert("party_id".to_string(), wire::uuid_json(&self.party_id));
        o.insert(
            "recipient_channel_id".to_string(),
            match self.recipient_channel_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "recipient_address".to_string(),
            match self.recipient_address {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "artifact_id".to_string(),
            match self.artifact_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "status".to_string(),
            Value::String(self.status.as_str().to_string()),
        );
        o.insert("dedupe_key".to_string(), Value::String(self.dedupe_key));
        o.insert(
            "provider_message_key".to_string(),
            Value::String(self.provider_message_key),
        );
        o.insert(
            "enqueue_seq".to_string(),
            Value::from(self.enqueue_seq as i64),
        );
        o.insert("attempt_count".to_string(), Value::from(self.attempt_count));
        o.insert(
            "last_error_code".to_string(),
            match self.last_error_code {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "last_error_reason".to_string(),
            match self.last_error_reason {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "delivered_at".to_string(),
            match self.delivered_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "delivery_receipt".to_string(),
            match self.delivery_receipt {
                Some(x) => x,
                None => Value::Null,
            },
        );
        o.insert(
            "dead_letter_id".to_string(),
            match self.dead_letter_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_by_kind".to_string(),
            Value::String(self.created_by_kind),
        );
        o.insert(
            "created_by_id".to_string(),
            Value::String(self.created_by_id),
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::integrations::document_delivery::types::DeliveryAttempt {
    fn into_json(self) -> Value {
        json!({
            "attempt_id": wire::uuid_json(&self.attempt_id),
            "intent_id": wire::uuid_json(&self.intent_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "job_id": wire::uuid_json(&self.job_id),
            "attempt_no": Value::from(self.attempt_no as i64),
            "artifact_id": match self.artifact_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "recipient_address": match self.recipient_address { Some(x) => Value::String(x), None => Value::Null },
            "provider_message_key": Value::String(self.provider_message_key),
            "outcome": Value::String(self.outcome.as_str().to_string()),
            "failure_code": match self.failure_code { Some(x) => Value::String(x), None => Value::Null },
            "failure_reason": match self.failure_reason { Some(x) => Value::String(x), None => Value::Null },
            "provider_ref": match self.provider_ref { Some(x) => Value::String(x), None => Value::Null },
            "deduplicated": Value::Bool(self.deduplicated),
            "started_at": match self.started_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::integrations::payments::types::ConnectionRow {
    fn into_json(self) -> Value {
        json!({
            "connection_id": wire::uuid_json(&self.connection_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "provider": Value::String(self.provider),
            "connection_key": Value::String(self.connection_key),
            "connector_impl": Value::String(self.connector_impl),
            "mode": Value::String(self.mode.as_str().to_string()),
            "status": Value::String(self.status.as_str().to_string()),
            "webhook_secret": Value::String(self.webhook_secret),
            "webhook_verifier": Value::String(self.webhook_verifier),
            "replay_window_secs": Value::from(self.replay_window_secs),
            "bank_account_id": wire::uuid_json(&self.bank_account_id),
            "activated_approval_id": match self.activated_approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::integrations::payments::types::DispatchRow {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "dispatch_id".to_string(),
            wire::uuid_json(&self.dispatch_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert(
            "connection_id".to_string(),
            wire::uuid_json(&self.connection_id),
        );
        o.insert("intent_id".to_string(), wire::uuid_json(&self.intent_id));
        o.insert("effect_id".to_string(), wire::uuid_json(&self.effect_id));
        o.insert("provider".to_string(), Value::String(self.provider));
        o.insert(
            "provider_idempotency_key".to_string(),
            Value::String(self.provider_idempotency_key),
        );
        o.insert(
            "provider_ref".to_string(),
            match self.provider_ref {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert("amount".to_string(), wire::money_json(&self.amount));
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert("party_id".to_string(), wire::uuid_json(&self.party_id));
        o.insert(
            "beneficiary_id".to_string(),
            wire::uuid_json(&self.beneficiary_id),
        );
        o.insert(
            "beneficiary_revision".to_string(),
            Value::from(self.beneficiary_revision),
        );
        o.insert(
            "funding_account_id".to_string(),
            wire::uuid_json(&self.funding_account_id),
        );
        o.insert("book_id".to_string(), wire::uuid_json(&self.book_id));
        o.insert("value_date".to_string(), wire::date_json(&self.value_date));
        o.insert("targets".to_string(), self.targets);
        o.insert(
            "state".to_string(),
            Value::String(self.state.as_str().to_string()),
        );
        o.insert(
            "reconciliation".to_string(),
            match self.reconciliation {
                Some(x) => Value::String(x.as_str().to_string()),
                None => Value::Null,
            },
        );
        o.insert(
            "payment_id".to_string(),
            match self.payment_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "lease_owner".to_string(),
            match self.lease_owner {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "fencing".to_string(),
            match self.fencing {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "lease_ms".to_string(),
            match self.lease_ms {
                Some(x) => Value::from(x),
                None => Value::Null,
            },
        );
        o.insert(
            "submission_attempts".to_string(),
            Value::from(self.submission_attempts),
        );
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert("created_at".to_string(), wire::dt_json(&self.created_at));
        o.insert("updated_at".to_string(), wire::dt_json(&self.updated_at));
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::integrations::payments::types::SettlementReportRow {
    fn into_json(self) -> Value {
        json!({
            "report_row_id": wire::uuid_json(&self.report_row_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "connection_id": wire::uuid_json(&self.connection_id),
            "provider_report_id": Value::String(self.provider_report_id),
            "content_sha256": Value::String(self.content_sha256),
            "generated_at": Value::String(self.generated_at),
            "entry_count": Value::from(self.entry_count as i64),
            "status": Value::String(self.status.as_str().to_string()),
            "import_id": match self.import_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "staged_command_id": wire::uuid_json(&self.staged_command_id),
            "landed_command_id": match self.landed_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "staged_at": wire::dt_json(&self.staged_at),
            "landed_at": match self.landed_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::integrations::payments::types::SettlementLineRow {
    fn into_json(self) -> Value {
        json!({
            "line_row_id": wire::uuid_json(&self.line_row_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "report_row_id": wire::uuid_json(&self.report_row_id),
            "connection_id": wire::uuid_json(&self.connection_id),
            "row_index": Value::from(self.row_index),
            "provider_ref": Value::String(self.provider_ref),
            "kind": Value::String(self.kind.as_str().to_string()),
            "direction": Value::String(self.direction),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "booking_date": wire::date_json(&self.booking_date),
            "value_date": match self.value_date { Some(x) => wire::date_json(&x), None => Value::Null },
            "description": Value::String(self.description),
            "dispatch_id": match self.dispatch_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "payment_id": match self.payment_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "material_digest": Value::String(self.material_digest),
            "staged_row_id": match self.staged_row_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "bank_line_id": match self.bank_line_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "status": Value::String(self.status.as_str().to_string()),
            "created_at": wire::dt_json(&self.created_at)
        })
    }
}

impl RowJson for crate::finance::inventory::types::Warehouse {
    fn into_json(self) -> Value {
        json!({
            "warehouse_id": wire::uuid_json(&self.warehouse_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "row_version": Value::from(self.row_version),
            "created_at": wire::dt_json(&self.created_at),
            "updated_at": wire::dt_json(&self.updated_at)
        })
    }
}

impl RowJson for crate::finance::inventory::types::Location {
    fn into_json(self) -> Value {
        json!({
            "location_id": wire::uuid_json(&self.location_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "warehouse_id": wire::uuid_json(&self.warehouse_id),
            "code": Value::String(self.code),
            "is_default": Value::Bool(self.is_default),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::inventory::types::SourceDocument {
    fn into_json(self) -> Value {
        json!({
            "source_document_id": wire::uuid_json(&self.source_document_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "kind": Value::String(self.kind.as_str().to_string()),
            "external_ref": match self.external_ref { Some(x) => Value::String(x), None => Value::Null },
            "party_id": match self.party_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "header_id": match self.header_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::inventory::types::SourceDocumentLine {
    fn into_json(self) -> Value {
        json!({
            "source_line_id": wire::uuid_json(&self.source_line_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "source_document_id": wire::uuid_json(&self.source_document_id),
            "ordinal": Value::from(self.ordinal as i64),
            "item_id": wire::uuid_json(&self.item_id),
            "qty": Value::String(self.qty.normalize().to_string()),
            "uom": Value::String(self.uom),
            "unit_cost": match self.unit_cost { Some(x) => wire::money_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::jobs::types::DeadLetterRow {
    fn into_json(self) -> Value {
        json!({
            "dead_letter_id": wire::uuid_json(&self.dead_letter_id),
            "dedupe_key": Value::String(self.dedupe_key),
            "source_kind": Value::String(self.source_kind.as_str().to_string()),
            "source_id": wire::uuid_json(&self.source_id),
            "reason_code": Value::String(self.reason_code),
            "safe_detail": self.safe_detail,
            "action_hints": Value::Array(self.action_hints.into_iter().map(|x| Value::String(x)).collect()),
            "entity_id": match self.entity_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "recorded_at": match self.recorded_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "resolved_at": match self.resolved_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "resolution": match self.resolution { Some(x) => Value::String(x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::payables::rows::ScheduleRow {
    fn into_json(self) -> Value {
        json!({
            "schedule_id": wire::uuid_json(&self.schedule_id),
            "due_date": wire::date_json(&self.due_date),
            "amount": wire::money_json(&self.amount),
            "early_discount_percent": match self.early_discount_percent { Some(x) => wire::money_json(&x), None => Value::Null },
            "early_discount_before": match self.early_discount_before { Some(x) => wire::date_json(&x), None => Value::Null },
            "state": Value::String(self.state)
        })
    }
}

impl RowJson for crate::finance::posting::rows::BookJournal {
    fn into_json(self) -> Value {
        json!({
            "id": wire::uuid_json(&self.id),
            "book_id": wire::uuid_json(&self.book_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "fiscal_period_id": wire::uuid_json(&self.fiscal_period_id),
            "head_seq": Value::from(self.head_seq),
            "accounting_date": wire::date_json(&self.accounting_date),
            "description": Value::String(self.description),
            "source_event_id": wire::uuid_json(&self.source_event_id),
            "command_id": wire::uuid_json(&self.command_id),
            "reversal_of": match self.reversal_of { Some(x) => wire::uuid_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::posting::rows::BookJournalLine {
    fn into_json(self) -> Value {
        json!({
            "id": wire::uuid_json(&self.id),
            "journal_id": wire::uuid_json(&self.journal_id),
            "book_id": wire::uuid_json(&self.book_id),
            "ordinal": Value::from(self.ordinal as i64),
            "account_id": wire::uuid_json(&self.account_id),
            "account_number": Value::String(self.account_number),
            "accounting_date": wire::date_json(&self.accounting_date),
            "debit_amount": Value::String(self.debit_amount),
            "credit_amount": Value::String(self.credit_amount),
            "currency": Value::String(self.currency),
            "functional_debit": Value::String(self.functional_debit),
            "functional_credit": Value::String(self.functional_credit),
            "functional_currency": Value::String(self.functional_currency),
            "dimension_set_id": match self.dimension_set_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "tax_snapshot": match self.tax_snapshot { Some(x) => x, None => Value::Null },
            "source_event_id": wire::uuid_json(&self.source_event_id)
        })
    }
}

impl RowJson for crate::finance::projects::types::CostCenter {
    fn into_json(self) -> Value {
        json!({
            "cost_center_id": wire::uuid_json(&self.cost_center_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "manager_id": match self.manager_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::Project {
    fn into_json(self) -> Value {
        json!({
            "project_id": wire::uuid_json(&self.project_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": match self.book_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "customer_party_id": match self.customer_party_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "cost_center_id": match self.cost_center_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "dimension_set_id": match self.dimension_set_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "default_rate_profile_id": match self.default_rate_profile_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "currency": Value::String(self.currency),
            "start_date": match self.start_date { Some(x) => wire::date_json(&x), None => Value::Null },
            "end_date": match self.end_date { Some(x) => wire::date_json(&x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "privacy": Value::String(self.privacy.as_str().to_string()),
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::ProjectBudget {
    fn into_json(self) -> Value {
        json!({
            "budget_id": wire::uuid_json(&self.budget_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "project_id": wire::uuid_json(&self.project_id),
            "name": Value::String(self.name),
            "currency": Value::String(self.currency),
            "enforcement": Value::String(self.enforcement.as_str().to_string()),
            "period_start": wire::date_json(&self.period_start),
            "period_end": wire::date_json(&self.period_end),
            "limit_amount": wire::money_json(&self.limit_amount),
            "reserved": wire::money_json(&self.reserved),
            "committed": wire::money_json(&self.committed),
            "accrued": wire::money_json(&self.accrued),
            "invoiced": wire::money_json(&self.invoiced),
            "paid": wire::money_json(&self.paid),
            "released": wire::money_json(&self.released),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::ProjectBudgetEvent {
    fn into_json(self) -> Value {
        json!({
            "event_id": wire::uuid_json(&self.event_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "budget_id": wire::uuid_json(&self.budget_id),
            "seq": Value::from(self.seq),
            "kind": Value::String(self.kind.as_str().to_string()),
            "from_stage": match self.from_stage { Some(x) => Value::String(x.as_str().to_string()), None => Value::Null },
            "to_stage": Value::String(self.to_stage.as_str().to_string()),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "source_kind": Value::String(self.source_kind),
            "source_id": Value::String(self.source_id),
            "dedupe_key": Value::String(self.dedupe_key),
            "detail": match self.detail { Some(x) => x, None => Value::Null },
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::projects::types::Commitment {
    fn into_json(self) -> Value {
        json!({
            "commitment_id": wire::uuid_json(&self.commitment_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "project_id": wire::uuid_json(&self.project_id),
            "budget_id": match self.budget_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "party_id": match self.party_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "description": Value::String(self.description),
            "currency": Value::String(self.currency),
            "amount": wire::money_json(&self.amount),
            "committed_amount": wire::money_json(&self.committed_amount),
            "consumed_amount": wire::money_json(&self.consumed_amount),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "event_seq": Value::from(self.event_seq),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::TimeEntry {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "time_entry_id".to_string(),
            wire::uuid_json(&self.time_entry_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert("project_id".to_string(), wire::uuid_json(&self.project_id));
        o.insert(
            "cost_center_id".to_string(),
            match self.cost_center_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "worker_principal_id".to_string(),
            wire::uuid_json(&self.worker_principal_id),
        );
        o.insert("worker_kind".to_string(), Value::String(self.worker_kind));
        o.insert("rate_key".to_string(), Value::String(self.rate_key));
        o.insert("work_date".to_string(), wire::date_json(&self.work_date));
        o.insert(
            "hours".to_string(),
            Value::String(self.hours.normalize().to_string()),
        );
        o.insert(
            "classification".to_string(),
            Value::String(self.classification.as_str().to_string()),
        );
        o.insert(
            "lifecycle".to_string(),
            Value::String(self.lifecycle.as_str().to_string()),
        );
        o.insert(
            "rate_profile_id".to_string(),
            match self.rate_profile_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "rate_version_no".to_string(),
            match self.rate_version_no {
                Some(x) => Value::from(x as i64),
                None => Value::Null,
            },
        );
        o.insert(
            "unit_price".to_string(),
            match self.unit_price {
                Some(x) => wire::money_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "priced_amount".to_string(),
            match self.priced_amount {
                Some(x) => wire::money_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "priced_at".to_string(),
            match self.priced_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "priced_command_id".to_string(),
            match self.priced_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "billed_state".to_string(),
            Value::String(self.billed_state.as_str().to_string()),
        );
        o.insert(
            "billed_ref".to_string(),
            match self.billed_ref {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "billed_command_id".to_string(),
            match self.billed_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "memo".to_string(),
            match self.memo {
                Some(x) => Value::String(x),
                None => Value::Null,
            },
        );
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::projects::types::CostEntry {
    fn into_json(self) -> Value {
        json!({
            "cost_entry_id": wire::uuid_json(&self.cost_entry_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "project_id": wire::uuid_json(&self.project_id),
            "cost_center_id": match self.cost_center_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "supplier_party_id": match self.supplier_party_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "entry_date": wire::date_json(&self.entry_date),
            "description": Value::String(self.description),
            "currency": Value::String(self.currency),
            "amount": wire::money_json(&self.amount),
            "classification": Value::String(self.classification.as_str().to_string()),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "billed_state": Value::String(self.billed_state.as_str().to_string()),
            "billed_ref": match self.billed_ref { Some(x) => Value::String(x), None => Value::Null },
            "billed_command_id": match self.billed_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "dedupe_key": Value::String(self.dedupe_key),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::RateProfile {
    fn into_json(self) -> Value {
        json!({
            "rate_profile_id": wire::uuid_json(&self.rate_profile_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "name": Value::String(self.name),
            "currency": Value::String(self.currency),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::RateVersion {
    fn into_json(self) -> Value {
        json!({
            "rate_version_id": wire::uuid_json(&self.rate_version_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "rate_profile_id": wire::uuid_json(&self.rate_profile_id),
            "version_no": Value::from(self.version_no as i64),
            "effective_from": wire::date_json(&self.effective_from),
            "effective_to": match self.effective_to { Some(x) => wire::date_json(&x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "approved_command_id": match self.approved_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "approved_by_id": match self.approved_by_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "approved_at": match self.approved_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::Milestone {
    fn into_json(self) -> Value {
        json!({
            "milestone_id": wire::uuid_json(&self.milestone_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "project_id": wire::uuid_json(&self.project_id),
            "seq": Value::from(self.seq as i64),
            "name": Value::String(self.name),
            "due_date": match self.due_date { Some(x) => wire::date_json(&x), None => Value::Null },
            "amount": match self.amount { Some(x) => wire::money_json(&x), None => Value::Null },
            "currency": match self.currency { Some(x) => Value::String(x), None => Value::Null },
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "reached_command_id": match self.reached_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reached_at": match self.reached_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::RecurTemplate {
    fn into_json(self) -> Value {
        let mut o = Map::new();
        o.insert(
            "template_id".to_string(),
            wire::uuid_json(&self.template_id),
        );
        o.insert("entity_id".to_string(), wire::uuid_json(&self.entity_id));
        o.insert("book_id".to_string(), wire::uuid_json(&self.book_id));
        o.insert(
            "project_id".to_string(),
            match self.project_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert("party_id".to_string(), wire::uuid_json(&self.party_id));
        o.insert("code".to_string(), Value::String(self.code));
        o.insert(
            "document_kind".to_string(),
            Value::String(self.document_kind.as_str().to_string()),
        );
        o.insert(
            "generation_mode".to_string(),
            Value::String(self.generation_mode.as_str().to_string()),
        );
        o.insert("currency".to_string(), Value::String(self.currency));
        o.insert(
            "frequency".to_string(),
            Value::String(self.frequency.as_str().to_string()),
        );
        o.insert("start_date".to_string(), wire::date_json(&self.start_date));
        o.insert(
            "end_date".to_string(),
            match self.end_date {
                Some(x) => wire::date_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "cycles_total".to_string(),
            match self.cycles_total {
                Some(x) => Value::from(x as i64),
                None => Value::Null,
            },
        );
        o.insert(
            "renewal".to_string(),
            Value::String(self.renewal.as_str().to_string()),
        );
        o.insert(
            "renewal_cycles".to_string(),
            match self.renewal_cycles {
                Some(x) => Value::from(x as i64),
                None => Value::Null,
            },
        );
        o.insert(
            "max_renewals".to_string(),
            match self.max_renewals {
                Some(x) => Value::from(x as i64),
                None => Value::Null,
            },
        );
        o.insert(
            "renewals_used".to_string(),
            Value::from(self.renewals_used as i64),
        );
        o.insert(
            "cancel_effective".to_string(),
            match self.cancel_effective {
                Some(x) => Value::String(x.as_str().to_string()),
                None => Value::Null,
            },
        );
        o.insert(
            "cancelled_command_id".to_string(),
            match self.cancelled_command_id {
                Some(x) => wire::uuid_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "cancelled_at".to_string(),
            match self.cancelled_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "next_period_start".to_string(),
            wire::date_json(&self.next_period_start),
        );
        o.insert(
            "generated_count".to_string(),
            Value::from(self.generated_count as i64),
        );
        o.insert(
            "lifecycle".to_string(),
            Value::String(self.lifecycle.as_str().to_string()),
        );
        o.insert("event_seq".to_string(), Value::from(self.event_seq));
        o.insert(
            "created_command_id".to_string(),
            wire::uuid_json(&self.created_command_id),
        );
        o.insert(
            "created_at".to_string(),
            match self.created_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert(
            "updated_at".to_string(),
            match self.updated_at {
                Some(x) => wire::dt_json(&x),
                None => Value::Null,
            },
        );
        o.insert("row_version".to_string(), Value::from(self.row_version));
        Value::Object(o)
    }
}

impl RowJson for crate::finance::projects::types::RecurOccurrence {
    fn into_json(self) -> Value {
        json!({
            "occurrence_id": wire::uuid_json(&self.occurrence_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "template_id": wire::uuid_json(&self.template_id),
            "occurrence_key": Value::String(self.occurrence_key),
            "period_start": wire::date_json(&self.period_start),
            "period_end": wire::date_json(&self.period_end),
            "occurrence_index": Value::from(self.occurrence_index as i64),
            "template_version_no": match self.template_version_no { Some(x) => Value::from(x as i64), None => Value::Null },
            "state": Value::String(self.state.as_str().to_string()),
            "draft_header_id": match self.draft_header_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "expected_amount": match self.expected_amount { Some(x) => wire::money_json(&x), None => Value::Null },
            "currency": match self.currency { Some(x) => Value::String(x), None => Value::Null },
            "job_id": match self.job_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "failure_reason": match self.failure_reason { Some(x) => Value::String(x), None => Value::Null },
            "generated_command_id": match self.generated_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "generated_at": match self.generated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "updated_at": match self.updated_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::WipPolicy {
    fn into_json(self) -> Value {
        json!({
            "policy_id": wire::uuid_json(&self.policy_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "version_no": Value::from(self.version_no as i64),
            "method": Value::String(self.method.as_str().to_string()),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::WipEvaluation {
    fn into_json(self) -> Value {
        json!({
            "evaluation_id": wire::uuid_json(&self.evaluation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "policy_id": wire::uuid_json(&self.policy_id),
            "policy_version_no": Value::from(self.policy_version_no as i64),
            "project_id": wire::uuid_json(&self.project_id),
            "kind": Value::String(self.kind.as_str().to_string()),
            "as_of": wire::date_json(&self.as_of),
            "currency": Value::String(self.currency),
            "cost_total": wire::money_json(&self.cost_total),
            "billed_total": wire::money_json(&self.billed_total),
            "wip_amount": wire::money_json(&self.wip_amount),
            "recognizes_evaluation_id": match self.recognizes_evaluation_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::projects::types::AllocationDriver {
    fn into_json(self) -> Value {
        json!({
            "driver_id": wire::uuid_json(&self.driver_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "code": Value::String(self.code),
            "name": Value::String(self.name),
            "kind": Value::String(self.kind.as_str().to_string()),
            "spec": self.spec,
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::projects::types::Allocation {
    fn into_json(self) -> Value {
        json!({
            "allocation_id": wire::uuid_json(&self.allocation_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "driver_id": wire::uuid_json(&self.driver_id),
            "driver_version": Value::from(self.driver_version),
            "pool_amount": wire::money_json(&self.pool_amount),
            "currency": Value::String(self.currency),
            "source_ref": Value::String(self.source_ref),
            "as_of": wire::date_json(&self.as_of),
            "created_command_id": wire::uuid_json(&self.created_command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::receivables::types::DocumentConversion {
    fn into_json(self) -> Value {
        json!({
            "conversion_id": wire::uuid_json(&self.conversion_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "quote_header_id": wire::uuid_json(&self.quote_header_id),
            "invoice_header_id": wire::uuid_json(&self.invoice_header_id),
            "command_id": wire::uuid_json(&self.command_id),
            "created_at": match self.created_at { Some(x) => wire::dt_json(&x), None => Value::Null }
        })
    }
}

impl RowJson for crate::finance::receivables::rows::ScheduleRow {
    fn into_json(self) -> Value {
        json!({
            "schedule_id": wire::uuid_json(&self.schedule_id),
            "due_date": wire::date_json(&self.due_date),
            "amount": wire::money_json(&self.amount),
            "early_discount_percent": match self.early_discount_percent { Some(x) => wire::money_json(&x), None => Value::Null },
            "early_discount_before": match self.early_discount_before { Some(x) => wire::date_json(&x), None => Value::Null },
            "state": Value::String(self.state)
        })
    }
}

impl RowJson for crate::finance::reconciliation::service::types::SessionRow {
    fn into_json(self) -> Value {
        json!({
            "session_id": wire::uuid_json(&self.session_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "bank_account_id": wire::uuid_json(&self.bank_account_id),
            "book_id": wire::uuid_json(&self.book_id),
            "window_start": wire::naive_date_json(&self.window_start),
            "window_end": wire::naive_date_json(&self.window_end),
            "opening_balance": wire::money_json(&self.opening_balance),
            "closing_balance": wire::money_json(&self.closing_balance),
            "currency": Value::String(self.currency),
            "statement_reference": match self.statement_reference { Some(x) => Value::String(x), None => Value::Null },
            "status": Value::String(self.status.as_str().to_string()),
            "lines_total": Value::from(self.lines_total),
            "lines_resolved": Value::from(self.lines_resolved),
            "checkpoint": self.checkpoint,
            "checkpoint_seq": Value::from(self.checkpoint_seq),
            "conclusion": match self.conclusion { Some(x) => x, None => Value::Null },
            "opened_command_id": wire::uuid_json(&self.opened_command_id),
            "closed_at": match self.closed_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "staled_line_id": match self.staled_line_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::reconciliation::service::types::SessionLineRow {
    fn into_json(self) -> Value {
        json!({
            "session_id": wire::uuid_json(&self.session_id),
            "bank_line_id": wire::uuid_json(&self.bank_line_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "amount": wire::money_json(&self.amount),
            "direction": Value::String(self.direction),
            "currency": Value::String(self.currency),
            "booking_date": wire::naive_date_json(&self.booking_date),
            "resolution": Value::String(self.resolution.as_str().to_string()),
            "match_id": match self.match_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "adjustment_id": match self.adjustment_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "work_item_id": match self.work_item_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::reconciliation::service::types::BankLineRow {
    fn into_json(self) -> Value {
        json!({
            "bank_line_id": wire::uuid_json(&self.bank_line_id),
            "import_id": wire::uuid_json(&self.import_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "bank_account_id": wire::uuid_json(&self.bank_account_id),
            "source_row_key": Value::String(self.source_row_key),
            "provider_ref": match self.provider_ref { Some(x) => Value::String(x), None => Value::Null },
            "booking_date": wire::naive_date_json(&self.booking_date),
            "value_date": match self.value_date { Some(x) => wire::naive_date_json(&x), None => Value::Null },
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "direction": Value::String(self.direction),
            "description": match self.description { Some(x) => Value::String(x), None => Value::Null },
            "reference": match self.reference { Some(x) => Value::String(x), None => Value::Null },
            "payee": match self.payee { Some(x) => Value::String(x), None => Value::Null },
            "ambiguous": Value::Bool(self.ambiguous),
            "recon_status": Value::String(self.recon_status),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::reconciliation::service::types::MatchRow {
    fn into_json(self) -> Value {
        json!({
            "match_id": wire::uuid_json(&self.match_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "session_id": wire::uuid_json(&self.session_id),
            "candidate_id": Value::String(self.candidate_id),
            "rule": Value::String(self.rule),
            "policy_id": Value::String(self.policy_id),
            "policy_version": Value::String(self.policy_version),
            "policy": self.policy,
            "allocations": self.allocations,
            "difference": wire::money_json(&self.difference),
            "state": Value::String(self.state.as_str().to_string()),
            "produced": match self.produced { Some(x) => x, None => Value::Null },
            "linked_payment_id": match self.linked_payment_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "committed_command_id": match self.committed_command_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "reversed_at": match self.reversed_at { Some(x) => wire::dt_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::reconciliation::service::types::AdjustmentRow {
    fn into_json(self) -> Value {
        json!({
            "adjustment_id": wire::uuid_json(&self.adjustment_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "session_id": wire::uuid_json(&self.session_id),
            "bank_line_id": wire::uuid_json(&self.bank_line_id),
            "book_id": wire::uuid_json(&self.book_id),
            "classification": Value::String(self.classification),
            "counterpart_account_id": wire::uuid_json(&self.counterpart_account_id),
            "counterpart_account_number": Value::String(self.counterpart_account_number),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "direction": Value::String(self.direction),
            "accounting_date": wire::naive_date_json(&self.accounting_date),
            "reason": Value::String(self.reason),
            "evidence_id": match self.evidence_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "approval_id": match self.approval_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "journal_id": match self.journal_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "journal_number": match self.journal_number { Some(x) => Value::String(x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::revenue::types::ContractRow {
    fn into_json(self) -> Value {
        json!({
            "contract_id": wire::uuid_json(&self.contract_id),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "code": Value::String(self.code),
            "party_id": match self.party_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "currency": Value::String(self.currency),
            "lifecycle": Value::String(self.lifecycle.as_str().to_string()),
            "current_version_no": Value::from(self.current_version_no),
            "billed_total": wire::money_json(&self.billed_total),
            "recognized_total": wire::money_json(&self.recognized_total),
            "event_seq": Value::from(self.event_seq),
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::revenue::types::VersionRow {
    fn into_json(self) -> Value {
        json!({
            "contract_version_id": wire::uuid_json(&self.contract_version_id),
            "contract_id": wire::uuid_json(&self.contract_id),
            "version_no": Value::from(self.version_no),
            "modification_kind": Value::String(self.modification_kind.as_str().to_string()),
            "recognition_profile": Value::String(self.recognition_profile),
            "transaction_price": wire::money_json(&self.transaction_price),
            "service_start": wire::naive_date_json(&self.service_start),
            "service_end": wire::naive_date_json(&self.service_end),
            "effective_date": wire::naive_date_json(&self.effective_date),
            "deferral_account_number": Value::String(self.deferral_account_number),
            "revenue_account_number": Value::String(self.revenue_account_number),
            "billing_account_number": Value::String(self.billing_account_number),
            "source_refs": self.source_refs,
            "status": Value::String(self.status.as_str().to_string()),
            "supersedes_version_id": match self.supersedes_version_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "row_version": Value::from(self.row_version)
        })
    }
}

impl RowJson for crate::finance::settlements::types::PaymentSourceEvent {
    fn into_json(self) -> Value {
        json!({
            "entity_id": wire::uuid_json(&self.entity_id),
            "provider": Value::String(self.provider),
            "source_event_id": Value::String(self.source_event_id),
            "material_digest": Value::String(self.material_digest),
            "payment_id": wire::uuid_json(&self.payment_id),
            "claimed_command_id": wire::uuid_json(&self.claimed_command_id),
            "created_at": wire::dt_json(&self.created_at)
        })
    }
}

impl RowJson for crate::finance::treasury::types::AssumptionRow {
    fn into_json(self) -> Value {
        json!({
            "assumption_id": wire::uuid_json(&self.assumption_id),
            "revision": Value::from(self.revision as i64),
            "entity_id": wire::uuid_json(&self.entity_id),
            "book_id": wire::uuid_json(&self.book_id),
            "kind": Value::String(self.kind),
            "amount": wire::money_json(&self.amount),
            "currency": Value::String(self.currency),
            "expected_date": Value::String(self.expected_date),
            "source_label": Value::String(self.source_label),
            "source_as_of": Value::String(self.source_as_of),
            "party_id": match self.party_id { Some(x) => wire::uuid_json(&x), None => Value::Null },
            "note": match self.note { Some(x) => Value::String(x), None => Value::Null },
            "status": Value::String(self.status),
            "created_by": Value::String(self.created_by),
            "created_at": wire::dt_json(&self.created_at)
        })
    }
}

impl RowJson for crate::finance::copilot::sme::types::ToolOutcome {
    fn into_json(self) -> Value {
        use crate::finance::copilot::sme::types::ToolOutcome as T;
        match self {
            T::Answer(a) => json!({"kind": "answer", "answer": RowJson::into_json(a)}),
            T::Preview(p) => json!({"kind": "preview", "preview": RowJson::into_json(p)}),
            T::Unavailable { reference, reason } => json!({
                "kind": "unavailable", "reference": reference, "unavailable_reason": reason }),
        }
    }
}
impl RowJson for crate::tax::types::TaxCode {
    fn into_json(self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}
impl RowJson for crate::finance::copilot::sme::types::PreviewArtifact {
    fn into_json(self) -> Value {
        json!({
            "tool": self.tool,
            "preview_id": self.preview_id.to_string(),
            "status": self.status,
            "bound_digest": self.bound_digest,
            "deduplicated": self.deduplicated,
            "policy_decision_id": self.policy_decision_id.map(|u| u.to_string()),
            "policy_revision": self.policy_revision,
            "policy_outcome": self.policy_outcome,
            "plan": self.plan,
            "expires_at": self.expires_at,
            "evidence_id": self.evidence_id.map(|u| u.to_string()),
            "intent": self.intent,
        })
    }
}
impl RowJson for crate::finance::jobs::types::FinalizeKind {
    fn into_json(self) -> Value {
        use crate::finance::jobs::types::FinalizeKind as T;
        Value::String(
            match self {
                T::Succeeded => "SUCCEEDED",
                T::RetryScheduled => "RETRY_SCHEDULED",
                T::DeadLettered => "DEAD_LETTERED",
                T::Cancelled => "CANCELLED",
                T::Parked => "PARKED",
            }
            .to_string(),
        )
    }
}
