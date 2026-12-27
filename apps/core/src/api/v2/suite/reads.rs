//! List, search and detail reads the app needs and the generated surface lacks
//! (usable-core task 2). Every read:
//! * resolves the caller's scope through `wire::read_tx` (repeatable-read,
//!   read-only, binding-verified) and filters by the resolved entity;
//! * checks a capability (any-of) before touching data;
//! * pages with a keyset cursor that really advances (several generated list
//!   reads only echo the caller's cursor);
//! * returns money as text (every NUMERIC is cast `::text`), never a JSON
//!   number, and never selects secrets (`secret_ref`, statement `content`).
//!
//! Rows are produced by Postgres (`to_jsonb`) so the response keys are the SQL
//! column aliases written below.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement, Value as DbValue};
use serde_json::{json, Map, Value};

use crate::api::v2::wire::{self, ApiErr, ReadCtx};
use crate::finance::authorization::capability as cap;
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::inventory::{turnaround, turnaround_data};
use crate::AppState;

pub static READS: &[(&str, &str, &str)] = &[
    (
        "commercial",
        "search_parties",
        "/api/v2/finance/reads/commercial/search_parties",
    ),
    (
        "commercial",
        "get_party",
        "/api/v2/finance/reads/commercial/get_party",
    ),
    (
        "commercial",
        "preview_party_import",
        "/api/v2/finance/reads/commercial/preview_party_import",
    ),
    (
        "commercial",
        "find_party_duplicates",
        "/api/v2/finance/reads/commercial/find_party_duplicates",
    ),
    (
        "commercial",
        "list_beneficiaries",
        "/api/v2/finance/reads/commercial/list_beneficiaries",
    ),
    (
        "commercial",
        "list_payment_terms",
        "/api/v2/finance/reads/commercial/list_payment_terms",
    ),
    (
        "commercial",
        "list_headers",
        "/api/v2/finance/reads/commercial/list_headers",
    ),
    (
        "commercial",
        "preview_totals",
        "/api/v2/finance/reads/commercial/preview_totals",
    ),
    (
        "commercial",
        "list_catalog_items",
        "/api/v2/finance/reads/commercial/list_catalog_items",
    ),
    (
        "banking",
        "list_accounts",
        "/api/v2/finance/reads/banking/list_accounts",
    ),
    (
        "banking",
        "get_account",
        "/api/v2/finance/reads/banking/get_account",
    ),
    (
        "banking",
        "list_staged_rows",
        "/api/v2/finance/reads/banking/list_staged_rows",
    ),
    (
        "expenses",
        "list_claims",
        "/api/v2/finance/reads/expenses/list_claims",
    ),
    (
        "inventory",
        "list_items",
        "/api/v2/finance/reads/inventory/list_items",
    ),
    (
        "inventory",
        "list_warehouses",
        "/api/v2/finance/reads/inventory/list_warehouses",
    ),
    (
        "inventory",
        "list_locations",
        "/api/v2/finance/reads/inventory/list_locations",
    ),
    (
        "inventory",
        "stock_defaults",
        "/api/v2/finance/reads/inventory/stock_defaults",
    ),
    (
        "procurement",
        "list_pos",
        "/api/v2/finance/reads/procurement/list_pos",
    ),
    (
        "procurement",
        "list_po_lines",
        "/api/v2/finance/reads/procurement/list_po_lines",
    ),
    (
        "procurement",
        "list_receipts",
        "/api/v2/finance/reads/procurement/list_receipts",
    ),
    (
        "procurement",
        "list_receipt_lines",
        "/api/v2/finance/reads/procurement/list_receipt_lines",
    ),
    (
        "procurement",
        "list_matches",
        "/api/v2/finance/reads/procurement/list_matches",
    ),
    (
        "procurement",
        "list_match_lines",
        "/api/v2/finance/reads/procurement/list_match_lines",
    ),
    (
        "procurement",
        "match_policy",
        "/api/v2/finance/reads/procurement/match_policy",
    ),
    (
        "sales",
        "list_orders",
        "/api/v2/finance/reads/sales/list_orders",
    ),
    (
        "sales",
        "get_order",
        "/api/v2/finance/reads/sales/get_order",
    ),
    (
        "sales",
        "list_deliveries",
        "/api/v2/finance/reads/sales/list_deliveries",
    ),
    (
        "sales",
        "get_delivery",
        "/api/v2/finance/reads/sales/get_delivery",
    ),
    (
        "sales",
        "invoice_fulfilment",
        "/api/v2/finance/reads/sales/invoice_fulfilment",
    ),
    (
        "inventory",
        "reorder_suggestions",
        "/api/v2/finance/reads/inventory/reorder_suggestions",
    ),
    (
        "inventory",
        "turnaround",
        "/api/v2/finance/reads/inventory/turnaround",
    ),
    (
        "inventory",
        "stock_aging",
        "/api/v2/finance/reads/inventory/stock_aging",
    ),
    (
        "sales",
        "order_cycle",
        "/api/v2/finance/reads/sales/order_cycle",
    ),
    (
        "procurement",
        "po_cycle",
        "/api/v2/finance/reads/procurement/po_cycle",
    ),
    (
        "projects",
        "list_projects",
        "/api/v2/finance/reads/projects/list_projects",
    ),
    (
        "projects",
        "list_recurring_templates",
        "/api/v2/finance/reads/projects/list_recurring_templates",
    ),
    (
        "projects",
        "list_recurring_occurrences",
        "/api/v2/finance/reads/projects/list_recurring_occurrences",
    ),
    (
        "core",
        "search_accounts",
        "/api/v2/finance/reads/core/search_accounts",
    ),
    (
        "banking",
        "account_summaries",
        "/api/v2/finance/reads/banking/account_summaries",
    ),
    (
        "banking",
        "review_queue",
        "/api/v2/finance/reads/banking/review_queue",
    ),
    (
        "banking",
        "list_rules",
        "/api/v2/finance/reads/banking/list_rules",
    ),
    (
        "banking",
        "preview_rules",
        "/api/v2/finance/reads/banking/preview_rules",
    ),
    (
        "payments",
        "run_candidates",
        "/api/v2/finance/reads/payments/run_candidates",
    ),
    (
        "payments",
        "list_runs",
        "/api/v2/finance/reads/payments/list_runs",
    ),
    (
        "payments",
        "get_run",
        "/api/v2/finance/reads/payments/get_run",
    ),
    (
        "payments",
        "preview_vendor_advance",
        "/api/v2/finance/reads/payments/preview_vendor_advance",
    ),
    (
        "commercial",
        "issued_input_credit",
        "/api/v2/finance/reads/commercial/issued_input_credit",
    ),
    (
        "payments",
        "list_waiting",
        "/api/v2/finance/reads/payments/list_waiting",
    ),
    (
        "commercial",
        "list_with_status",
        "/api/v2/finance/reads/commercial/list_with_status",
    ),
    (
        "commercial",
        "status_totals",
        "/api/v2/finance/reads/commercial/status_totals",
    ),
    (
        "reporting",
        "cash_flow",
        "/api/v2/finance/reads/reporting/cash_flow",
    ),
    (
        "reporting",
        "list_budgets",
        "/api/v2/finance/reads/reporting/list_budgets",
    ),
    (
        "reporting",
        "get_budget",
        "/api/v2/finance/reads/reporting/get_budget",
    ),
    (
        "reporting",
        "budget_vs_actual",
        "/api/v2/finance/reads/reporting/budget_vs_actual",
    ),
    (
        "reporting",
        "budget_prefill",
        "/api/v2/finance/reads/reporting/budget_prefill",
    ),
    (
        "reporting",
        "list_cash_classes",
        "/api/v2/finance/reads/reporting/list_cash_classes",
    ),
    (
        "reporting",
        "cash_flow_monthly",
        "/api/v2/finance/reads/reporting/cash_flow_monthly",
    ),
    (
        "reporting",
        "income_statement_monthly",
        "/api/v2/finance/reads/reporting/income_statement_monthly",
    ),
    (
        "settlements",
        "list_payments",
        "/api/v2/finance/reads/settlements/list_payments",
    ),
    (
        "core",
        "search_records",
        "/api/v2/finance/reads/core/search_records",
    ),
];

/// One read's SQL and the output columns it is ordered by. Kept as named
/// constants so the database test can run every query against the real schema.
pub struct ReadSql {
    pub name: &'static str,
    pub sql: &'static str,
    pub order: &'static str,
}

pub const Q_SEARCH_PARTIES: ReadSql = ReadSql {
    name: "search_parties",
    sql: r#"
SELECT p.party_id::text AS party_id,
       p.display_name,
       p.party_kind,
       p.status,
       p.external_ref,
       p.row_version,
       lower(p.display_name) AS sort_key,
       COALESCE((SELECT array_agg(pr.role ORDER BY pr.role)
                 FROM party_roles pr
                 WHERE pr.party_id = p.party_id AND pr.closed_at IS NULL), '{}') AS roles,
       (SELECT c.channel_value FROM party_contact_channels c
         WHERE c.party_id = p.party_id AND c.channel = 'EMAIL'
         ORDER BY c.is_primary DESC, c.created_at DESC, c.contact_channel_id LIMIT 1) AS email,
       (SELECT c.channel_value FROM party_contact_channels c
         WHERE c.party_id = p.party_id AND c.channel = 'PHONE'
         ORDER BY c.is_primary DESC, c.created_at DESC, c.contact_channel_id LIMIT 1) AS phone,
       (SELECT t.identity_value FROM party_tax_identities t
         WHERE t.party_id = p.party_id
         ORDER BY t.jurisdiction, t.identity_type LIMIT 1) AS tax_id,
       -- What the party owes (receivable) and is owed (payable), per currency,
       -- including records merged into it. A merged-away party shows none.
       COALESCE((SELECT jsonb_agg(jsonb_build_object(
                     'currency', x.currency,
                     'receivable', x.receivable::text,
                     'payable', x.payable::text) ORDER BY x.currency)
                   FROM (SELECT o.currency,
                                SUM(o.receivable)::numeric(38,4) AS receivable,
                                SUM(o.payable)::numeric(38,4) AS payable
                           FROM (SELECT a.currency, a.open_amount AS receivable, 0 AS payable
                                   FROM ar_open_items a
                                  WHERE a.entity_id = p.entity_id AND a.lifecycle = 'OPEN'
                                    AND a.party_id IN (SELECT party_family(p.party_id))
                                 UNION ALL
                                 SELECT b.currency, 0, b.open_amount
                                   FROM ap_open_items b
                                  WHERE b.entity_id = p.entity_id AND b.lifecycle = 'OPEN'
                                    AND b.party_id IN (SELECT party_family(p.party_id))) o
                          WHERE NOT EXISTS (SELECT 1 FROM party_aliases al
                                             WHERE al.alias_party_id = p.party_id)
                          GROUP BY o.currency) x), '[]'::jsonb) AS balances
FROM parties p
WHERE p.entity_id = $1::uuid
  AND ($2::text IS NULL OR p.status = $2::text)
  AND ($3::text IS NULL OR EXISTS (
        SELECT 1 FROM party_roles pr
         WHERE pr.party_id = p.party_id AND pr.role = $3::text AND pr.closed_at IS NULL))
  AND ($4::text IS NULL
       OR p.display_name ILIKE $4::text
       OR p.external_ref ILIKE $4::text
       OR EXISTS (SELECT 1 FROM party_tax_identities t
                   WHERE t.party_id = p.party_id AND t.identity_value ILIKE $4::text))
  AND ($5::text IS NULL
       OR (lower(p.display_name), p.party_id::text) > ($5::text, $6::text))
ORDER BY lower(p.display_name), p.party_id::text
LIMIT $7
"#,
    order: "sort_key, party_id",
};
pub const Q_GET_PARTY: ReadSql = ReadSql {
    name: "get_party",
    sql: r#"
SELECT p.party_id::text AS party_id,
       p.display_name, p.party_kind, p.status, p.external_ref, p.notes,
       p.row_version, p.created_at, p.updated_at,
       p.default_payment_terms_id::text AS default_payment_terms_id,
       p.credit_limit::text AS credit_limit, p.default_currency, p.tax_treatment,
       (SELECT jsonb_build_object(
                   'payment_terms_id', t.payment_terms_id, 'code', t.code,
                   'label', t.label, 'due_days', t.due_days)
          FROM payment_terms t
         WHERE t.payment_terms_id = p.default_payment_terms_id) AS default_payment_terms,
       (SELECT jsonb_build_object('party_id', al.target_party_id, 'display_name', tp.display_name)
          FROM party_aliases al JOIN parties tp ON tp.party_id = al.target_party_id
         WHERE al.alias_party_id = p.party_id) AS merged_into,
       COALESCE((SELECT jsonb_agg(jsonb_build_object(
                   'party_id', al.alias_party_id, 'display_name', sp.display_name,
                   'merged_at', al.merged_at) ORDER BY al.merged_at, al.alias_party_id)
                 FROM party_aliases al JOIN parties sp ON sp.party_id = al.alias_party_id
                WHERE al.target_party_id = p.party_id), '[]'::jsonb) AS merged_from,
       COALESCE((SELECT array_agg(pr.role ORDER BY pr.role)
                 FROM party_roles pr
                 WHERE pr.party_id = p.party_id AND pr.closed_at IS NULL), '{}') AS roles,
       COALESCE((SELECT jsonb_agg(jsonb_build_object(
                   'address_id', a.address_id, 'address_kind', a.address_kind,
                   'line1', a.line1, 'line2', a.line2, 'city', a.city,
                   'region', a.region, 'postal_code', a.postal_code,
                   'country_code', a.country_code, 'is_primary', a.is_primary,
                   'created_at', a.created_at)
                 ORDER BY a.created_at DESC, a.address_id)
                 FROM party_addresses a WHERE a.party_id = p.party_id), '[]'::jsonb) AS addresses,
       COALESCE((SELECT jsonb_agg(jsonb_build_object(
                   'channel_id', c.contact_channel_id, 'channel', c.channel,
                   'channel_value', c.channel_value, 'is_primary', c.is_primary,
                   'verified', c.verified, 'created_at', c.created_at)
                 ORDER BY c.created_at DESC, c.contact_channel_id)
                 FROM party_contact_channels c WHERE c.party_id = p.party_id), '[]'::jsonb) AS channels,
       COALESCE((SELECT jsonb_agg(jsonb_build_object(
                   'tax_identity_id', t.tax_identity_id,
                   'jurisdiction', t.jurisdiction, 'identity_type', t.identity_type,
                   'identity_value', t.identity_value,
                   'valid_from', t.valid_from::text, 'valid_to', t.valid_to::text)
                 ORDER BY t.jurisdiction, t.identity_type)
                 FROM party_tax_identities t WHERE t.party_id = p.party_id), '[]'::jsonb) AS tax_identities
FROM parties p
WHERE p.entity_id = $1::uuid AND p.party_id = $2::uuid
"#,
    order: "party_id",
};
pub const Q_LIST_BENEFICIARIES: ReadSql = ReadSql {
    name: "list_beneficiaries",
    sql: r#"
SELECT d.beneficiary_id::text AS beneficiary_id, d.party_id::text AS party_id, d.label,
       d.currency, d.account_display, d.status, d.current_revision, d.row_version,
       d.created_at, d.updated_at,
       -- Whether a bank file can pay it (`vault::problem_of`).
       EXISTS (SELECT 1 FROM bank_detail_secrets s
                WHERE s.secret_ref = d.secret_ref AND s.entity_id = d.entity_id
                  AND s.retired_at IS NULL
                  AND s.account_display = d.account_display) AS details_stored
FROM beneficiary_details d
WHERE d.entity_id = $1::uuid AND d.party_id = $2::uuid
  AND ($3::text IS NULL OR d.status = $3::text)
"#,
    order: "label, beneficiary_id",
};
pub const Q_LIST_PAYMENT_TERMS: ReadSql = ReadSql {
    name: "list_payment_terms",
    sql: r#"
SELECT payment_terms_id::text AS payment_terms_id, code, label, due_days,
       discount_percent::text AS discount_percent, discount_days, row_version
FROM payment_terms
WHERE entity_id = $1::uuid
"#,
    order: "code",
};
pub const Q_LIST_HEADERS: ReadSql = ReadSql {
    name: "list_headers",
    sql: r#"
SELECT h.header_id::text AS header_id,
       h.document_kind, h.status, h.document_number, h.temporary_ref,
       h.party_id::text AS party_id, p.display_name AS party_name,
       h.currency, h.issue_date::text AS issue_date, h.due_date::text AS due_date,
       h.accounting_date::text AS accounting_date,
       h.net_total::text AS net_total, h.tax_total::text AS tax_total,
       h.gross_total::text AS gross_total,
       (SELECT COALESCE(SUM(l.gross_amount), 0)::text
          FROM commercial_lines_v2 l WHERE l.header_id = h.header_id) AS lines_gross_total,
       h.memo, h.original_header_id::text AS original_header_id,
       (SELECT o.template_id::text FROM proj_recur_occurrences o
         WHERE o.draft_header_id = h.header_id LIMIT 1) AS recurring_template_id,
       h.row_version, h.created_at
FROM commercial_headers_v2 h
LEFT JOIN parties p ON p.party_id = h.party_id
WHERE h.entity_id = $1::uuid
  AND ($2::text IS NULL OR h.document_kind = $2::text)
  AND ($3::text IS NULL OR h.status = $3::text)
  AND ($4::text IS NULL OR h.party_id IN (SELECT party_family($4::uuid)))
  AND ($5::text IS NULL OR COALESCE(h.issue_date, h.created_at::date) >= $5::date)
  AND ($6::text IS NULL OR COALESCE(h.issue_date, h.created_at::date) <= $6::date)
  AND ($7::text IS NULL
       OR h.document_number ILIKE $7::text
       OR h.temporary_ref ILIKE $7::text
       OR p.display_name ILIKE $7::text)
  AND ($8::text IS NULL
       OR (h.created_at, h.header_id) < ($8::timestamptz, $9::uuid))
ORDER BY h.created_at DESC, h.header_id DESC
LIMIT $10
"#,
    order: "created_at DESC, header_id DESC",
};
pub const Q_LIST_CATALOG_ITEMS: ReadSql = ReadSql {
    name: "list_catalog_items",
    sql: concat!(
        r#"
SELECT c.catalog_item_id::text AS catalog_item_id, c.sku, c.label, c.description,
       c.item_kind, c.uom_code, c.status, c.row_version,
       c.hsn_sac, c.tax_category, c.inv_item_id::text AS inv_item_id,
       (SELECT i.name FROM inv_items i WHERE i.item_id = c.inv_item_id) AS stock_name,
       COALESCE((SELECT jsonb_agg(jsonb_build_object(
                   'currency', x.currency, 'unit_price', x.unit_price::text)
                 ORDER BY x.currency)
                 FROM (SELECT DISTINCT ON (p.currency) p.currency, p.unit_price
                         FROM prices p
                        WHERE p.catalog_item_id = c.catalog_item_id AND p.price_list = 'BASE'
                          AND p.valid_from <= "#,
        crate::finance::clock::today_sql!("$1::uuid"),
        r#"
                          AND (p.valid_to IS NULL OR p.valid_to >= "#,
        crate::finance::clock::today_sql!("$1::uuid"),
        r#")
                        ORDER BY p.currency, p.valid_from DESC) x), '[]'::jsonb) AS prices
FROM catalog_items c
WHERE c.entity_id = $1::uuid
  AND ($2::text IS NULL OR c.status = $2::text)
  AND ($3::text IS NULL OR c.item_kind = $3::text)
  AND ($4::text IS NULL OR c.sku ILIKE $4::text OR c.label ILIKE $4::text)
  AND ($5::text IS NULL OR (c.sku, c.catalog_item_id::text) > ($5::text, $6::text))
ORDER BY c.sku, c.catalog_item_id::text
LIMIT $7
"#
    ),
    order: "sku, catalog_item_id",
};
pub const Q_LIST_STAGED_ROWS: ReadSql = ReadSql {
    name: "list_staged_rows",
    sql: r#"
SELECT row_index, status, booking_date::text AS booking_date, value_date::text AS value_date,
       amount::text AS amount, currency::text AS currency, direction, description,
       reference, payee, parse_error
FROM bank_import_rows
WHERE entity_id = $1::uuid AND import_id = $2::uuid
  AND ($3::text IS NULL OR status = $3::text)
  AND ($4::bigint IS NULL OR row_index > $4::bigint)
ORDER BY row_index
LIMIT $5
"#,
    order: "row_index",
};
pub const Q_LIST_CLAIMS: ReadSql = ReadSql {
    name: "list_claims",
    sql: r#"
SELECT c.claim_id::text AS claim_id, c.employee_party_id::text AS employee_party_id,
       p.display_name AS employee_name, c.claim_reference,
       c.report_date::text AS report_date, c.currency, c.lifecycle, c.duplicate_state,
       c.personal_total::text AS personal_total, c.card_total::text AS card_total,
       c.mileage_total::text AS mileage_total, c.line_count,
       c.approval_id::text AS approval_id,
       c.planned_accounting_date::text AS planned_accounting_date,
       c.employee_header_id::text AS employee_header_id,
       c.card_header_id::text AS card_header_id,
       c.reimbursement_state, c.row_version, c.created_at
FROM expense_claims c
JOIN parties p ON p.party_id = c.employee_party_id
WHERE c.entity_id = $1::uuid
  AND ($2::text IS NULL OR c.lifecycle = $2::text)
  AND ($3::text IS NULL OR c.employee_party_id = $3::uuid)
  AND ($4::text IS NULL OR (c.created_at, c.claim_id) < ($4::timestamptz, $5::uuid))
ORDER BY c.created_at DESC, c.claim_id DESC
LIMIT $6
"#,
    order: "created_at DESC, claim_id DESC",
};
pub const Q_LIST_ITEMS: ReadSql = ReadSql {
    name: "list_items",
    sql: r#"
SELECT i.item_id::text AS item_id, i.sku, i.name, i.base_uom, i.lifecycle, i.row_version,
       (SELECT c.catalog_item_id::text FROM catalog_items c
         WHERE c.inv_item_id = i.item_id) AS catalog_item_id,
       COALESCE((SELECT SUM(b.qty_physical) FROM inv_stock_balances b
                  WHERE b.entity_id = i.entity_id AND b.item_id = i.item_id), 0)::text AS qty_on_hand,
       COALESCE((SELECT SUM(b.qty_reserved) FROM inv_stock_balances b
                  WHERE b.entity_id = i.entity_id AND b.item_id = i.item_id), 0)::text AS qty_reserved,
       COALESCE((SELECT SUM(b.value) FROM inv_stock_balances b
                  WHERE b.entity_id = i.entity_id AND b.item_id = i.item_id), 0)::text AS stock_value
FROM inv_items i
WHERE i.entity_id = $1::uuid
  AND ($2::text IS NULL OR i.lifecycle = $2::text)
  AND ($3::text IS NULL OR i.sku ILIKE $3::text OR i.name ILIKE $3::text)
  AND ($4::text IS NULL OR (i.sku, i.item_id::text) > ($4::text, $5::text))
ORDER BY i.sku, i.item_id::text
LIMIT $6
"#,
    order: "sku, item_id",
};
/// Warehouses of one entity with their location count and on-hand value.
/// The value is cast to `numeric(28,4)` before the text cast so an empty
/// warehouse reads `0.0000`, the same four-digit form `format_money` gives.
pub const Q_LIST_WAREHOUSES: ReadSql = ReadSql {
    name: "list_warehouses",
    sql: r#"
SELECT w.warehouse_id::text AS warehouse_id, w.code, w.name, w.lifecycle, w.row_version,
       (SELECT COUNT(*) FROM inv_locations l
         WHERE l.entity_id = w.entity_id AND l.warehouse_id = w.warehouse_id) AS location_count,
       COALESCE((SELECT SUM(b.value) FROM inv_stock_balances b
                  WHERE b.entity_id = w.entity_id AND b.warehouse_id = w.warehouse_id), 0)
         ::numeric(28,4)::text AS on_hand_value
FROM inv_warehouses w
WHERE w.entity_id = $1::uuid
  AND ($2::text IS NULL OR w.lifecycle = $2::text)
  AND ($3::text IS NULL OR (w.code, w.warehouse_id::text) > ($3::text, $4::text))
ORDER BY w.code, w.warehouse_id::text
LIMIT $5
"#,
    order: "code, warehouse_id",
};
/// Locations of one entity, optionally of one warehouse, with the warehouse's
/// code and name so a table never shows an id.
pub const Q_LIST_LOCATIONS: ReadSql = ReadSql {
    name: "list_locations",
    sql: r#"
SELECT l.location_id::text AS location_id, l.warehouse_id::text AS warehouse_id,
       w.code AS warehouse_code, w.name AS warehouse_name,
       l.code, l.is_default, l.lifecycle, l.row_version
FROM inv_locations l
JOIN inv_warehouses w ON w.warehouse_id = l.warehouse_id AND w.entity_id = l.entity_id
WHERE l.entity_id = $1::uuid
  AND ($2::text IS NULL OR l.warehouse_id = $2::uuid)
  AND ($3::text IS NULL OR l.lifecycle = $3::text)
  AND ($4::text IS NULL OR (w.code, l.code, l.location_id::text) > ($4::text, $5::text, $6::text))
ORDER BY w.code, l.code, l.location_id::text
LIMIT $7
"#,
    order: "warehouse_code, code, location_id",
};
/// The active costing policy of one (entity, book), if any.
pub const Q_STOCK_COSTING_POLICY: ReadSql = ReadSql {
    name: "stock_costing_policy",
    sql: r#"
SELECT p.policy_id::text AS policy_id, p.method, p.version, p.effective_from::text AS effective_from
FROM inv_costing_policies p
WHERE p.entity_id = $1::uuid AND p.book_id = $2::uuid AND p.is_active
LIMIT 1
"#,
    order: "policy_id",
};
/// The chart account a role resolved to, shown by number and name.
pub const Q_STOCK_ACCOUNT: ReadSql = ReadSql {
    name: "stock_account",
    sql: r#"
SELECT a.id::text AS account_id, a.account_number, a.account_name
FROM chart_of_accounts a
WHERE a.id = $1::uuid
"#,
    order: "account_id",
};
/// Purchase orders of one entity, newest first, each with its vendor's name and
/// how far receipt and billing have got. The progress counts are lines, not
/// quantities, so orders that mix units still read honestly: a line is received
/// when something net of returns has arrived and nothing is left to wait for
/// (cancelled quantity counts as settled), and billed when what was billed
/// covers what is held. The vendor name is joined within the order's own
/// entity, so a party id that belongs to another entity shows no name.
pub const Q_LIST_POS: ReadSql = ReadSql {
    name: "list_pos",
    sql: r#"
SELECT p.po_id::text AS po_id, p.po_ref, p.party_id::text AS party_id,
       v.display_name AS vendor_name, p.currency,
       p.committed_total::text AS committed_total, p.lifecycle, p.billing_state,
       p.approval_id::text AS approval_id, p.book_id::text AS book_id,
       s.line_count, s.lines_received, s.lines_billed,
       p.row_version, p.created_at
FROM proc_purchase_orders p
LEFT JOIN parties v ON v.party_id = p.party_id AND v.entity_id = p.entity_id
CROSS JOIN LATERAL (
    SELECT COUNT(*) AS line_count,
           COUNT(*) FILTER (
               WHERE x.received_qty - x.returned_qty > 0
                 AND x.ordered_qty - (x.received_qty - x.returned_qty) - x.cancelled_qty <= 0
           ) AS lines_received,
           COUNT(*) FILTER (
               WHERE x.received_qty - x.returned_qty > 0
                 AND x.billed_qty >= x.received_qty - x.returned_qty
           ) AS lines_billed
    FROM proc_po_lines x
    WHERE x.po_id = p.po_id AND x.entity_id = p.entity_id
) s
WHERE p.entity_id = $1::uuid
  AND ($2::text IS NULL OR p.lifecycle = $2::text)
  AND ($3::text IS NULL OR p.party_id = $3::uuid)
  AND ($4::text IS NULL OR p.po_id = $4::uuid)
  AND ($5::text IS NULL OR p.po_ref ILIKE $5::text OR v.display_name ILIKE $5::text)
  AND ($6::text IS NULL OR (p.created_at, p.po_id) < ($6::timestamptz, $7::uuid))
ORDER BY p.created_at DESC, p.po_id DESC
LIMIT $8
"#,
    order: "created_at DESC, po_id DESC",
};
/// A NUMERIC as plain decimal text with no trailing zeros ("10", "5.5", "0"),
/// which `trim_scale` does on PostgreSQL 13 and later; the container suite runs
/// an older server, so the two trailing-zero rules are spelled out.
macro_rules! plain_decimal {
    ($expr:literal) => {
        concat!(
            "regexp_replace(regexp_replace((",
            $expr,
            ")::text, '(\\.[0-9]*[1-9])0+$', '\\1'), '\\.0+$', '')"
        )
    };
}

/// The lines of one purchase order with exact quantities and unit prices (the
/// generated `get_po` rounds a unit price to money's four places), the item and
/// account by name, and whether the item is tracked in stock. Quantities are
/// plain decimal text with no trailing zeros; money is four places.
pub const Q_LIST_PO_LINES: ReadSql = ReadSql {
    name: "list_po_lines",
    sql: concat!(
        r#"
SELECT l.po_line_id::text AS po_line_id, l.seq, l.line_kind, l.description,
       l.catalog_item_id::text AS catalog_item_id, c.sku AS item_sku, c.label AS item_name,
       COALESCE(c.inv_item_id IS NOT NULL, false) AS stock_linked,
       c.inv_item_id::text AS stock_item_id,
       l.uom_code,
       "#,
        plain_decimal!("l.ordered_qty"),
        " AS ordered_qty,\n       ",
        plain_decimal!("l.unit_price"),
        " AS unit_price,\n       l.extended_amount::text AS extended_amount,\n       ",
        plain_decimal!("l.received_qty"),
        " AS received_qty,\n       ",
        plain_decimal!("l.returned_qty"),
        " AS returned_qty,\n       ",
        plain_decimal!("l.received_qty - l.returned_qty"),
        " AS net_received,\n       ",
        plain_decimal!(
            "GREATEST(l.ordered_qty - (l.received_qty - l.returned_qty) - l.cancelled_qty, 0)"
        ),
        " AS outstanding,\n       ",
        plain_decimal!("l.billed_qty"),
        " AS billed_qty,\n       l.billed_value::text AS billed_value,\n       ",
        plain_decimal!("l.cancelled_qty"),
        " AS cancelled_qty,\n       ",
        plain_decimal!("l.over_tolerance_pct"),
        " AS over_tolerance_pct,\n       ",
        plain_decimal!(
            "COALESCE((SELECT SUM(CASE r.doc_kind WHEN 'RETURN' THEN -x.quantity ELSE x.quantity END) \
             FROM proc_receipt_lines x \
             JOIN proc_receipts r ON r.receipt_id = x.receipt_id AND r.entity_id = x.entity_id \
             WHERE x.po_line_id = l.po_line_id AND x.entity_id = l.entity_id \
               AND r.lifecycle = 'POSTED' \
               AND EXISTS (SELECT 1 FROM inv_source_documents d \
                            WHERE d.entity_id = r.entity_id \
                              AND d.kind IN ('PURCHASE_RECEIPT', 'VENDOR_RETURN') \
                              AND d.external_ref = CASE r.doc_kind WHEN 'RETURN' \
                                    THEN 'proc-return:' ELSE 'proc-receipt:' END \
                                  || r.receipt_id::text)), 0)"
        ),
        r#" AS grni_qty,
       l.account_id::text AS account_id, a.account_number, a.account_name
FROM proc_po_lines l
LEFT JOIN catalog_items c ON c.catalog_item_id = l.catalog_item_id AND c.entity_id = l.entity_id
LEFT JOIN chart_of_accounts a ON a.id = l.account_id
WHERE l.entity_id = $1::uuid
  AND l.po_id = $2::uuid
  AND ($3::text IS NULL OR l.seq > $3::int)
ORDER BY l.seq
LIMIT $4
"#
    ),
    order: "seq",
};
/// Receipt, service-acceptance and return documents of one entity, newest
/// first, with their order, vendor, value and whether the receipt's stock lines
/// have been put into stock (a `PURCHASE_RECEIPT` source document exists for
/// `proc-receipt:<receipt_id>`, the reference `matching::stock::receive` binds).
/// `stocked` also holds for a receipt processed with nothing to put into stock
/// (its goods are not stock items, or it is services only); `stock_movement_count`
/// is how many stock movements it wrote, so a screen can tell "in stock" from
/// "recorded in the books only". `goods_line_count` tells a screen whether
/// either means anything: a receipt of services only has no stock to put away.
pub const Q_LIST_RECEIPTS: ReadSql = ReadSql {
    name: "list_receipts",
    sql: r#"
SELECT r.receipt_id::text AS receipt_id, r.po_id::text AS po_id, p.po_ref,
       p.party_id::text AS party_id, v.display_name AS vendor_name,
       r.doc_kind, r.receipt_ref, r.doc_date::text AS doc_date, r.lifecycle,
       (SELECT COUNT(*) FROM proc_receipt_lines l
         WHERE l.receipt_id = r.receipt_id AND l.entity_id = r.entity_id) AS line_count,
       (SELECT COUNT(*) FROM proc_receipt_lines l
         WHERE l.receipt_id = r.receipt_id AND l.entity_id = r.entity_id
           AND l.kind = 'GOODS_RECEIPT') AS goods_line_count,
       COALESCE((SELECT SUM(l.value_amount) FROM proc_receipt_lines l
                  WHERE l.receipt_id = r.receipt_id AND l.entity_id = r.entity_id), 0)
         ::numeric(28,4)::text AS total_value,
       p.currency,
       EXISTS (SELECT 1 FROM inv_source_documents d
                WHERE d.entity_id = r.entity_id AND d.kind = 'PURCHASE_RECEIPT'
                  AND d.external_ref = 'proc-receipt:' || r.receipt_id::text) AS stocked,
       (SELECT COUNT(*) FROM inv_stock_movements m
          JOIN inv_source_documents d ON d.source_document_id = m.source_document_id
         WHERE m.entity_id = r.entity_id AND d.entity_id = r.entity_id
           AND d.kind = 'PURCHASE_RECEIPT'
           AND d.external_ref = 'proc-receipt:' || r.receipt_id::text) AS stock_movement_count,
       r.created_at
FROM proc_receipts r
JOIN proc_purchase_orders p ON p.po_id = r.po_id AND p.entity_id = r.entity_id
LEFT JOIN parties v ON v.party_id = p.party_id AND v.entity_id = p.entity_id
WHERE r.entity_id = $1::uuid
  AND ($2::text IS NULL OR r.po_id = $2::uuid)
  AND ($3::text IS NULL OR r.doc_date >= $3::date)
  AND ($4::text IS NULL OR r.doc_date <= $4::date)
  AND ($5::text IS NULL OR r.doc_kind = $5::text)
  AND ($6::text IS NULL OR (r.doc_date, r.receipt_id) < ($6::date, $7::uuid))
ORDER BY r.doc_date DESC, r.receipt_id DESC
LIMIT $8
"#,
    order: "doc_date DESC, receipt_id DESC",
};
/// Posted goods receipts and service acceptances of one order that can still
/// fund a bill, with how much of each has been matched to a bill already
/// (`consumed`) and what is left (`free`): the choices of a three-way match.
/// Plain decimal text with no trailing zeros.
pub const Q_LIST_RECEIPT_LINES: ReadSql = ReadSql {
    name: "list_receipt_lines",
    sql: concat!(
        r#"
SELECT rl.receipt_line_id::text AS receipt_line_id, rl.po_line_id::text AS po_line_id,
       r.receipt_id::text AS receipt_id, r.receipt_ref, r.doc_date::text AS doc_date,
       rl.seq, rl.kind,
       "#,
        plain_decimal!("rl.quantity"),
        " AS quantity,\n       ",
        plain_decimal!("COALESCE(u.used, 0)"),
        " AS consumed,\n       ",
        plain_decimal!("rl.quantity - COALESCE(u.used, 0)"),
        r#" AS free
FROM proc_receipt_lines rl
JOIN proc_receipts r ON r.receipt_id = rl.receipt_id AND r.entity_id = rl.entity_id
LEFT JOIN LATERAL (
    SELECT SUM(c.qty) AS used FROM proc_match_consumptions c
    WHERE c.receipt_line_id = rl.receipt_line_id AND c.entity_id = rl.entity_id
) u ON true
WHERE rl.entity_id = $1::uuid
  AND r.po_id = $2::uuid
  AND r.doc_kind = 'RECEIPT' AND r.lifecycle = 'POSTED'
  AND rl.kind IN ('GOODS_RECEIPT', 'SERVICE_ACCEPTANCE')
  AND ($3::text IS NULL OR (r.doc_date, r.receipt_id::text, rl.seq) > ($3::date, $4::text, $5::int))
ORDER BY r.doc_date, r.receipt_id::text, rl.seq
LIMIT $6
"#
    ),
    order: "doc_date, receipt_id, seq",
};
/// Matches of bills to purchase orders, newest first: one row per bill (a bill
/// is matched once), with the bill's reference, vendor and total, how many of
/// its lines were checked and how many fell outside the tolerance, and the
/// orders it was matched to. `bill_id` narrows to one bill, `po_id` to the
/// matches that touch one order, `status` to one state.
pub const Q_LIST_MATCHES: ReadSql = ReadSql {
    name: "list_matches",
    sql: r#"
SELECT m.match_id::text AS match_id, m.bill_id::text AS bill_id, m.status,
       m.work_item_id::text AS work_item_id,
       b.vendor_reference, v.display_name AS vendor_name, b.currency,
       b.declared_total::text AS declared_total, b.lifecycle AS bill_lifecycle,
       s.line_count, s.breach_count, s.po_ids,
       m.decided_by_id::text AS decided_by_id, m.created_at, m.updated_at
FROM proc_match_links m
JOIN ap_bills b ON b.bill_id = m.bill_id AND b.entity_id = m.entity_id
LEFT JOIN parties v ON v.party_id = b.party_id AND v.entity_id = b.entity_id
CROSS JOIN LATERAL (
    SELECT COUNT(*) AS line_count,
           COUNT(*) FILTER (WHERE l.tolerance_state = 'BREACH') AS breach_count,
           COALESCE(jsonb_agg(DISTINCT l.po_id::text), '[]'::jsonb) AS po_ids
    FROM proc_match_lines l
    WHERE l.match_id = m.match_id AND l.entity_id = m.entity_id
) s
WHERE m.entity_id = $1::uuid
  AND ($2::text IS NULL OR m.bill_id = $2::uuid)
  AND ($3::text IS NULL OR EXISTS (
        SELECT 1 FROM proc_match_lines l
        WHERE l.match_id = m.match_id AND l.entity_id = m.entity_id AND l.po_id = $3::uuid))
  AND ($4::text IS NULL OR m.status = $4::text)
  AND ($5::text IS NULL OR (m.created_at, m.match_id) < ($5::timestamptz, $6::uuid))
ORDER BY m.created_at DESC, m.match_id DESC
LIMIT $7
"#,
    order: "created_at DESC, match_id DESC",
};
/// The lines of one match: the bill line and the order line it was bound to,
/// what the bill claimed and what receipts funded, and the quantity and price
/// variance with the verdict against the tolerance policy that applied. Plain
/// decimal text with no trailing zeros; percentages are percent.
pub const Q_LIST_MATCH_LINES: ReadSql = ReadSql {
    name: "list_match_lines",
    sql: concat!(
        r#"
SELECT l.match_line_id::text AS match_line_id, l.seq, l.mode,
       l.bill_line_id::text AS bill_line_id, bl.description AS bill_description,
       l.po_id::text AS po_id, p.po_ref, l.po_line_id::text AS po_line_id,
       pl.seq AS po_line_seq, pl.description AS po_description,
       "#,
        plain_decimal!("l.declared_qty"),
        " AS declared_qty,\n       ",
        plain_decimal!("l.billed_qty"),
        " AS billed_qty,\n       ",
        plain_decimal!("l.qty_variance"),
        " AS qty_variance,\n       ",
        plain_decimal!("l.qty_variance_pct"),
        " AS qty_variance_pct,\n       ",
        plain_decimal!("l.po_unit_price"),
        " AS po_unit_price,\n       ",
        plain_decimal!("l.bill_unit_price"),
        " AS bill_unit_price,\n       ",
        plain_decimal!("l.price_variance"),
        " AS price_variance,\n       ",
        plain_decimal!("l.price_variance_pct"),
        r#" AS price_variance_pct,
       l.po_basis_amount::text AS po_basis_amount,
       l.bill_basis_amount::text AS bill_basis_amount, l.tolerance_state
FROM proc_match_lines l
JOIN proc_po_lines pl ON pl.po_line_id = l.po_line_id AND pl.entity_id = l.entity_id
JOIN proc_purchase_orders p ON p.po_id = l.po_id AND p.entity_id = l.entity_id
LEFT JOIN commercial_lines_v2 bl ON bl.line_id = l.bill_line_id AND bl.entity_id = l.entity_id
WHERE l.entity_id = $1::uuid
  AND l.match_id = $2::uuid
  AND ($3::text IS NULL OR l.seq > $3::int)
ORDER BY l.seq
LIMIT $4
"#
    ),
    order: "seq",
};
/// The tolerance policy a match is judged by: the active one of the book if it
/// has one, else the entity-wide one. No row means no policy, and with none
/// every variance falls outside tolerance. Percentages are plain decimal text.
pub const Q_MATCH_POLICY: ReadSql = ReadSql {
    name: "match_policy",
    sql: concat!(
        r#"
SELECT "#,
        plain_decimal!("p.price_tolerance_pct"),
        " AS price_tolerance_pct,\n       ",
        plain_decimal!("p.qty_tolerance_pct"),
        r#" AS qty_tolerance_pct,
       CASE WHEN p.book_id = '00000000-0000-0000-0000-000000000000'::uuid
            THEN 'ENTITY' ELSE 'BOOK' END AS scope,
       p.revision
FROM proc_match_policies p
WHERE p.entity_id = $1::uuid AND p.status = 'ACTIVE'
  AND (p.book_id = '00000000-0000-0000-0000-000000000000'::uuid
       OR ($2::text IS NOT NULL AND p.book_id = $2::uuid))
ORDER BY (p.book_id = '00000000-0000-0000-0000-000000000000'::uuid), p.revision DESC
LIMIT 1
"#
    ),
    order: "revision DESC",
};
/// Sales orders of one entity, newest first, each with its customer's and
/// warehouse's name and how many lines are fully delivered. A line is delivered
/// when the customer holds something net of returns and nothing is left to wait
/// for (cancelled quantity counts as settled). The customer and warehouse names
/// are joined within the order's own entity, so an id of another entity shows no
/// name. `sales_order_id` narrows to one order, which is how the order page gets
/// its header.
pub const Q_LIST_ORDERS: ReadSql = ReadSql {
    name: "list_orders",
    sql: r#"
SELECT o.sales_order_id::text AS sales_order_id, o.order_number, o.order_ref,
       o.party_id::text AS party_id, c.display_name AS customer_name, o.currency,
       o.order_date::text AS order_date, o.requested_date::text AS requested_date,
       o.lifecycle, o.reserve_stock, o.warehouse_id::text AS warehouse_id,
       w.name AS warehouse_name, o.book_id::text AS book_id,
       o.ordered_total::text AS ordered_total, o.memo,
       s.line_count, s.lines_delivered,
       o.confirmed_at, o.closed_at, o.row_version, o.created_at
FROM sales_orders o
LEFT JOIN parties c ON c.party_id = o.party_id AND c.entity_id = o.entity_id
LEFT JOIN inv_warehouses w ON w.warehouse_id = o.warehouse_id AND w.entity_id = o.entity_id
CROSS JOIN LATERAL (
    SELECT COUNT(*) AS line_count,
           COUNT(*) FILTER (
               WHERE x.delivered_qty - x.returned_qty > 0
                 AND x.ordered_qty - x.cancelled_qty - (x.delivered_qty - x.returned_qty) <= 0
           ) AS lines_delivered
    FROM sales_order_lines x
    WHERE x.sales_order_id = o.sales_order_id AND x.entity_id = o.entity_id
) s
WHERE o.entity_id = $1::uuid
  AND ($2::text IS NULL OR o.lifecycle = $2::text)
  AND ($3::text IS NULL OR o.party_id = $3::uuid)
  AND ($4::text IS NULL OR o.sales_order_id = $4::uuid)
  AND ($5::text IS NULL OR o.order_number ILIKE $5::text OR o.order_ref ILIKE $5::text
       OR c.display_name ILIKE $5::text)
  AND ($6::text IS NULL OR (o.created_at, o.sales_order_id) < ($6::timestamptz, $7::uuid))
ORDER BY o.created_at DESC, o.sales_order_id DESC
LIMIT $8
"#,
    order: "created_at DESC, sales_order_id DESC",
};
/// The lines of one sales order with exact quantities and unit prices, the item
/// by name, whether its catalog item is tracked in stock, and what is still
/// reserved for the line, how much live (`DRAFT` and `ISSUED`) invoices already
/// bill and how much of what the customer holds is not billed yet. Quantities
/// are plain decimal text with no trailing zeros; money is four places.
pub const Q_LIST_ORDER_LINES: ReadSql = ReadSql {
    name: "list_order_lines",
    sql: concat!(
        r#"
SELECT l.sales_line_id::text AS sales_line_id, l.seq,
       l.catalog_item_id::text AS catalog_item_id, c.sku AS item_sku, c.label AS item_name,
       COALESCE(c.inv_item_id IS NOT NULL, false) AS stock_linked,
       l.inv_item_id::text AS inv_item_id, l.description, l.uom_code,
       "#,
        plain_decimal!("l.ordered_qty"),
        " AS ordered_qty,\n       ",
        plain_decimal!("l.base_qty_per_uom"),
        " AS base_qty_per_uom,\n       ",
        plain_decimal!("l.unit_price"),
        " AS unit_price,\n       ",
        plain_decimal!("l.discount_percent"),
        " AS discount_percent,\n       l.tax_code, l.extended_amount::text AS extended_amount,\n       ",
        plain_decimal!("l.delivered_qty"),
        " AS delivered_qty,\n       ",
        plain_decimal!("l.returned_qty"),
        " AS returned_qty,\n       ",
        plain_decimal!("l.cancelled_qty"),
        " AS cancelled_qty,\n       ",
        plain_decimal!("l.delivered_qty - l.returned_qty"),
        " AS net_delivered,\n       ",
        plain_decimal!("l.ordered_qty - l.cancelled_qty - (l.delivered_qty - l.returned_qty)"),
        " AS outstanding,\n       l.reservation_id::text AS reservation_id, r.state AS reservation_state,\n       ",
        plain_decimal!("COALESCE(r.qty_outstanding, 0)"),
        " AS reserved_qty,\n       ",
        plain_decimal!("inv.qty"),
        " AS invoiced_qty,\n       ",
        plain_decimal!("GREATEST(l.delivered_qty - l.returned_qty - inv.qty, 0)"),
        r#" AS invoiceable_qty
FROM sales_order_lines l
LEFT JOIN catalog_items c ON c.catalog_item_id = l.catalog_item_id AND c.entity_id = l.entity_id
LEFT JOIN inv_reservations r ON r.reservation_id = l.reservation_id AND r.entity_id = l.entity_id
CROSS JOIN LATERAL (
    SELECT COALESCE(SUM(il.quantity), 0) AS qty
    FROM commercial_lines_v2 il
    JOIN commercial_headers_v2 ih ON ih.header_id = il.header_id
    WHERE il.entity_id = l.entity_id
      AND il.source_line_ref LIKE 'sales-line:%'
      AND il.source_line_ref = 'sales-line:' || l.sales_line_id::text
      AND ih.document_kind = 'INVOICE' AND ih.status IN ('DRAFT', 'ISSUED')
) inv
WHERE l.entity_id = $1::uuid
  AND l.sales_order_id = $2::uuid
  AND ($3::text IS NULL OR l.seq > $3::int)
ORDER BY l.seq
LIMIT $4
"#
    ),
    order: "seq",
};
/// Deliveries and delivery returns of one entity, newest first, each with its
/// order number, customer and warehouse by name, how many lines it has and the
/// value it moved. The names are joined within the delivery's own entity, so an
/// id of another entity shows no name. A delivery of an invoice names the invoice
/// and its customer instead of an order. `$2` is the owner: a sales order or an
/// invoice's header. `delivery_id` narrows to one delivery, which is how the
/// delivery page gets its header.
pub const Q_LIST_DELIVERIES: ReadSql = ReadSql {
    name: "list_deliveries",
    sql: r#"
SELECT d.delivery_id::text AS delivery_id, d.doc_kind, d.source_kind,
       d.sales_order_id::text AS sales_order_id, o.order_number,
       d.header_id::text AS header_id,
       COALESCE(ih.document_number, ih.temporary_ref) AS invoice_number,
       c.display_name AS customer_name,
       d.returns_delivery_id::text AS returns_delivery_id, d.delivery_ref,
       d.delivery_date::text AS delivery_date, d.warehouse_id::text AS warehouse_id,
       w.name AS warehouse_name, d.book_id::text AS book_id,
       s.line_count, s.total_value::text AS total_value, d.created_at
FROM sales_deliveries d
LEFT JOIN sales_orders o ON o.sales_order_id = d.sales_order_id AND o.entity_id = d.entity_id
LEFT JOIN commercial_headers_v2 ih ON ih.header_id = d.header_id AND ih.entity_id = d.entity_id
LEFT JOIN parties c ON c.party_id = COALESCE(o.party_id, ih.party_id) AND c.entity_id = d.entity_id
LEFT JOIN inv_warehouses w ON w.warehouse_id = d.warehouse_id AND w.entity_id = d.entity_id
CROSS JOIN LATERAL (
    SELECT COUNT(*) AS line_count, COALESCE(SUM(x.value), 0) AS total_value
    FROM sales_delivery_lines x
    WHERE x.delivery_id = d.delivery_id AND x.entity_id = d.entity_id
) s
WHERE d.entity_id = $1::uuid
  AND ($2::text IS NULL OR d.sales_order_id = $2::uuid OR d.header_id = $2::uuid)
  AND ($3::text IS NULL OR d.doc_kind = $3::text)
  AND ($4::text IS NULL OR d.delivery_id = $4::uuid)
  AND ($5::text IS NULL OR d.delivery_date >= $5::date)
  AND ($6::text IS NULL OR d.delivery_date <= $6::date)
  AND ($7::text IS NULL OR (d.created_at, d.delivery_id) < ($7::timestamptz, $8::uuid))
ORDER BY d.created_at DESC, d.delivery_id DESC
LIMIT $9
"#,
    order: "created_at DESC, delivery_id DESC",
};
/// The lines of one delivery with the item and location by name, exact
/// quantities, the value that moved and how much of it later returns took back.
/// A return line names the delivery line it corrects. A line of an invoice's
/// delivery takes its description, unit and item from the invoice line.
pub const Q_LIST_DELIVERY_LINES: ReadSql = ReadSql {
    name: "list_delivery_lines",
    sql: concat!(
        r#"
SELECT l.delivery_line_id::text AS delivery_line_id, l.seq,
       l.sales_line_id::text AS sales_line_id, COALESCE(ol.seq, il.ordinal) AS order_line_seq,
       COALESCE(ol.description, il.description) AS description,
       COALESCE(ol.uom_code, il.uom_code) AS uom_code, c.sku AS item_sku, c.label AS item_name,
       l.inv_item_id::text AS inv_item_id, loc.code AS location_code,
       l.location_id::text AS location_id,
       "#,
        plain_decimal!("l.qty"),
        " AS qty,\n       ",
        plain_decimal!("l.base_qty"),
        " AS base_qty,\n       l.value::text AS value, l.movement_id::text AS movement_id,\n       l.journal_id::text AS journal_id,\n       l.returns_delivery_line_id::text AS returns_delivery_line_id,\n       ",
        plain_decimal!(
            "COALESCE((SELECT SUM(r.qty) FROM sales_delivery_lines r WHERE r.entity_id = l.entity_id AND r.returns_delivery_line_id = l.delivery_line_id), 0)"
        ),
        " AS returned_qty,\n       COALESCE((SELECT SUM(r.value) FROM sales_delivery_lines r WHERE r.entity_id = l.entity_id AND r.returns_delivery_line_id = l.delivery_line_id), 0)::text AS returned_value",
        r#"
FROM sales_delivery_lines l
LEFT JOIN sales_order_lines ol ON ol.sales_line_id = l.sales_line_id AND ol.entity_id = l.entity_id
LEFT JOIN commercial_lines_v2 il ON il.line_id = l.document_line_id AND il.entity_id = l.entity_id
LEFT JOIN catalog_items c ON c.catalog_item_id = COALESCE(ol.catalog_item_id, il.catalog_item_id)
                         AND c.entity_id = l.entity_id
LEFT JOIN inv_locations loc ON loc.location_id = l.location_id AND loc.entity_id = l.entity_id
WHERE l.entity_id = $1::uuid
  AND l.delivery_id = $2::uuid
  AND ($3::text IS NULL OR l.seq > $3::int)
ORDER BY l.seq
LIMIT $4
"#
    ),
    order: "seq",
};
/// The fulfilment row of one issued invoice: its state, the version a fulfil
/// call must carry, and the quantities it counts. An invoice that is not the
/// entity's, or has no fulfilment row, has none.
pub const Q_INVOICE_FULFILMENT: ReadSql = ReadSql {
    name: "invoice_fulfilment",
    sql: concat!(
        r#"
SELECT f.header_id::text AS header_id, f.state, f.row_version AS fulfillment_version,
       "#,
        plain_decimal!("f.quantity_ordered"),
        " AS quantity_ordered,\n       ",
        plain_decimal!("f.quantity_fulfilled"),
        r#" AS quantity_fulfilled,
       h.status AS invoice_status, h.book_id::text AS book_id,
       COALESCE(h.document_number, h.temporary_ref) AS invoice_number
FROM commercial_document_fulfillments f
JOIN commercial_headers_v2 h ON h.header_id = f.header_id AND h.entity_id = f.entity_id
WHERE f.entity_id = $1::uuid AND f.header_id = $2::uuid AND h.document_kind = 'INVOICE'
"#
    ),
    order: "header_id",
};
/// The stock-linked lines of one invoice that no sales order sourced, the lines
/// a fulfil call delivers from stock: what was invoiced, what has been delivered
/// gross of returns, what returns took back and what is still to deliver. The
/// selection is the one `sales::rows::invoice_stock_lines` makes, so a line is
/// listed here exactly when a fulfil call can name it. Quantities are plain
/// decimal text with no trailing zeros.
pub const Q_INVOICE_FULFILMENT_LINES: ReadSql = ReadSql {
    name: "invoice_fulfilment_lines",
    sql: concat!(
        r#"
SELECT l.line_id::text AS line_id, l.ordinal, l.description, l.uom_code,
       c.sku AS item_sku, c.label AS item_name,
       "#,
        plain_decimal!("l.quantity"),
        " AS quantity,\n       ",
        plain_decimal!("g.delivered"),
        " AS delivered_qty,\n       ",
        plain_decimal!("g.returned"),
        " AS returned_qty,\n       ",
        plain_decimal!("GREATEST(l.quantity - g.delivered, 0)"),
        r#" AS to_deliver
FROM commercial_lines_v2 l
JOIN catalog_items c ON c.catalog_item_id = l.catalog_item_id AND c.entity_id = l.entity_id
CROSS JOIN LATERAL (
    SELECT COALESCE(SUM(dl.qty) FILTER (WHERE d.doc_kind = 'DELIVERY'), 0) AS delivered,
           COALESCE((
               SELECT SUM(rl.qty)
               FROM sales_delivery_lines rl
               WHERE rl.entity_id = l.entity_id AND rl.returns_delivery_line_id IN (
                   SELECT x.delivery_line_id FROM sales_delivery_lines x
                   WHERE x.entity_id = l.entity_id AND x.document_line_id = l.line_id
               )
           ), 0) AS returned
    FROM sales_delivery_lines dl
    JOIN sales_deliveries d ON d.delivery_id = dl.delivery_id AND d.entity_id = dl.entity_id
    WHERE dl.entity_id = l.entity_id AND dl.document_line_id = l.line_id
) g
WHERE l.entity_id = $1::uuid AND l.header_id = $2::uuid
  AND c.inv_item_id IS NOT NULL
  AND (l.source_line_ref IS NULL OR l.source_line_ref NOT LIKE 'sales-line:%')
ORDER BY l.ordinal
"#
    ),
    order: "ordinal",
};
/// Recurring invoices and bills with the version in force now (the first one
/// when none has started yet).
pub const Q_LIST_RECURRING_TEMPLATES: ReadSql = ReadSql {
    name: "list_recurring_templates",
    sql: concat!(
        r#"
SELECT t.template_id::text AS template_id, t.code, t.document_kind, t.generation_mode,
       t.party_id::text AS party_id, p.display_name AS party_name, t.currency,
       t.frequency, t.lifecycle, t.start_date::text AS start_date,
       t.end_date::text AS end_date, t.cycles_total, t.renewal,
       t.next_period_start::text AS next_period_start, t.generated_count,
       t.row_version, t.created_at, v.version_no,
       v.effective_from::text AS effective_from,
       COALESCE(v.spec->>'kind', 'FIXED') AS amount_kind,
       v.spec->>'amount' AS amount, v.spec->'lines' AS lines
FROM proj_recur_templates t
JOIN parties p ON p.party_id = t.party_id
LEFT JOIN LATERAL (
    SELECT x.version_no, x.effective_from, x.spec
    FROM proj_recur_template_versions x
    WHERE x.template_id = t.template_id
    ORDER BY (x.effective_from <= "#,
        crate::finance::clock::today_sql!("$1::uuid"),
        r#") DESC,
             CASE WHEN x.effective_from <= "#,
        crate::finance::clock::today_sql!("$1::uuid"),
        r#" THEN x.effective_from END DESC,
             x.effective_from
    LIMIT 1) v ON TRUE
WHERE t.entity_id = $1::uuid
  AND ($2::text IS NULL OR t.document_kind = $2::text)
  AND ($3::text IS NULL OR t.lifecycle = $3::text)
  AND ($4::text IS NULL OR t.party_id IN (SELECT party_family($4::uuid)))
  AND ($5::text IS NULL OR (t.created_at, t.template_id) < ($5::timestamptz, $6::uuid))
ORDER BY t.created_at DESC, t.template_id DESC
LIMIT $7
"#
    ),
    order: "created_at DESC, template_id DESC",
};

pub const Q_LIST_RECURRING_OCCURRENCES: ReadSql = ReadSql {
    name: "list_recurring_occurrences",
    sql: r#"
SELECT o.occurrence_id::text AS occurrence_id, o.occurrence_key, o.occurrence_index,
       o.period_start::text AS period_start, o.period_end::text AS period_end,
       o.state, o.template_version_no, o.expected_amount::text AS expected_amount,
       o.currency, o.failure_reason, o.generated_at,
       o.draft_header_id::text AS header_id, h.status AS document_status,
       h.document_number, o.approval_id::text AS approval_id
FROM proj_recur_occurrences o
LEFT JOIN commercial_headers_v2 h ON h.header_id = o.draft_header_id
WHERE o.entity_id = $1::uuid AND o.template_id = $2::uuid
  AND ($3::text IS NULL OR o.occurrence_index < $3::int)
ORDER BY o.occurrence_index DESC
LIMIT $4
"#,
    order: "occurrence_index DESC",
};

pub const Q_LIST_PROJECTS: ReadSql = ReadSql {
    name: "list_projects",
    sql: r#"
SELECT j.project_id::text AS project_id, j.code, j.name,
       j.customer_party_id::text AS customer_party_id, p.display_name AS customer_name,
       j.currency, j.lifecycle, j.privacy,
       j.start_date::text AS start_date, j.end_date::text AS end_date, j.row_version
FROM proj_projects j
LEFT JOIN parties p ON p.party_id = j.customer_party_id
WHERE j.entity_id = $1::uuid
  AND ($2::text IS NULL OR j.lifecycle = $2::text)
  AND ($3::text IS NULL OR j.customer_party_id = $3::uuid)
  AND ($4::text IS NULL OR j.code ILIKE $4::text OR j.name ILIKE $4::text)
  AND ($5::boolean OR j.privacy = 'STANDARD')
  AND ($6::text IS NULL OR (j.code, j.project_id::text) > ($6::text, $7::text))
ORDER BY j.code, j.project_id::text
LIMIT $8
"#,
    order: "code, project_id",
};
pub const Q_SEARCH_ACCOUNTS: ReadSql = ReadSql {
    name: "search_accounts",
    sql: r#"
SELECT id::text AS id, account_number, account_name, account_type, is_active
FROM chart_of_accounts
WHERE ($1::text IS NULL OR account_type = $1::text)
  AND ($2::boolean IS FALSE OR is_active)
  AND ($3::text IS NULL OR account_number ILIKE $3::text OR account_name ILIKE $3::text)
  AND ($4::text IS NULL OR (account_number, id::text) > ($4::text, $5::text))
ORDER BY account_number, id::text
LIMIT $6
"#,
    order: "account_number, id",
};

/// B1: each bank account's book balance (primary books, functional currency;
/// null for an account in another currency) and its lines awaiting review.
pub const Q_ACCOUNT_SUMMARIES: ReadSql = ReadSql {
    name: "account_summaries",
    sql: r#"
SELECT a.bank_account_id::text AS bank_account_id, a.display_name,
       a.currency::text AS currency, a.status,
       f.funding_account_id::text AS funding_account_id,
       CASE WHEN f.funding_account_id IS NULL OR a.currency <> e.functional_currency THEN NULL
            ELSE (SELECT COALESCE(SUM(l.functional_debit - l.functional_credit), 0)::numeric(38,4)::text
                    FROM book_journal_lines l
                    JOIN books k ON k.id = l.book_id
                   WHERE l.account_id = f.funding_account_id
                     AND k.entity_id = a.entity_id AND k.kind = 'PRIMARY')
       END AS book_balance,
       (SELECT COUNT(*) FROM bank_statement_lines s
         WHERE s.entity_id = a.entity_id AND s.bank_account_id = a.bank_account_id
           AND s.recon_status = 'QUEUED') AS to_review_count
FROM bank_accounts a
JOIN legal_entity_profile e ON e.entity_id = a.entity_id
CROSS JOIN LATERAL (SELECT CASE WHEN a.posting_role = 'CLEARING'
                                THEN COALESCE(a.clearing_account_id, a.ledger_account_id)
                                ELSE COALESCE(a.ledger_account_id, a.clearing_account_id)
                           END AS funding_account_id) f
WHERE a.entity_id = $1::uuid
"#,
    order: "display_name, bank_account_id",
};
/// B2: statement lines awaiting review, whatever session they are in.
const REVIEW_QUEUE: &str = r#"
SELECT l.bank_line_id::text AS bank_line_id, l.bank_account_id::text AS bank_account_id,
       a.display_name AS bank_account_name,
       l.booking_date::text AS booking_date, l.value_date::text AS value_date,
       l.amount::text AS amount,
       CASE l.direction WHEN 'CREDIT' THEN 'IN' ELSE 'OUT' END AS direction,
       l.currency::text AS currency, l.description, l.reference, l.payee, l.row_version,
       o.session_id::text AS open_session_id,
       (SELECT jsonb_build_object(
                   'match_id', m.match_id, 'session_id', m.session_id,
                   'label', COALESCE((
                       SELECT string_agg(
                                CASE
                                  WHEN x->>'kind' = 'open_item' AND x->>'id' LIKE 'ar:%' THEN
                                    'Invoice ' || (SELECT i.document_number FROM ar_open_items i
                                                    WHERE i.open_item_id = substr(x->>'id', 4)::uuid)
                                  WHEN x->>'kind' = 'open_item' AND x->>'id' LIKE 'ap:%' THEN
                                    'Bill ' || (SELECT i.document_number FROM ap_open_items i
                                                 WHERE i.open_item_id = substr(x->>'id', 4)::uuid)
                                  WHEN x->>'kind' = 'other.payment_record' THEN
                                    (SELECT CASE WHEN r.direction = 'IN' THEN 'Payment from '
                                                 ELSE 'Payment to ' END || q.display_name
                                       FROM payment_records r
                                       JOIN parties q ON q.party_id = r.party_id
                                      WHERE r.payment_id = (x->>'id')::uuid)
                                END, ', ')
                         FROM jsonb_array_elements(m.allocations->'allocations') x
                        WHERE x->>'side' = 'right'), 'Suggested match'))
          FROM recon_matches m
          JOIN recon_match_lines ml ON ml.match_id = m.match_id
         WHERE ml.bank_line_id = l.bank_line_id AND m.session_id = o.session_id
           -- Offered for one click only when a person confirmed it, or the
           -- amounts agree one to one. Partial and grouped proposals are
           -- judged on the reconcile screen, with their figures in view.
           AND (m.state = 'CONFIRMED' OR (m.state = 'PROPOSED' AND m.rule = 'ONE_TO_ONE'))
         ORDER BY (m.state = 'CONFIRMED') DESC, m.generated_at DESC, m.match_id
         LIMIT 1) AS suggestion,
       -- An entry already in the books for this money, to match instead of
       -- posting it again.
       CASE WHEN l.currency = (SELECT e.functional_currency FROM legal_entity_profile e
                                WHERE e.entity_id = l.entity_id)
            THEN (SELECT jsonb_build_object(
                             'journal_id', r.id, 'journal_number', r.head_seq,
                             'accounting_date', r.accounting_date::text,
                             -- One-step entries carry an internal key.
                             'label', btrim(regexp_replace(r.description, 'quick:[0-9a-f]{32}:?', '')))
                    FROM (/*recorded*/) r
                   ORDER BY abs(r.accounting_date - l.booking_date), r.head_seq
                   LIMIT 1)
       END AS recorded_entry
FROM bank_statement_lines l
JOIN bank_accounts a ON a.bank_account_id = l.bank_account_id AND a.entity_id = l.entity_id
LEFT JOIN recon_sessions o
       ON o.entity_id = l.entity_id AND o.bank_account_id = l.bank_account_id
      AND o.status = 'OPEN'
      AND (l.booking_date BETWEEN o.window_start AND o.window_end
           OR EXISTS (SELECT 1 FROM recon_session_lines sl
                       WHERE sl.session_id = o.session_id AND sl.bank_line_id = l.bank_line_id))
WHERE l.entity_id = $1::uuid AND l.recon_status = 'QUEUED'
  AND ($2::text IS NULL OR l.bank_account_id = $2::uuid)
  AND ($3::text IS NULL OR (l.booking_date, l.bank_line_id) < ($3::date, $4::uuid))
ORDER BY l.booking_date DESC, l.bank_line_id DESC
LIMIT $5
"#;

/// The lines `banking/preview_rules` tries the rules on: the review queue's
/// lines in its order and paging, without its per-line match lookups.
pub const Q_PREVIEW_RULE_LINES: ReadSql = ReadSql {
    name: "preview_rule_lines",
    sql: r#"
SELECT l.bank_line_id::text AS bank_line_id, l.bank_account_id::text AS bank_account_id,
       a.display_name AS bank_account_name, l.booking_date::text AS booking_date,
       l.amount::text AS amount,
       CASE l.direction WHEN 'CREDIT' THEN 'IN' ELSE 'OUT' END AS direction,
       l.currency::text AS currency, l.description, l.payee, l.reference
FROM bank_statement_lines l
JOIN bank_accounts a ON a.bank_account_id = l.bank_account_id AND a.entity_id = l.entity_id
WHERE l.entity_id = $1::uuid AND l.recon_status = 'QUEUED'
  AND ($2::text IS NULL OR l.bank_account_id = $2::uuid)
  AND ($3::text IS NULL OR (l.booking_date, l.bank_line_id) < ($3::date, $4::uuid))
ORDER BY l.booking_date DESC, l.bank_line_id DESC
LIMIT $5
"#,
    order: "booking_date DESC, bank_line_id DESC",
};

/// B2 with the one definition of "already recorded" the command also uses.
fn review_queue_sql() -> String {
    REVIEW_QUEUE.replace(
        "/*recorded*/",
        &crate::finance::reconciliation::service::categorized::recorded_candidates_sql(
            "l.entity_id",
            "l.bank_account_id",
            "CASE WHEN a.posting_role = 'CLEARING' \
                  THEN COALESCE(a.clearing_account_id, a.ledger_account_id) \
                  ELSE COALESCE(a.ledger_account_id, a.clearing_account_id) END",
            "CASE WHEN l.direction = 'CREDIT' THEN l.amount ELSE -l.amount END",
            "l.booking_date",
        ),
    )
}

/// B5: documents with the status a person reads. `$1` entity, `$2` kind,
/// `$3` party, `$4` search pattern, `$5` the workspace's today. The list, the
/// totals and record search all select from this one statement.
const DOC_STATUS: &str = r#"
SELECT h.header_id::text AS header_id,
       h.document_kind, h.status, h.document_number, h.temporary_ref,
       h.party_id::text AS party_id, p.display_name AS party_name,
       h.currency, h.issue_date::text AS issue_date,
       COALESCE(i.due_date, h.due_date)::text AS due_date,
       h.accounting_date::text AS accounting_date,
       h.net_total::text AS net_total, h.tax_total::text AS tax_total,
       h.gross_total::text AS gross_total,
       (SELECT COALESCE(SUM(l.gross_amount), 0)::text
          FROM commercial_lines_v2 l WHERE l.header_id = h.header_id) AS lines_gross_total,
       h.memo, h.original_header_id::text AS original_header_id,
       h.row_version, h.created_at,
       CASE
         WHEN h.status = 'VOID' THEN 'VOID'
         WHEN h.status = 'DRAFT' THEN
           CASE WHEN b.lifecycle IN ('SUBMITTED','APPROVED') THEN 'AWAITING_APPROVAL'
                WHEN b.lifecycle IN ('CANCELLED','DUPLICATE') THEN 'VOID'
                ELSE 'DRAFT' END
         WHEN i.lifecycle = 'SETTLED'
              OR (i.lifecycle = 'CLOSED' AND i.close_kind = 'MANUAL' AND i.settled_at IS NOT NULL)
           THEN 'PAID'
         WHEN i.lifecycle = 'OPEN' AND i.open_amount > 0 THEN
           CASE WHEN i.due_date < $5::date THEN 'OVERDUE' ELSE 'AWAITING_PAYMENT' END
         ELSE 'ISSUED'
       END AS display_status,
       CASE WHEN h.status = 'ISSUED' AND (i.lifecycle = 'OPEN' OR i.settled_at IS NOT NULL)
            THEN i.open_amount::text END AS outstanding_amount,
       b.bill_id::text AS bill_id
FROM commercial_headers_v2 h
LEFT JOIN parties p ON p.party_id = h.party_id
LEFT JOIN LATERAL (
    SELECT r.lifecycle, r.close_kind, r.settled_at, r.open_amount, r.due_date
      FROM ar_open_items r
     WHERE r.entity_id = h.entity_id AND r.origin_header_id = h.header_id
    UNION ALL
    SELECT y.lifecycle, y.close_kind, y.settled_at, y.open_amount, y.due_date
      FROM ap_open_items y
     WHERE y.entity_id = h.entity_id AND y.origin_header_id = h.header_id
    LIMIT 1) i ON TRUE
LEFT JOIN ap_bills b ON b.entity_id = h.entity_id AND b.header_id = h.header_id
WHERE h.entity_id = $1::uuid
  AND ($2::text IS NULL OR h.document_kind = $2::text)
  AND ($3::text IS NULL OR h.party_id IN (SELECT party_family($3::uuid)))
  AND ($4::text IS NULL
       OR h.document_number ILIKE $4::text
       OR h.temporary_ref ILIKE $4::text
       OR p.display_name ILIKE $4::text
       OR b.vendor_reference ILIKE $4::text)
"#;

/// B5 list: `$6` bucket, `$7`/`$8` cursor, `$9` limit.
fn list_with_status_sql() -> String {
    format!(
        "SELECT d.* FROM ({DOC_STATUS}) d \
         WHERE ($6::text IS NULL OR d.display_status = $6::text) \
           AND ($7::text IS NULL OR (d.created_at, d.header_id::uuid) < ($7::timestamptz, $8::uuid)) \
         ORDER BY d.created_at DESC, d.header_id DESC \
         LIMIT $9"
    )
}

/// B5 list ordered by a chosen column: `$6` bucket, `$7` to `$10` cursor, `$11`
/// limit.
fn sorted_documents_sql(sort: &crate::api::v2::suite::sorting::Sort) -> String {
    sort.page(
        DOC_STATUS,
        "$6::text IS NULL OR d.display_status = $6::text",
        "header_id",
        7,
    )
}

/// Claims ordered by a chosen column: `$1` to `$3` as in [`Q_LIST_CLAIMS`],
/// `$4` to `$7` cursor, `$8` limit.
fn sorted_claims_sql(sort: &crate::api::v2::suite::sorting::Sort) -> String {
    // The list's own query up to its cursor, order and limit.
    let (list, _) = Q_LIST_CLAIMS
        .sql
        .split_once("\n  AND ($4::text IS NULL")
        .unwrap_or((Q_LIST_CLAIMS.sql, ""));
    sort.page(list, "TRUE", "claim_id", 4)
}

/// Lines awaiting review ordered by a chosen column: `$2` bank account, `$3` to
/// `$6` cursor, `$7` limit. The page is found first, on the plain lines, so the
/// queue's per-line lookups run only for the lines on it.
fn sorted_review_queue_sql(sort: &crate::api::v2::suite::sorting::Sort) -> String {
    let page = sort.page(
        "SELECT l.bank_line_id, l.booking_date, l.amount, l.currency, l.payee, l.description, \
                l.reference, a.display_name AS bank_account_name \
         FROM bank_statement_lines l \
         JOIN bank_accounts a ON a.bank_account_id = l.bank_account_id \
                             AND a.entity_id = l.entity_id \
         WHERE l.entity_id = $1::uuid AND l.recon_status = 'QUEUED' \
           AND ($2::text IS NULL OR l.bank_account_id = $2::uuid)",
        "TRUE",
        "bank_line_id",
        3,
    );
    let queue = review_queue_sql();
    let (line, _) = queue
        .split_once("\n  AND ($2::text IS NULL")
        .unwrap_or((queue.as_str(), ""));
    format!(
        "SELECT q.*, p.sort_group, p.sort_key, p.sort_position FROM ({page}) p \
         CROSS JOIN LATERAL ({line} AND l.bank_line_id = p.bank_line_id) q"
    )
}

/// The order `rows` applies outside a sorted query.
const SORTED_ORDER: &str = "sort_position";

/// B5 totals: outstanding for awaiting payment and overdue; otherwise gross
/// (a draft's header totals are zero, so its lines' gross).
fn status_totals_sql() -> String {
    format!(
        "SELECT d.currency, d.display_status AS bucket, COUNT(*) AS count, \
                SUM(CASE WHEN d.display_status IN ('AWAITING_PAYMENT','OVERDUE') \
                           THEN d.outstanding_amount::numeric \
                         WHEN d.status = 'DRAFT' THEN d.lines_gross_total::numeric \
                         ELSE d.gross_total::numeric END)::numeric(38,4)::text AS total \
         FROM ({DOC_STATUS}) d \
         GROUP BY d.currency, d.display_status"
    )
}

/// B9 documents: at most five per kind.
fn search_documents_sql() -> String {
    format!(
        "SELECT r.document_kind AS kind, r.header_id AS id, \
                COALESCE(r.document_number, r.temporary_ref) AS title, \
                r.party_name AS subtitle, \
                CASE WHEN r.status = 'DRAFT' THEN r.lines_gross_total ELSE r.gross_total END AS amount, \
                r.currency, r.display_status AS status, r.rank \
         FROM (SELECT d.*, row_number() OVER ( \
                          PARTITION BY d.document_kind ORDER BY d.created_at DESC, d.header_id) AS rank \
                 FROM ({DOC_STATUS}) d \
                WHERE d.document_kind IN ('INVOICE','BILL','QUOTE','CREDIT_NOTE')) r \
         WHERE r.rank <= 5"
    )
}

pub const Q_SEARCH_CONTACTS: ReadSql = ReadSql {
    name: "search_records_contacts",
    sql: r#"
SELECT 'CONTACT' AS kind, p.party_id::text AS id, p.display_name AS title,
       NULLIF((SELECT string_agg(initcap(r.role), ', ' ORDER BY r.role) FROM party_roles r
                WHERE r.party_id = p.party_id AND r.closed_at IS NULL), '') AS subtitle,
       NULL::text AS amount, NULL::text AS currency, p.status
FROM parties p
WHERE p.entity_id = $1::uuid AND p.status = 'ACTIVE'
  AND (p.display_name ILIKE $2::text OR p.external_ref ILIKE $2::text
       OR EXISTS (SELECT 1 FROM party_tax_identities t
                   WHERE t.party_id = p.party_id AND t.identity_value ILIKE $2::text))
ORDER BY lower(p.display_name), p.party_id
LIMIT 5
"#,
    order: "lower(title), id",
};
pub const Q_SEARCH_RECORD_ACCOUNTS: ReadSql = ReadSql {
    name: "search_records_accounts",
    sql: r#"
SELECT 'ACCOUNT' AS kind, id::text AS id, account_name AS title, account_number AS subtitle,
       NULL::text AS amount, NULL::text AS currency,
       CASE WHEN is_active THEN 'ACTIVE' ELSE 'INACTIVE' END AS status
FROM chart_of_accounts
WHERE is_active AND (account_number ILIKE $1::text OR account_name ILIKE $1::text)
ORDER BY account_number, id
LIMIT 5
"#,
    order: "subtitle, id",
};

/// B6: money into and out of the bank and cash accounts (registered bank
/// accounts and any account a payment moved through), by month, in the books'
/// functional currency. A transfer between two such accounts is not counted.
/// `$1` entity, `$2` today, `$3` months.
pub const Q_CASH_FLOW_MONTHLY: ReadSql = ReadSql {
    name: "cash_flow_monthly",
    sql: r#"
WITH months AS (
    SELECT to_char(g, 'YYYY-MM') AS month
      FROM generate_series(
               date_trunc('month', $2::date::timestamp) - make_interval(months => $3::int - 1),
               date_trunc('month', $2::date::timestamp),
               interval '1 month') g),
cash AS (
    SELECT CASE WHEN posting_role = 'CLEARING'
                THEN COALESCE(clearing_account_id, ledger_account_id)
                ELSE COALESCE(ledger_account_id, clearing_account_id) END AS account_id
      FROM bank_accounts WHERE entity_id = $1::uuid
    UNION
    SELECT funding_account_id FROM payment_records WHERE entity_id = $1::uuid),
moved AS (
    SELECT to_char(l.accounting_date, 'YYYY-MM') AS month,
           l.functional_debit, l.functional_credit
      FROM book_journal_lines l
      JOIN books k ON k.id = l.book_id AND k.entity_id = $1::uuid AND k.kind = 'PRIMARY'
     WHERE l.account_id IN (SELECT account_id FROM cash WHERE account_id IS NOT NULL)
       AND l.accounting_date >= (date_trunc('month', $2::date::timestamp)
                                  - make_interval(months => $3::int - 1))::date
       AND EXISTS (SELECT 1 FROM book_journal_lines o
                    WHERE o.journal_id = l.journal_id
                      AND o.account_id NOT IN (SELECT account_id FROM cash
                                                WHERE account_id IS NOT NULL)))
SELECT m.month, e.functional_currency::text AS currency,
       COALESCE(SUM(v.functional_debit), 0)::numeric(38,4)::text AS cash_in,
       COALESCE(SUM(v.functional_credit), 0)::numeric(38,4)::text AS cash_out,
       (COALESCE(SUM(v.functional_debit), 0) - COALESCE(SUM(v.functional_credit), 0))::numeric(38,4)::text AS net
FROM months m
JOIN legal_entity_profile e ON e.entity_id = $1::uuid
LEFT JOIN moved v ON v.month = m.month
GROUP BY m.month, e.functional_currency
"#,
    order: "month",
};
/// B6: income, expense and profit by month, signed as the income statement is.
pub const Q_INCOME_STATEMENT_MONTHLY: ReadSql = ReadSql {
    name: "income_statement_monthly",
    sql: r#"
WITH months AS (
    SELECT to_char(g, 'YYYY-MM') AS month
      FROM generate_series(
               date_trunc('month', $2::date::timestamp) - make_interval(months => $3::int - 1),
               date_trunc('month', $2::date::timestamp),
               interval '1 month') g),
activity AS (
    SELECT to_char(l.accounting_date, 'YYYY-MM') AS month, c.account_type,
           l.functional_debit, l.functional_credit
      FROM book_journal_lines l
      JOIN books k ON k.id = l.book_id AND k.entity_id = $1::uuid AND k.kind = 'PRIMARY'
      JOIN chart_of_accounts c ON c.id = l.account_id
     WHERE c.account_type IN ('REVENUE','EXPENSE')),
totals AS (
    SELECT m.month,
           COALESCE(SUM(a.functional_credit - a.functional_debit)
                      FILTER (WHERE a.account_type = 'REVENUE'), 0) AS income,
           COALESCE(SUM(a.functional_debit - a.functional_credit)
                      FILTER (WHERE a.account_type = 'EXPENSE'), 0) AS expense
      FROM months m
      LEFT JOIN activity a ON a.month = m.month
     GROUP BY m.month)
SELECT t.month, e.functional_currency::text AS currency,
       t.income::numeric(38,4)::text AS income,
       t.expense::numeric(38,4)::text AS expense,
       (t.income - t.expense)::numeric(38,4)::text AS net_profit
FROM totals t
JOIN legal_entity_profile e ON e.entity_id = $1::uuid
"#,
    order: "month",
};
/// B7: customer receipts and vendor payments.
pub const Q_LIST_PAYMENTS: ReadSql = ReadSql {
    name: "list_payments",
    sql: r#"
SELECT r.payment_id::text AS payment_id,
       CASE r.kind WHEN 'RECEIPT' THEN 'RECEIVED' ELSE 'MADE' END AS direction,
       r.accounting_date::text AS payment_date,
       r.party_id::text AS party_id, p.display_name AS party_name,
       r.amount::text AS amount, r.currency,
       -- A payment made by hand: how it was paid and the person's own reference
       -- (`PaymentRecord::method` and `::reference` say the same).
       COALESCE(h.paid_by, CASE r.channel WHEN 'SANDBOX' THEN 'MANUAL'
                                          ELSE r.channel END) AS method,
       CASE WHEN r.source_ref LIKE 'quick:%' THEN NULLIF(substr(r.source_ref, 40), '')
            WHEN r.source_ref LIKE 'intent:%' THEN h.paid_reference
            ELSE r.source_ref END AS reference,
       r.lifecycle AS status
FROM payment_records r
JOIN parties p ON p.party_id = r.party_id
LEFT JOIN payment_intents h ON h.intent_id = r.intent_id
WHERE r.entity_id = $1::uuid
  AND r.kind IN ('RECEIPT','PAYMENT')
  AND ($2::text IS NULL OR r.kind = $2::text)
  AND ($3::text IS NULL OR r.party_id IN (SELECT party_family($3::uuid)))
  AND ($4::text IS NULL OR p.display_name ILIKE $4::text OR r.source_ref ILIKE $4::text
       OR h.paid_reference ILIKE $4::text)
  AND ($5::text IS NULL OR (r.accounting_date, r.payment_id) < ($5::date, $6::uuid))
ORDER BY r.accounting_date DESC, r.payment_id DESC
LIMIT $7
"#,
    order: "payment_date DESC, payment_id DESC",
};

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn storage(e: sea_orm::DbErr) -> ApiErr {
    ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
}

/// Require at least one of `caps`.
fn need_any(r: &ReadCtx<'_>, caps: &[&str]) -> Result<(), ApiErr> {
    if caps.iter().any(|c| r.ctx.has_capability(c)) {
        return Ok(());
    }
    Err(ApiErr::new(
        "FORBIDDEN",
        format!("capability:{}", caps.join("|")),
        "request the missing capability",
    ))
}

/// Run `sql` and return each row as a JSON object. `order` is applied OUTSIDE
/// the subquery so the order is guaranteed, and must name output columns.
async fn rows(
    tx: &DatabaseTransaction,
    sql: &str,
    order: &str,
    params: Vec<DbValue>,
) -> Result<Vec<Value>, ApiErr> {
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t ORDER BY {order}");
    let found = tx
        .query_all(Statement::from_sql_and_values(
            DbBackend::Postgres,
            &wrapped,
            params,
        ))
        .await
        .map_err(storage)?;
    found
        .iter()
        .map(|row| {
            let text: String = row.try_get("", "j").map_err(storage)?;
            serde_json::from_str(&text).map_err(|_| ApiErr::dependency("row_json_invalid"))
        })
        .collect()
}

fn one_of(value: Option<String>, field: &str, allowed: &[&str]) -> Result<Option<String>, ApiErr> {
    match value {
        None => Ok(None),
        Some(v) if allowed.contains(&v.as_str()) => Ok(Some(v)),
        Some(_) => Err(ApiErr::invalid_field(field, "unknown_value")),
    }
}

/// `%text%` for ILIKE with LIKE metacharacters escaped; `None` for blank input.
fn like(q: Option<String>) -> Option<String> {
    q.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let escaped = s
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            format!("%{escaped}%")
        })
}

fn uuid_text(v: Option<uuid::Uuid>) -> Option<String> {
    v.map(|u| u.to_string())
}

pub(crate) fn encode_cursor(parts: &[String]) -> String {
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(parts).unwrap_or_default())
}

/// Decode a cursor made by [`encode_cursor`] with exactly `n` parts.
pub(crate) fn decode_cursor(raw: Option<String>, n: usize) -> Result<Option<Vec<String>>, ApiErr> {
    let Some(raw) = raw else { return Ok(None) };
    let bytes = URL_SAFE_NO_PAD
        .decode(raw.trim())
        .map_err(|_| ApiErr::invalid_field("cursor", "invalid"))?;
    let parts: Vec<String> =
        serde_json::from_slice(&bytes).map_err(|_| ApiErr::invalid_field("cursor", "invalid"))?;
    if parts.len() != n {
        return Err(ApiErr::invalid_field("cursor", "invalid"));
    }
    Ok(Some(parts))
}

fn text_of(item: &Value, key: &str) -> String {
    match item.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Trim the lookahead row and attach a cursor built from the last kept row.
fn finish(mut items: Vec<Value>, limit: i64, keys: &[&str]) -> Value {
    let more = items.len() as i64 > limit;
    items.truncate(limit.max(0) as usize);
    let next = if more {
        items
            .last()
            .map(|last| encode_cursor(&keys.iter().map(|k| text_of(last, k)).collect::<Vec<_>>()))
    } else {
        None
    };
    wire::paged(items, next)
}

/// Optional cursor parts as bindable values (`NULL` when absent).
fn cursor_values(parts: &Option<Vec<String>>, n: usize) -> Vec<DbValue> {
    (0..n)
        .map(|i| {
            parts.as_ref().and_then(|p| p.get(i).cloned()).map_or_else(
                || DbValue::String(None),
                |s| DbValue::String(Some(Box::new(s))),
            )
        })
        .collect()
}

fn s(v: impl Into<String>) -> DbValue {
    DbValue::String(Some(Box::new(v.into())))
}

fn opt(v: Option<String>) -> DbValue {
    DbValue::String(v.map(Box::new))
}

// ---------------------------------------------------------------------------
// commercial: parties
// ---------------------------------------------------------------------------

const PARTY_READ: &[&str] = &[cap::PARTY_READ, cap::PARTY_WRITE];

/// `commercial/search_parties` — text search over name, external reference and
/// tax identity, filtered by live role (CUSTOMER, VENDOR or PAYEE, so employees
/// are findable) and status. `list_contacts` cannot do any of this.
async fn search_parties(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PARTY_READ)?;
            let role = one_of(
                r.q_string("role")?,
                "role",
                &["CUSTOMER", "VENDOR", "PAYEE"],
            )?;
            let status = one_of(
                r.q_string("status")?,
                "status",
                &["ACTIVE", "INACTIVE", "ANY"],
            )?
            .unwrap_or_else(|| "ACTIVE".to_string());
            let status = (status != "ANY").then_some(status);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(status),
                opt(role),
                opt(pattern),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_SEARCH_PARTIES.sql, Q_SEARCH_PARTIES.order, params).await?;
            Ok(finish(items, limit, &["sort_key", "party_id"]))
        })
    })
    .await
}

/// `commercial/get_party` — one party with its roles, addresses, channels and
/// tax identities. Addresses and channels are append-only (an update inserts new
/// rows), so each carries `created_at`; the newest of a kind is the current one.
async fn get_party(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PARTY_READ)?;
            let party_id = r.q_uuid_req("party_id")?;
            let items = rows(
                tx,
                Q_GET_PARTY.sql,
                Q_GET_PARTY.order,
                vec![s(r.entity().to_string()), s(party_id.to_string())],
            )
            .await?;
            let mut item = items.into_iter().next().map(with_derived_party_facts);
            if let Some(row) = item.as_mut() {
                // A merged-away party lists no duplicates; others show who they look like.
                let merged = row.get("merged_into").is_some_and(|m| !m.is_null());
                row["duplicates"] = if merged {
                    json!([])
                } else {
                    duplicates_json(tx, r.entity(), party_id).await?
                };
            }
            wire::found(item)
        })
    })
    .await
}

/// Adds what Postgres cannot compute: for each GSTIN its state and PAN, and the
/// record's warnings (spec party-item-data 2.3, 2.4). Pure over the row.
pub fn with_derived_party_facts(mut row: Value) -> Value {
    use crate::finance::commercial::master_data::validate as v;
    let mut facts = v::PartyFacts {
        tax_treatment: row
            .get("tax_treatment")
            .and_then(Value::as_str)
            .map(str::to_string),
        ..Default::default()
    };
    if let Some(ids) = row.get_mut("tax_identities").and_then(Value::as_array_mut) {
        for id in ids.iter_mut() {
            let field = |k: &str| id.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let (j, t, val) = (
                field("jurisdiction"),
                field("identity_type"),
                field("identity_value"),
            );
            if j == "IN" && t.eq_ignore_ascii_case("GSTIN") {
                if let Some((code, pan)) = v::gstin_parts(&val) {
                    id["state_code"] = json!(code);
                    id["state_name"] = json!(v::state_name(code));
                    id["pan"] = json!(pan);
                    id["checksum_valid"] = json!(true);
                } else {
                    id["checksum_valid"] = json!(false);
                }
            }
            facts.identities.push((j, t, val));
        }
    }
    if let Some(addrs) = row.get("addresses").and_then(Value::as_array) {
        for a in addrs {
            let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
            facts.addresses.push((
                s("address_id").unwrap_or_default(),
                s("country_code").unwrap_or_default(),
                s("region"),
            ));
        }
    }
    row["warnings"] =
        crate::finance::commercial::master_data::service::warnings_json(&v::warnings(&facts));
    row
}

fn duplicate_json(m: &crate::finance::commercial::master_data::DuplicateMatch) -> Value {
    json!({
        "party_id": m.party_id.to_string(),
        "display_name": m.display_name,
        "status": m.status.as_str(),
        "reasons": m.reasons,
        "email": m.email,
        "tax_id": m.tax_id,
        "row_version": m.row_version,
    })
}

/// Duplicate candidates of a stored party (spec party-item-data 3.3).
async fn duplicates_json(
    tx: &DatabaseTransaction,
    entity_id: uuid::Uuid,
    party_id: uuid::Uuid,
) -> Result<Value, ApiErr> {
    use crate::finance::commercial::master_data::parties as pd;
    let probe = pd::probe_of(tx, party_id).await?;
    let found = pd::find_duplicates(tx, entity_id, &probe, Some(party_id)).await?;
    Ok(Value::Array(found.iter().map(duplicate_json).collect()))
}

/// `commercial/find_party_duplicates` — parties that look like a draft
/// (`name`, `email`, `tax_id`), optionally excluding one (`exclude_party_id`).
/// Used by forms to warn before saving.
async fn find_party_duplicates(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PARTY_READ)?;
            use crate::finance::commercial::master_data::{parties as pd, validate};
            let probe = pd::DuplicateProbe {
                name: r.q_string("name")?,
                emails: r.q_string("email")?.into_iter().collect(),
                tax_ids: r
                    .q_string("tax_id")?
                    .map(|t| vec![validate::normalize_identity_value(&t)])
                    .unwrap_or_default(),
            };
            let exclude = r.q_uuid("exclude_party_id")?;
            let found = pd::find_duplicates(tx, r.entity(), &probe, exclude).await?;
            Ok(wire::paged(
                found.iter().map(duplicate_json).collect(),
                None,
            ))
        })
    })
    .await
}

/// `commercial/preview_party_import` — classify the rows of a CSV import
/// WITHOUT writing: `create`, `update` (with the fields that would change),
/// `duplicate` or `invalid`. A read, so it runs in a read-only transaction; the
/// parsed rows travel in a POST body because they do not fit a query string.
async fn preview_party_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    use crate::finance::commercial::master_data::import::{self, ImportRow, MAX_ROWS};
    // Held to a command's size, so whatever can be previewed can also be sent.
    let rows: Result<Vec<ImportRow>, ApiErr> = wire::json_body(&body, wire::MAX_BODY_BYTES)
        .map_err(|fault| {
            let reason = match fault {
                wire::BodyFault::TooLarge => "body_too_large",
                wire::BodyFault::Unreadable(_) => "expected_json",
            };
            ApiErr::invalid_field("body", reason)
        })
        .and_then(|v: Value| {
            let items = v
                .get("rows")
                .and_then(Value::as_array)
                .ok_or_else(|| ApiErr::invalid_field("rows", "expected_array"))?;
            if items.is_empty() || items.len() > MAX_ROWS {
                return Err(ApiErr::invalid_field("rows", "batch_size"));
            }
            items
                .iter()
                .map(ImportRow::from_json)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| ApiErr::invalid_field("rows", e))
        });
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return e.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move {
            need_any(r, PARTY_READ)?;
            let items = import::preview(tx, r.entity(), &rows).await?;
            let count = |action: &str| items.iter().filter(|i| i.action == action).count();
            Ok(json!({
                "items": items.iter().map(import::PreviewItem::to_json).collect::<Vec<_>>(),
                "counts": {
                    "create": count("create"),
                    "update": count("update"),
                    "duplicate": count("duplicate"),
                    "invalid": count("invalid"),
                },
            }))
        })
    })
    .await
}

/// `commercial/list_beneficiaries` — a party's payee bank records, masked. The
/// sealed reference and detail hash are never returned.
async fn list_beneficiaries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PARTY_READ)?;
            let party_id = r.q_uuid_req("party_id")?;
            let status = one_of(r.q_string("status")?, "status", &["ACTIVE", "RETIRED"])?;
            let items = rows(
                tx,
                Q_LIST_BENEFICIARIES.sql,
                Q_LIST_BENEFICIARIES.order,
                vec![
                    s(r.entity().to_string()),
                    s(party_id.to_string()),
                    opt(status),
                ],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `commercial/list_payment_terms`.
async fn list_payment_terms(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PARTY_READ)?;
            let items = rows(
                tx,
                Q_LIST_PAYMENT_TERMS.sql,
                Q_LIST_PAYMENT_TERMS.order,
                vec![s(r.entity().to_string())],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// commercial: documents
// ---------------------------------------------------------------------------

const DOC_READ: &[&str] = &[
    cap::PARTY_READ,
    cap::INVOICE_DRAFT,
    cap::BILL_DRAFT,
    cap::REPORT_EXPORT,
];

/// `commercial/list_headers` — documents by kind, status (DRAFT included),
/// party, date range and text. A draft has zero header totals until issue, so
/// `lines_gross_total` (the sum of its calculated lines) is returned too.
async fn list_headers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let kind = one_of(
                r.q_string("kind")?,
                "kind",
                &["INVOICE", "BILL", "QUOTE", "CREDIT_NOTE", "DEBIT_NOTE"],
            )?;
            let status = one_of(
                r.q_string("status")?,
                "status",
                &["DRAFT", "ISSUED", "VOID"],
            )?;
            let party = uuid_text(r.q_uuid("party_id")?);
            let from = r.q_naive_date("from")?.map(|d| d.to_string());
            let to = r.q_naive_date("to")?.map(|d| d.to_string());
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(kind),
                opt(status),
                opt(party),
                opt(from),
                opt(to),
                opt(pattern),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_HEADERS.sql, Q_LIST_HEADERS.order, params).await?;
            Ok(finish(items, limit, &["created_at", "header_id"]))
        })
    })
    .await
}

/// `commercial/preview_totals` — the shared calculator over a draft's current
/// lines (what issue would freeze), with no writes. Money is exact text.
async fn preview_totals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let header_id = r.q_uuid_req("header_id")?;
            let (calc, tax) = crate::finance::commercial::documents::drafts::preview_with_tax(
                tx, r.ctx, &header_id,
            )
            .await
            .map_err(ApiErr::from)?;
            let m = |d: &rust_decimal::Decimal| crate::render::format_money(d);
            let lines: Vec<Value> = calc
                .lines
                .iter()
                .map(|l| {
                    let mut line = json!({
                        "line_key": l.line_key,
                        "extended": m(&l.extended),
                        "line_discount": m(&l.line_discount),
                        "doc_discount_share": m(&l.doc_discount_share),
                        "tax_base": m(&l.tax_base),
                        "net": m(&l.net),
                        "tax": m(&l.tax),
                        "gross": m(&l.gross),
                        // `REVERSE_CHARGE`: the components are tax the
                        // business assesses on itself (`self_assessed`), owed
                        // to the tax authority and in neither `tax` nor
                        // `gross`.
                        "charge_basis": l.charge_basis.as_str(),
                        "self_assessed": m(&l.self_assessed),
                        "tax_code": l.tax_code,
                        "components": l.components.iter().map(|c| json!({
                            "name": c.name,
                            "rate": c.rate,
                            "account_number": c.account_number,
                            "tax_amount": m(&c.tax_amount),
                        })).collect::<Vec<_>>(),
                    });
                    // What was settled for the line (source, determined code,
                    // reason, place of supply, candidates, `stale`), keyed by
                    // the same line key.
                    if let (Some(Value::Object(extra)), Value::Object(map)) =
                        (tax.lines.get(&l.line_key), &mut line)
                    {
                        map.extend(extra.clone());
                    }
                    line
                })
                .collect();
            Ok(json!({
                "header_id": header_id.to_string(),
                "tax": tax.header,
                "lines": lines,
                "extended_total": m(&calc.extended_total),
                "discount_total": m(&calc.discount_total),
                "net_total": m(&calc.net_total),
                "tax_total": m(&calc.tax_total),
                "gross_total": m(&calc.gross_total),
                "self_assessed_total": m(&calc.self_assessed_total),
                "residual_net": m(&calc.residual_net),
            }))
        })
    })
    .await
}

/// `commercial/list_catalog_items` — the document-side item catalogue.
async fn list_catalog_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let status = one_of(
                r.q_string("status")?,
                "status",
                &["ACTIVE", "INACTIVE", "ANY"],
            )?
            .unwrap_or_else(|| "ACTIVE".to_string());
            let status = (status != "ANY").then_some(status);
            let kind = one_of(r.q_string("item_kind")?, "item_kind", &["GOOD", "SERVICE"])?;
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(status),
                opt(kind),
                opt(pattern),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(
                tx,
                Q_LIST_CATALOG_ITEMS.sql,
                Q_LIST_CATALOG_ITEMS.order,
                params,
            )
            .await?;
            Ok(finish(items, limit, &["sku", "catalog_item_id"]))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// banking
// ---------------------------------------------------------------------------

const BANK_READ: &[&str] = &[
    cap::BANK_IMPORT,
    cap::BANK_MATCH,
    cap::REPORT_EXPORT,
    cap::AUDIT_READ,
];

const BANK_ACCOUNT_COLUMNS: &str = r#"
SELECT bank_account_id::text AS bank_account_id, party_id::text AS party_id,
       account_key, display_name, institution, currency::text AS currency,
       external_ref_masked, connector, posting_role,
       ledger_account_id::text AS ledger_account_id,
       clearing_account_id::text AS clearing_account_id,
       (secret_ref IS NOT NULL) AS bank_details_stored,
       status, opened_at, closed_at, row_version
FROM bank_accounts
"#;

/// `banking/list_accounts` — registered bank and cash accounts with their
/// `row_version`, which `banking.account.update` needs and nothing else exposes.
async fn list_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, BANK_READ)?;
            let status = one_of(r.q_string("status")?, "status", &["ACTIVE", "CLOSED"])?;
            let sql = format!(
                "{BANK_ACCOUNT_COLUMNS} WHERE entity_id = $1::uuid AND ($2::text IS NULL OR status = $2::text)"
            );
            let items = rows(
                tx,
                &sql,
                "display_name, bank_account_id",
                vec![s(r.entity().to_string()), opt(status)],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `banking/get_account`.
async fn get_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, BANK_READ)?;
            let id = r.q_uuid_req("bank_account_id")?;
            let sql = format!(
                "{BANK_ACCOUNT_COLUMNS} WHERE entity_id = $1::uuid AND bank_account_id = $2::uuid"
            );
            let items = rows(
                tx,
                &sql,
                "bank_account_id",
                vec![s(r.entity().to_string()), s(id.to_string())],
            )
            .await?;
            wire::found(items.into_iter().next())
        })
    })
    .await
}

/// `banking/list_staged_rows` — what a parse produced, before commit, so an
/// import can be reviewed (parsed, malformed, duplicate) first.
async fn list_staged_rows(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::BANK_IMPORT, cap::BANK_MATCH])?;
            let import_id = r.q_uuid_req("import_id")?;
            let status = one_of(
                r.q_string("status")?,
                "status",
                &["PARSED", "MALFORMED", "COMMITTED", "DUPLICATE"],
            )?;
            let limit = r.limit(100)?;
            // The cursor is the one `finish` made, not a bare row number.
            let after_index = decode_cursor(r.cursor()?, 1)?
                .map(|parts| parts[0].parse::<i64>())
                .transpose()
                .map_err(|_| ApiErr::invalid_field("cursor", "invalid"))?;
            let items = rows(
                tx,
                Q_LIST_STAGED_ROWS.sql,
                Q_LIST_STAGED_ROWS.order,
                vec![
                    s(r.entity().to_string()),
                    s(import_id.to_string()),
                    opt(status),
                    DbValue::BigInt(after_index),
                    DbValue::BigInt(Some(limit + 1)),
                ],
            )
            .await?;
            Ok(finish(items, limit, &["row_index"]))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// expenses
// ---------------------------------------------------------------------------

/// `expenses/list_claims` — claims by lifecycle and claimant.
async fn list_claims(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::PARTY_READ, cap::BILL_DRAFT, cap::BILL_APPROVE])?;
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &[
                    "DRAFT",
                    "SUBMITTED",
                    "APPROVED",
                    "REJECTED",
                    "POSTED",
                    "VOIDED",
                    "CANCELLED",
                    "DUPLICATE",
                ],
            )?;
            let employee = uuid_text(r.q_uuid("employee_party_id")?);
            let limit = r.limit(50)?;
            let sort = crate::api::v2::suite::sorting::chosen(
                crate::api::v2::suite::sorting::CLAIMS,
                r.q_string("sort")?,
                r.q_string("direction")?,
            )?;
            let mut params = vec![s(r.entity().to_string()), opt(lifecycle), opt(employee)];
            if let Some(sort) = sort {
                params.extend(sort.cursor(r.cursor()?)?);
                params.push(DbValue::BigInt(Some(limit + 1)));
                let items = rows(tx, &sorted_claims_sql(&sort), SORTED_ORDER, params).await?;
                return Ok(sort.finish(items, limit, "claim_id"));
            }
            let after = decode_cursor(r.cursor()?, 2)?;
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_CLAIMS.sql, Q_LIST_CLAIMS.order, params).await?;
            Ok(finish(items, limit, &["created_at", "claim_id"]))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// inventory, projects, accounts
// ---------------------------------------------------------------------------

/// `inventory/list_items` — stock items with on-hand and reserved quantity.
async fn list_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(
                r,
                &[
                    cap::PARTY_READ,
                    cap::REPORT_EXPORT,
                    cap::INVOICE_DRAFT,
                    cap::BILL_DRAFT,
                ],
            )?;
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &["ACTIVE", "INACTIVE", "ANY"],
            )?
            .unwrap_or_else(|| "ACTIVE".to_string());
            let lifecycle = (lifecycle != "ANY").then_some(lifecycle);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![s(r.entity().to_string()), opt(lifecycle), opt(pattern)];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_ITEMS.sql, Q_LIST_ITEMS.order, params).await?;
            Ok(finish(items, limit, &["sku", "item_id"]))
        })
    })
    .await
}

/// Capabilities that may read the stock setup (warehouses, locations and the
/// account defaults): the same set as `inventory/list_items`.
const STOCK_SETUP_READ: &[&str] = &[
    cap::PARTY_READ,
    cap::REPORT_EXPORT,
    cap::INVOICE_DRAFT,
    cap::BILL_DRAFT,
];

/// `inventory/list_warehouses` — the entity's warehouses by code and name with
/// location count and on-hand value. `lifecycle` is `ACTIVE`, `INACTIVE` or
/// `ANY` (the default, so an inactive warehouse stays visible by its status).
async fn list_warehouses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, STOCK_SETUP_READ)?;
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &["ACTIVE", "INACTIVE", "ANY"],
            )?
            .filter(|l| l.as_str() != "ANY");
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![s(r.entity().to_string()), opt(lifecycle)];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_WAREHOUSES.sql, Q_LIST_WAREHOUSES.order, params).await?;
            Ok(finish(items, limit, &["code", "warehouse_id"]))
        })
    })
    .await
}

/// `inventory/list_locations` — the entity's locations, or one warehouse's
/// when `warehouse_id` is given, each with its warehouse's code and name.
async fn list_locations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, STOCK_SETUP_READ)?;
            let warehouse = uuid_text(r.q_uuid("warehouse_id")?);
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &["ACTIVE", "INACTIVE", "ANY"],
            )?
            .filter(|l| l.as_str() != "ANY");
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 3)?;
            let mut params = vec![s(r.entity().to_string()), opt(warehouse), opt(lifecycle)];
            params.extend(cursor_values(&after, 3));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_LOCATIONS.sql, Q_LIST_LOCATIONS.order, params).await?;
            Ok(finish(
                items,
                limit,
                &["warehouse_code", "code", "location_id"],
            ))
        })
    })
    .await
}

/// `inventory/stock_defaults` — what the stock setup screens prefill for the
/// scoped book: the account each of the four stock roles resolves to
/// (`null` when the role is unmapped — nothing is ever guessed) and the active
/// costing policy (`null` before one is chosen).
async fn stock_defaults(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, STOCK_SETUP_READ)?;
            let book = r
                .book()
                .ok_or_else(|| ApiErr::invalid_field("book_id", "required"))?;
            stock_defaults_value(tx, r.entity(), book).await
        })
    })
    .await
}

/// The body of `inventory/stock_defaults` for one (entity, book). Each role
/// resolves through `account_roles::resolve_account` and nothing else, so an
/// unmapped role is `null` however an account in the chart happens to be named.
pub async fn stock_defaults_value(
    tx: &DatabaseTransaction,
    entity_id: uuid::Uuid,
    book_id: uuid::Uuid,
) -> Result<Value, ApiErr> {
    let mut accounts = Map::new();
    for role in AccountRole::STOCK_ROLES {
        let resolved = account_roles::resolve_account(tx, book_id, role, None).await?;
        let account = match resolved {
            Some(id) => rows(
                tx,
                Q_STOCK_ACCOUNT.sql,
                Q_STOCK_ACCOUNT.order,
                vec![s(id.to_string())],
            )
            .await?
            .into_iter()
            .next()
            .unwrap_or(Value::Null),
            None => Value::Null,
        };
        accounts.insert(role.as_str().to_lowercase(), account);
    }
    let policy = rows(
        tx,
        Q_STOCK_COSTING_POLICY.sql,
        Q_STOCK_COSTING_POLICY.order,
        vec![s(entity_id.to_string()), s(book_id.to_string())],
    )
    .await?
    .into_iter()
    .next()
    .unwrap_or(Value::Null);
    Ok(json!({
        "book_id": book_id.to_string(),
        "accounts": Value::Object(accounts),
        "costing_policy": policy,
    }))
}

// ---------------------------------------------------------------------------
// procurement
// ---------------------------------------------------------------------------

/// Capabilities that may read purchase orders and their receipts: the generated
/// `procurement/get_po` needs `party:read`, and the people who draft and approve
/// orders may read them too (the same set as `expenses/list_claims`).
const PURCHASING_READ: &[&str] = &[cap::PARTY_READ, cap::BILL_DRAFT, cap::BILL_APPROVE];

/// `procurement/list_pos` — purchase orders by lifecycle, vendor or text
/// (reference or vendor name), newest first. `po_id` narrows to one order, which
/// is how the order page gets its header with the vendor's name and progress.
async fn list_pos(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &[
                    "DRAFT",
                    "SUBMITTED",
                    "APPROVED",
                    "REJECTED",
                    "PARTIALLY_RECEIVED",
                    "RECEIVED",
                    "CLOSED",
                    "CANCELLED",
                ],
            )?;
            let party = uuid_text(r.q_uuid("party_id")?);
            let po = uuid_text(r.q_uuid("po_id")?);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(lifecycle),
                opt(party),
                opt(po),
                opt(pattern),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_POS.sql, Q_LIST_POS.order, params).await?;
            Ok(finish(items, limit, &["created_at", "po_id"]))
        })
    })
    .await
}

/// `procurement/list_po_lines` — the lines of one purchase order (`po_id` is
/// required), in line order, with exact quantities and prices. An order of
/// another entity has no lines here, the same as an unknown one.
async fn list_po_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let po = r.q_uuid_req("po_id")?;
            let limit = r.limit(200)?;
            let after = decode_cursor(r.cursor()?, 1)?;
            let mut params = vec![s(r.entity().to_string()), s(po.to_string())];
            params.extend(cursor_values(&after, 1));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_PO_LINES.sql, Q_LIST_PO_LINES.order, params).await?;
            Ok(finish(items, limit, &["seq"]))
        })
    })
    .await
}

/// `procurement/list_receipts` — receipt, acceptance and return documents of
/// one order (`po_id`) or of a date range (`from`, `to` on the document date),
/// optionally one `doc_kind`, newest first. `stocked` says whether the receipt's
/// stock lines have been put into stock.
async fn list_receipts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let po = uuid_text(r.q_uuid("po_id")?);
            let from = r.q_naive_date("from")?.map(|d| d.to_string());
            let to = r.q_naive_date("to")?.map(|d| d.to_string());
            let kind = one_of(r.q_string("doc_kind")?, "doc_kind", &["RECEIPT", "RETURN"])?;
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(po),
                opt(from),
                opt(to),
                opt(kind),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_RECEIPTS.sql, Q_LIST_RECEIPTS.order, params).await?;
            Ok(finish(items, limit, &["doc_date", "receipt_id"]))
        })
    })
    .await
}

/// `procurement/list_receipt_lines` — the posted receipt lines of one order
/// (`po_id` is required) that can fund a bill, oldest first, with what has been
/// matched already and what is free.
async fn list_receipt_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let po = r.q_uuid_req("po_id")?;
            let limit = r.limit(200)?;
            let after = decode_cursor(r.cursor()?, 3)?;
            let mut params = vec![s(r.entity().to_string()), s(po.to_string())];
            params.extend(cursor_values(&after, 3));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(
                tx,
                Q_LIST_RECEIPT_LINES.sql,
                Q_LIST_RECEIPT_LINES.order,
                params,
            )
            .await?;
            Ok(finish(items, limit, &["doc_date", "receipt_id", "seq"]))
        })
    })
    .await
}

/// `procurement/list_matches` — bill matches, newest first, by `bill_id`,
/// `po_id` or `status`.
async fn list_matches(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let bill = uuid_text(r.q_uuid("bill_id")?);
            let po = uuid_text(r.q_uuid("po_id")?);
            let status = one_of(
                r.q_string("status")?,
                "status",
                &["PENDING_TOLERANCE", "APPLIED", "REJECTED"],
            )?;
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![s(r.entity().to_string()), opt(bill), opt(po), opt(status)];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_MATCHES.sql, Q_LIST_MATCHES.order, params).await?;
            Ok(finish(items, limit, &["created_at", "match_id"]))
        })
    })
    .await
}

/// `procurement/list_match_lines` — the lines of one match (`match_id` is
/// required), in line order. A match of another entity has no lines here, the
/// same as an unknown one.
async fn list_match_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let matched = r.q_uuid_req("match_id")?;
            let limit = r.limit(200)?;
            let after = decode_cursor(r.cursor()?, 1)?;
            let mut params = vec![s(r.entity().to_string()), s(matched.to_string())];
            params.extend(cursor_values(&after, 1));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_MATCH_LINES.sql, Q_LIST_MATCH_LINES.order, params).await?;
            Ok(finish(items, limit, &["seq"]))
        })
    })
    .await
}

/// `procurement/match_policy` — the tolerance a bill match is judged by in the
/// scoped book (or the given `book_id`). `{policy: null}` when none is set.
async fn match_policy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let book = uuid_text(r.q_uuid("book_id")?.or_else(|| r.ctx.book_id()));
            let params = vec![s(r.entity().to_string()), opt(book)];
            let mut found = rows(tx, Q_MATCH_POLICY.sql, Q_MATCH_POLICY.order, params).await?;
            Ok(json!({ "policy": found.pop() }))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// sales
// ---------------------------------------------------------------------------

/// Capabilities that may read sales orders: the people who draft and issue
/// invoices, and anyone who can read parties.
const SALES_READ: &[&str] = &[cap::PARTY_READ, cap::INVOICE_DRAFT, cap::INVOICE_ISSUE];

/// The most lines an order can carry, read in one page.
const ORDER_LINES_PAGE: i64 = crate::finance::sales::orders::MAX_LINES as i64;

/// `sales/list_orders` — sales orders by lifecycle, customer or text (number,
/// reference or customer name), newest first. `sales_order_id` narrows to one.
async fn list_orders(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SALES_READ)?;
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &[
                    "DRAFT",
                    "CONFIRMED",
                    "PARTIALLY_DELIVERED",
                    "DELIVERED",
                    "CLOSED",
                    "CANCELLED",
                ],
            )?;
            let party = uuid_text(r.q_uuid("party_id")?);
            let order = uuid_text(r.q_uuid("sales_order_id")?);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(lifecycle),
                opt(party),
                opt(order),
                opt(pattern),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_ORDERS.sql, Q_LIST_ORDERS.order, params).await?;
            Ok(finish(items, limit, &["created_at", "sales_order_id"]))
        })
    })
    .await
}

/// `sales/get_order` — one order (`sales_order_id` is required) with its lines.
/// An order of another entity is not found, the same as an unknown one.
async fn get_order(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SALES_READ)?;
            let order = r.q_uuid_req("sales_order_id")?;
            let header_params = vec![
                s(r.entity().to_string()),
                opt(None),
                opt(None),
                opt(Some(order.to_string())),
                opt(None),
                opt(None),
                opt(None),
                DbValue::BigInt(Some(1)),
            ];
            let found = rows(tx, Q_LIST_ORDERS.sql, Q_LIST_ORDERS.order, header_params).await?;
            let mut item = found.into_iter().next();
            if let Some(header) = item.as_mut() {
                let line_params = vec![
                    s(r.entity().to_string()),
                    s(order.to_string()),
                    opt(None),
                    DbValue::BigInt(Some(ORDER_LINES_PAGE)),
                ];
                header["lines"] = Value::Array(
                    rows(
                        tx,
                        Q_LIST_ORDER_LINES.sql,
                        Q_LIST_ORDER_LINES.order,
                        line_params,
                    )
                    .await?,
                );
            }
            wire::found(item)
        })
    })
    .await
}

/// The most lines one delivery carries: an order's own limit.
const DELIVERY_LINES_PAGE: i64 = crate::finance::sales::orders::MAX_LINES as i64;

/// `sales/list_deliveries` — deliveries and delivery returns, newest first, by
/// order or invoice (`header_id`), kind (`DELIVERY` or `RETURN`) and delivery date range.
/// `delivery_id` narrows to one.
async fn list_deliveries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SALES_READ)?;
            let order = r.q_uuid("sales_order_id")?;
            let invoice = r.q_uuid("header_id")?;
            if order.is_some() && invoice.is_some() {
                return Err(ApiErr::invalid_field(
                    "header_id",
                    "exclusive_with_sales_order_id",
                ));
            }
            let owner = uuid_text(order.or(invoice));
            let kind = one_of(r.q_string("doc_kind")?, "doc_kind", &["DELIVERY", "RETURN"])?;
            let delivery = uuid_text(r.q_uuid("delivery_id")?);
            let from = r.q_date("from")?.map(|d| d.to_db_string());
            let to = r.q_date("to")?.map(|d| d.to_db_string());
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(owner),
                opt(kind),
                opt(delivery),
                opt(from),
                opt(to),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_DELIVERIES.sql, Q_LIST_DELIVERIES.order, params).await?;
            Ok(finish(items, limit, &["created_at", "delivery_id"]))
        })
    })
    .await
}

/// `sales/get_delivery` — one delivery or return (`delivery_id` is required)
/// with its lines. One of another entity is not found, the same as an unknown
/// one.
async fn get_delivery(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SALES_READ)?;
            let delivery = r.q_uuid_req("delivery_id")?;
            let header_params = vec![
                s(r.entity().to_string()),
                opt(None),
                opt(None),
                opt(Some(delivery.to_string())),
                opt(None),
                opt(None),
                opt(None),
                opt(None),
                DbValue::BigInt(Some(1)),
            ];
            let found = rows(
                tx,
                Q_LIST_DELIVERIES.sql,
                Q_LIST_DELIVERIES.order,
                header_params,
            )
            .await?;
            let mut item = found.into_iter().next();
            if let Some(header) = item.as_mut() {
                let line_params = vec![
                    s(r.entity().to_string()),
                    s(delivery.to_string()),
                    opt(None),
                    DbValue::BigInt(Some(DELIVERY_LINES_PAGE)),
                ];
                header["lines"] = Value::Array(
                    rows(
                        tx,
                        Q_LIST_DELIVERY_LINES.sql,
                        Q_LIST_DELIVERY_LINES.order,
                        line_params,
                    )
                    .await?,
                );
            }
            wire::found(item)
        })
    })
    .await
}

/// `sales/invoice_fulfilment` — where delivering one issued invoice stands
/// (`header_id` is required): its fulfilment state and version and the
/// stock-linked lines a fulfil call can deliver, each with what was invoiced,
/// delivered, returned and is still to deliver. An invoice of another entity,
/// a draft and an unknown id are all not found.
async fn invoice_fulfilment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SALES_READ)?;
            let header_id = r.q_uuid_req("header_id")?;
            let params = vec![s(r.entity().to_string()), s(header_id.to_string())];
            let found = rows(
                tx,
                Q_INVOICE_FULFILMENT.sql,
                Q_INVOICE_FULFILMENT.order,
                params.clone(),
            )
            .await?;
            let mut item = found.into_iter().next();
            if let Some(header) = item.as_mut() {
                header["lines"] = Value::Array(
                    rows(
                        tx,
                        Q_INVOICE_FULFILMENT_LINES.sql,
                        Q_INVOICE_FULFILMENT_LINES.order,
                        params,
                    )
                    .await?,
                );
            }
            wire::found(item)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// turnaround (S10)
// ---------------------------------------------------------------------------

/// A quantity as plain decimal text with no trailing zeros.
fn qty_json(value: &rust_decimal::Decimal) -> Value {
    Value::String(turnaround_data::qty_text(value))
}

fn money_json(value: &rust_decimal::Decimal) -> Value {
    Value::String(crate::render::format_money(value))
}

fn opt_qty_json(value: &Option<rust_decimal::Decimal>) -> Value {
    value.as_ref().map_or(Value::Null, qty_json)
}

fn buckets_json(aged: &turnaround::Aged) -> Value {
    Value::Array(
        turnaround::BUCKET_LABELS
            .iter()
            .enumerate()
            .map(|(i, label)| {
                json!({
                    "label": label,
                    "qty": qty_json(&aged.qty[i]),
                    "value": money_json(&aged.value[i]),
                })
            })
            .collect(),
    )
}

fn cycle_stats_json(stats: &turnaround::CycleStats) -> Value {
    json!({
        "count": stats.count,
        "average_days": stats.average.to_string(),
        "median_days": stats.median.to_string(),
        "slowest_days": stats.slowest,
    })
}

fn cycle_json(report: &turnaround_data::CycleReport) -> Value {
    let groups: Vec<Value> = report
        .groups
        .iter()
        .map(|g| {
            let mut group = cycle_stats_json(&g.stats);
            group["item_id"] = uuid_text(g.item_id).map_or(Value::Null, Value::String);
            group["sku"] = g.sku.clone().map_or(Value::Null, Value::String);
            group["item_name"] = g.item_name.clone().map_or(Value::Null, Value::String);
            group["declared_lead_time_min_days"] = json!(g.declared_lead_time_min_days);
            group["declared_lead_time_max_days"] = json!(g.declared_lead_time_max_days);
            group
        })
        .collect();
    json!({
        "from": report.from.to_string(),
        "to": report.to.to_string(),
        "status": if report.overall.is_some() { "ok" } else { "not_enough_activity" },
        "overall": report.overall.as_ref().map(cycle_stats_json),
        "groups": groups,
    })
}

/// `inventory/reorder_suggestions` — every reorder rule of the entity judged
/// against stock, orders and sales demand (optionally of one `warehouse_id` or
/// `item_id`). `due_only` (default true) keeps the rules at or below their
/// reorder point. Rules whose open orders are in a unit with no conversion are
/// listed under `exceptions`, never skipped.
async fn reorder_suggestions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, STOCK_SETUP_READ)?;
            let warehouse = r.q_uuid("warehouse_id")?;
            let item = r.q_uuid("item_id")?;
            let due_only = r.q_bool("due_only")?.unwrap_or(true);
            let entity = r.entity();
            let report =
                turnaround_data::reorder_report(tx, &entity, warehouse.as_ref(), item.as_ref())
                    .await?;
            let items: Vec<Value> = report
                .lines
                .iter()
                .filter(|l| !due_only || l.suggested_qty.is_some())
                .map(|l| {
                    json!({
                        "item_id": l.item_id.to_string(),
                        "sku": l.sku,
                        "item_name": l.item_name,
                        "warehouse_id": l.warehouse_id.to_string(),
                        "warehouse_code": l.warehouse_code,
                        "warehouse_name": l.warehouse_name,
                        "uom": l.uom,
                        "reorder_point": qty_json(&l.reorder_point),
                        "reorder_qty": qty_json(&l.reorder_qty),
                        "lead_time_days": l.lead_time_days,
                        "rule_version": l.rule_version,
                        "preferred_vendor_party_id": uuid_text(l.preferred_vendor_party_id),
                        "vendor_name": l.vendor_name,
                        "on_hand": qty_json(&l.physical),
                        "reserved": qty_json(&l.reserved),
                        "on_order": qty_json(&l.on_order),
                        "open_demand": qty_json(&l.open_demand),
                        "projected": qty_json(&l.projected),
                        "due": l.suggested_qty.is_some(),
                        "suggested_qty": opt_qty_json(&l.suggested_qty),
                        "last_price": l.last_price.as_ref().map_or(Value::Null, money_json),
                        "currency": l.currency,
                        "price_po_ref": l.price_po_ref,
                    })
                })
                .collect();
            let exceptions: Vec<Value> = report
                .exceptions
                .iter()
                .map(|e| {
                    json!({
                        "item_id": e.item_id.to_string(),
                        "sku": e.sku,
                        "item_name": e.item_name,
                        "warehouse_id": e.warehouse_id.to_string(),
                        "warehouse_code": e.warehouse_code,
                        "warehouse_name": e.warehouse_name,
                        "reason": e.reason,
                        "units": e.units,
                    })
                })
                .collect();
            Ok(json!({ "items": items, "exceptions": exceptions }))
        })
    })
    .await
}

/// `inventory/turnaround` — cost of goods sold, stock turns and days on hand
/// for `from` to `to` (both required, both days included), optionally of one
/// `item_id` or `warehouse_id`. Computed from the movement spine. A measure that
/// cannot be stated reads `null` with `status` `not_enough_activity`.
async fn turnaround_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, STOCK_SETUP_READ)?;
            let from = r.q_naive_date_req("from")?;
            let to = r.q_naive_date_req("to")?;
            let item = r.q_uuid("item_id")?;
            let warehouse = r.q_uuid("warehouse_id")?;
            let entity = r.entity();
            let f = turnaround_data::turnaround(
                tx,
                &entity,
                from,
                to,
                item.as_ref(),
                warehouse.as_ref(),
            )
            .await?;
            Ok(json!({
                "from": f.from.to_string(),
                "to": f.to.to_string(),
                "days": f.days,
                "cogs": money_json(&f.cogs),
                "opening_value": money_json(&f.opening_value),
                "closing_value": money_json(&f.closing_value),
                "average_value": money_json(&f.average_value),
                "turns": f.turns.map(|t| t.to_string()),
                "days_on_hand": f.days_on_hand.map(|d| d.to_string()),
                "status": if f.turns.is_some() { "ok" } else { "not_enough_activity" },
            }))
        })
    })
    .await
}

/// The most item rows `inventory/stock_aging` returns; the bucket totals always
/// cover every row.
const AGING_ROWS_DEFAULT: i64 = 100;

/// `inventory/stock_aging` — the stock on hand by age (0-30, 31-60, 61-90,
/// 91-180, over 180 days), per item and warehouse and in total, optionally of
/// one `item_id` or `warehouse_id`. Under weighted-average costing the stock on
/// hand is assigned to the most recent receipts first.
async fn stock_aging(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, STOCK_SETUP_READ)?;
            let item = r.q_uuid("item_id")?;
            let warehouse = r.q_uuid("warehouse_id")?;
            let limit = r.limit(AGING_ROWS_DEFAULT)?;
            let entity = r.entity();
            let today = crate::finance::clock::today(tx, &entity)
                .await
                .map_err(storage)?;
            let report =
                turnaround_data::stock_aging(tx, &entity, today, item.as_ref(), warehouse.as_ref())
                    .await?;
            let row_count = report.rows.len();
            let rows: Vec<Value> = report
                .rows
                .iter()
                .take(limit.max(0) as usize)
                .map(|row| {
                    json!({
                        "item_id": row.item_id.to_string(),
                        "sku": row.sku,
                        "item_name": row.item_name,
                        "uom": row.uom,
                        "warehouse_id": row.warehouse_id.to_string(),
                        "warehouse_code": row.warehouse_code,
                        "warehouse_name": row.warehouse_name,
                        "qty_on_hand": qty_json(&row.qty_on_hand),
                        "value_on_hand": money_json(&row.value_on_hand),
                        "buckets": buckets_json(&row.aged),
                    })
                })
                .collect();
            Ok(json!({
                "as_of": report.as_of.to_string(),
                "buckets": buckets_json(&report.totals),
                "row_count": row_count,
                "truncated": row_count > rows.len(),
                "rows": rows,
            }))
        })
    })
    .await
}

/// `sales/order_cycle` — days from sales-order date to the delivery that
/// completed each line, for the lines completed from `from` to `to`, overall and
/// per stock item; optionally of one `item_id` or delivery `warehouse_id`.
async fn order_cycle(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SALES_READ)?;
            let from = r.q_naive_date_req("from")?;
            let to = r.q_naive_date_req("to")?;
            let item = r.q_uuid("item_id")?;
            let warehouse = r.q_uuid("warehouse_id")?;
            let entity = r.entity();
            let report = turnaround_data::order_cycle(
                tx,
                &entity,
                from,
                to,
                item.as_ref(),
                warehouse.as_ref(),
            )
            .await?;
            Ok(cycle_json(&report))
        })
    })
    .await
}

/// `procurement/po_cycle` — days from purchase-order approval to the receipt
/// that completed each line, for the lines completed from `from` to `to`,
/// overall and per stock item with the lead time its reorder rules declare;
/// optionally of one `item_id` or receiving `warehouse_id`.
async fn po_cycle(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PURCHASING_READ)?;
            let from = r.q_naive_date_req("from")?;
            let to = r.q_naive_date_req("to")?;
            let item = r.q_uuid("item_id")?;
            let warehouse = r.q_uuid("warehouse_id")?;
            let entity = r.entity();
            let report =
                turnaround_data::po_cycle(tx, &entity, from, to, item.as_ref(), warehouse.as_ref())
                    .await?;
            Ok(cycle_json(&report))
        })
    })
    .await
}

/// `projects/list_projects`. A RESTRICTED project is listed only for callers
/// holding `audit:read`.
async fn list_projects(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::PARTY_READ, cap::AUDIT_READ, cap::REPORT_EXPORT])?;
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &["DRAFT", "ACTIVE", "ON_HOLD", "CLOSED", "CANCELLED"],
            )?;
            let customer = uuid_text(r.q_uuid("customer_party_id")?);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let may_see_restricted = r.ctx.has_capability(cap::AUDIT_READ);
            let mut params = vec![
                s(r.entity().to_string()),
                opt(lifecycle),
                opt(customer),
                opt(pattern),
                DbValue::Bool(Some(may_see_restricted)),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_PROJECTS.sql, Q_LIST_PROJECTS.order, params).await?;
            Ok(finish(items, limit, &["code", "project_id"]))
        })
    })
    .await
}

/// `projects/list_recurring_templates` — recurring invoices, newest first, with
/// the amount and lines of the version in force.
async fn list_recurring_templates(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let kind = one_of(r.q_string("kind")?, "kind", &["INVOICE", "BILL"])?;
            let lifecycle = one_of(
                r.q_string("lifecycle")?,
                "lifecycle",
                &["ACTIVE", "SUSPENDED", "CANCELLED", "COMPLETED"],
            )?;
            let party = uuid_text(r.q_uuid("party_id")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(kind),
                opt(lifecycle),
                opt(party),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let q = &Q_LIST_RECURRING_TEMPLATES;
            let items = rows(tx, q.sql, q.order, params).await?;
            Ok(finish(items, limit, &["created_at", "template_id"]))
        })
    })
    .await
}

/// `projects/list_recurring_occurrences?template_id=` — what a recurring
/// invoice has generated, latest period first.
async fn list_recurring_occurrences(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let template = r.q_uuid_req("template_id")?;
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 1)?;
            let mut params = vec![s(r.entity().to_string()), s(template.to_string())];
            params.extend(cursor_values(&after, 1));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let q = &Q_LIST_RECURRING_OCCURRENCES;
            let items = rows(tx, q.sql, q.order, params).await?;
            Ok(finish(items, limit, &["occurrence_index"]))
        })
    })
    .await
}

/// `core/search_accounts` — chart-of-accounts picker with text and type filters
/// (`core/accounts` has neither). Balances are not returned.
async fn search_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(
                r,
                &[
                    cap::PARTY_READ,
                    cap::JOURNAL_POST,
                    cap::REPORT_EXPORT,
                    cap::INVOICE_DRAFT,
                    cap::BILL_DRAFT,
                    cap::BANK_IMPORT,
                ],
            )?;
            let account_type = r.q_string("account_type")?;
            let active = r.q_bool("active")?.unwrap_or(true);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![opt(account_type), DbValue::Bool(Some(active)), opt(pattern)];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_SEARCH_ACCOUNTS.sql, Q_SEARCH_ACCOUNTS.order, params).await?;
            Ok(finish(items, limit, &["account_number", "id"]))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// standard layout (spec `standard-layout`, B1-B9)
// ---------------------------------------------------------------------------

/// The workspace's today, in its accounting time zone.
async fn workspace_today(r: &ReadCtx<'_>, tx: &DatabaseTransaction) -> Result<String, ApiErr> {
    let clock = crate::finance::reporting::coming_up::clock(tx, r.ctx)
        .await
        .map_err(ApiErr::from)?;
    Ok(clock.today.to_string())
}

/// `banking/account_summaries`.
async fn account_summaries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, BANK_READ)?;
            let items = rows(
                tx,
                Q_ACCOUNT_SUMMARIES.sql,
                Q_ACCOUNT_SUMMARIES.order,
                vec![s(r.entity().to_string())],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `banking/review_queue` — lines awaiting review, newest first. Each carries
/// `rule_suggestion` (the bank rule that wins it, or null) and
/// `payment_suggestions` (the exported payments it could confirm, best first).
async fn review_queue(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, BANK_READ)?;
            let account = uuid_text(r.q_uuid("bank_account_id")?);
            let limit = r.limit(50)?;
            let sort = crate::api::v2::suite::sorting::chosen(
                crate::api::v2::suite::sorting::BANK_LINES,
                r.q_string("sort")?,
                r.q_string("direction")?,
            )?;
            let mut params = vec![s(r.entity().to_string()), opt(account)];
            let mut page = if let Some(sort) = sort {
                params.extend(sort.cursor(r.cursor()?)?);
                params.push(DbValue::BigInt(Some(limit + 1)));
                let items = rows(tx, &sorted_review_queue_sql(&sort), SORTED_ORDER, params).await?;
                sort.finish(items, limit, "bank_line_id")
            } else {
                let after = decode_cursor(r.cursor()?, 2)?;
                params.extend(cursor_values(&after, 2));
                params.push(DbValue::BigInt(Some(limit + 1)));
                let items = rows(
                    tx,
                    &review_queue_sql(),
                    "booking_date DESC, bank_line_id DESC",
                    params,
                )
                .await?;
                finish(items, limit, &["booking_date", "bank_line_id"])
            };
            if let Some(items) = page["items"].as_array_mut() {
                crate::finance::banking::rules::store::suggest(tx, r.entity(), items).await?;
                crate::finance::payment_runs::confirm::suggest(tx, r.entity(), items).await?;
            }
            Ok(page)
        })
    })
    .await
}

/// `banking/list_rules` — the workspace's bank rules, active ones first in
/// priority order.
async fn list_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, BANK_READ)?;
            let status = one_of(r.q_string("status")?, "status", &["ACTIVE", "ARCHIVED"])?;
            let items = rows(
                tx,
                &crate::finance::banking::rules::store::list_sql(),
                crate::finance::banking::rules::store::LIST_ORDER,
                vec![s(r.entity().to_string()), opt(status), opt(None)],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `banking/preview_rules` — which lines awaiting review the rules match, and
/// which rule wins each. Reads only. `rule_id` keeps the lines that rule
/// matches; `candidate` (the body of `banking.rule.upsert`) tries a rule that
/// is not saved, in place of `rule_id` when both are given.
async fn preview_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, BANK_READ)?;
            let account = uuid_text(r.q_uuid("bank_account_id")?);
            let rule = r.q_uuid("rule_id")?;
            let candidate = r.q_json("candidate")?;
            let limit = r.limit(100)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![s(r.entity().to_string()), opt(account)];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let lines = rows(
                tx,
                Q_PREVIEW_RULE_LINES.sql,
                Q_PREVIEW_RULE_LINES.order,
                params,
            )
            .await?;
            let mut page = finish(lines, limit, &["booking_date", "bank_line_id"]);
            crate::api::v2::suite::bank_rules::preview(tx, r.ctx, rule, candidate, &mut page)
                .await?;
            Ok(page)
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// payment runs
// ---------------------------------------------------------------------------

const PAYMENT_RUN_READ: &[&str] = &[
    cap::PAYMENT_PREPARE,
    cap::PAYMENT_APPROVE,
    cap::PAYMENT_RELEASE,
    cap::PAYMENT_RECORD,
    cap::AUDIT_READ,
];

/// `payments/preview_vendor_advance` — the income tax a payment on account to a
/// vendor would withhold under `section`: `amount` is what the vendor gets.
async fn preview_vendor_advance(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PAYMENT_RUN_READ)?;
            let party = r.q_uuid_req("party_id")?;
            let section = r.q_string_req("section")?;
            let currency = r.q_string_req("currency")?;
            let amount = wire::money_v(&Value::String(r.q_string_req("amount")?))
                .map_err(|e| e.field("amount"))?;
            let date = r.q_date_req("accounting_date")?;
            Ok(crate::finance::settlements::withholding::preview_advance(
                tx,
                &r.entity(),
                &party,
                &section,
                &currency,
                &date,
                amount,
            )
            .await?)
        })
    })
    .await
}

/// `commercial/issued_input_credit` — what became of the tax on each line of an
/// issued bill or debit note: claimed as credit or added to the cost, and why.
async fn issued_input_credit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let header = r.q_uuid_req("header_id")?;
            Ok(crate::finance::commercial::documents::input_credit::issued(
                tx,
                &r.entity(),
                &header,
            )
            .await?)
        })
    })
    .await
}

/// `payments/list_waiting` — payments sent to a bank in a file and not recorded
/// yet, oldest pay date first, each with the statement lines that could confirm
/// it (`bank_lines`, best first).
async fn list_waiting(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PAYMENT_RUN_READ)?;
            let account = uuid_text(r.q_uuid("bank_account_id")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![s(r.entity().to_string()), opt(account)];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(
                tx,
                crate::finance::payment_runs::store::WAITING,
                crate::finance::payment_runs::store::WAITING_ORDER,
                params,
            )
            .await?;
            let mut page = finish(items, limit, &["pay_date", "payment_run_line_id"]);
            if let Some(items) = page["items"].as_array_mut() {
                // What a statement says is the bank readers' to see.
                if need_any(r, BANK_READ).is_ok() {
                    crate::finance::payment_runs::confirm::suggest_lines(tx, r.entity(), items)
                        .await?;
                }
            }
            Ok(page)
        })
    })
    .await
}

/// `payments/run_candidates` — approved payments in no run, grouped by pay
/// date, bank account and currency, with totals per vendor and the reason
/// beside each payment that cannot go in a file.
async fn run_candidates(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PAYMENT_RUN_READ)?;
            let items = rows(
                tx,
                crate::finance::payment_runs::store::CANDIDATES,
                crate::finance::payment_runs::store::CANDIDATES_ORDER,
                vec![
                    s(r.entity().to_string()),
                    opt(None),
                    DbValue::BigInt(Some(crate::finance::payment_runs::store::MAX_CANDIDATES)),
                ],
            )
            .await?;
            let groups = crate::finance::payment_runs::store::grouped(items)?;
            Ok(json!({ "groups": groups }))
        })
    })
    .await
}

/// `payments/list_runs` — payment runs, newest first.
async fn list_runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PAYMENT_RUN_READ)?;
            let status = one_of(
                r.q_string("status")?,
                "status",
                &["DRAFT", "EXPORTED", "CLOSED", "CANCELLED"],
            )?;
            let items = rows(
                tx,
                crate::finance::payment_runs::store::RUNS,
                crate::finance::payment_runs::store::RUNS_ORDER,
                vec![s(r.entity().to_string()), opt(status), opt(None)],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `payments/get_run` — one run with its lines and totals per vendor. Account
/// numbers are the masked displays only.
async fn get_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, PAYMENT_RUN_READ)?;
            let id = r.q_uuid_req("run_id")?;
            Ok(crate::finance::payment_runs::store::shown(tx, r.entity(), id).await?)
        })
    })
    .await
}

const DOCUMENT_KINDS: &[&str] = &["INVOICE", "BILL", "QUOTE", "CREDIT_NOTE", "DEBIT_NOTE"];
const DISPLAY_STATUSES: &[&str] = &[
    "DRAFT",
    "AWAITING_APPROVAL",
    "AWAITING_PAYMENT",
    "OVERDUE",
    "PAID",
    "VOID",
    "ISSUED",
];

/// `commercial/list_with_status`.
async fn list_with_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let kind = one_of(r.q_string("kind")?, "kind", DOCUMENT_KINDS)?;
            let bucket = one_of(r.q_string("bucket")?, "bucket", DISPLAY_STATUSES)?;
            let party = uuid_text(r.q_uuid("party_id")?);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let sort = crate::api::v2::suite::sorting::chosen(
                crate::api::v2::suite::sorting::DOCUMENTS,
                r.q_string("sort")?,
                r.q_string("direction")?,
            )?;
            let today = workspace_today(r, tx).await?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(kind),
                opt(party),
                opt(pattern),
                s(today),
                opt(bucket),
            ];
            if let Some(sort) = sort {
                params.extend(sort.cursor(r.cursor()?)?);
                params.push(DbValue::BigInt(Some(limit + 1)));
                let items = rows(tx, &sorted_documents_sql(&sort), SORTED_ORDER, params).await?;
                return Ok(sort.finish(items, limit, "header_id"));
            }
            let after = decode_cursor(r.cursor()?, 2)?;
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(
                tx,
                &list_with_status_sql(),
                "created_at DESC, header_id DESC",
                params,
            )
            .await?;
            Ok(finish(items, limit, &["created_at", "header_id"]))
        })
    })
    .await
}

/// `commercial/status_totals` — count and total per currency and status.
async fn status_totals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, DOC_READ)?;
            let kind = one_of(r.q_string("kind")?, "kind", DOCUMENT_KINDS)?
                .ok_or_else(|| ApiErr::invalid_field("kind", "required"))?;
            let today = workspace_today(r, tx).await?;
            let items = rows(
                tx,
                &status_totals_sql(),
                "currency, bucket",
                vec![
                    s(r.entity().to_string()),
                    s(kind),
                    opt(None),
                    opt(None),
                    s(today),
                ],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

fn months_param(raw: Option<i64>) -> Result<i64, ApiErr> {
    match raw.unwrap_or(6) {
        months @ 1..=24 => Ok(months),
        _ => Err(ApiErr::invalid_field("months", "range_1_24")),
    }
}

/// `reporting/cash_flow?start&end` — the cash-flow statement of the entity's
/// primary book, by the indirect method.
async fn cash_flow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            let period = crate::finance::reporting::cash_flow::Period {
                start: r.q_date_req("start")?.naive(),
                end: r.q_date_req("end")?.naive(),
            };
            Ok(crate::finance::reporting::cash_flow::read(tx, r.entity(), period).await?)
        })
    })
    .await
}

/// `reporting/list_budgets` — the entity's budgets, newest year first, each with
/// its latest revision's totals.
async fn list_budgets(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            let items = rows(
                tx,
                crate::finance::reporting::budgets::store::BUDGETS,
                crate::finance::reporting::budgets::store::BUDGETS_ORDER,
                vec![s(r.entity().to_string()), opt(None)],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `reporting/get_budget` — one revision of a budget (the latest unless
/// `revision` says another) as a grid of accounts and periods.
async fn get_budget(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            let budget = r.q_uuid_req("budget_id")?;
            let revision = r.q_i64("revision")?;
            Ok(
                crate::finance::reporting::budgets::service::get(tx, r.entity(), budget, revision)
                    .await?,
            )
        })
    })
    .await
}

/// `reporting/budget_vs_actual` — a budget against the books, by account and
/// period. `from_period` and `to_period` count the year's periods from 1.
async fn budget_vs_actual(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            Ok(crate::finance::reporting::budgets::service::against_actual(
                tx,
                r.entity(),
                r.q_uuid_req("budget_id")?,
                r.q_i64("revision")?,
                r.q_i64("from_period")?,
                r.q_i64("to_period")?,
            )
            .await?)
        })
    })
    .await
}

/// `reporting/budget_prefill` — the prior fiscal year's income and spending as a
/// first draft for `fiscal_year_id`, raised by `uplift` percent when given.
async fn budget_prefill(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            let uplift = match r.q_string("uplift")? {
                Some(raw) => wire::dec_v(&Value::String(raw)).map_err(|e| e.field("uplift"))?,
                None => rust_decimal::Decimal::ZERO,
            };
            Ok(crate::finance::reporting::budgets::service::prefill(
                tx,
                r.entity(),
                r.q_uuid_req("fiscal_year_id")?,
                uplift,
            )
            .await?)
        })
    })
    .await
}

/// `reporting/list_cash_classes` — each balance-sheet account with the part of
/// the cash-flow statement it belongs to, and why.
async fn list_cash_classes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            Ok(crate::finance::reporting::cash_flow::list_classes(tx, r.entity()).await?)
        })
    })
    .await
}

/// `reporting/cash_flow_monthly`.
async fn cash_flow_monthly(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            let months = months_param(r.q_i64("months")?)?;
            let today = workspace_today(r, tx).await?;
            let items = rows(
                tx,
                Q_CASH_FLOW_MONTHLY.sql,
                Q_CASH_FLOW_MONTHLY.order,
                vec![
                    s(r.entity().to_string()),
                    s(today),
                    DbValue::BigInt(Some(months)),
                ],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `reporting/income_statement_monthly`.
async fn income_statement_monthly(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, &[cap::REPORT_EXPORT])?;
            let months = months_param(r.q_i64("months")?)?;
            let today = workspace_today(r, tx).await?;
            let items = rows(
                tx,
                Q_INCOME_STATEMENT_MONTHLY.sql,
                Q_INCOME_STATEMENT_MONTHLY.order,
                vec![
                    s(r.entity().to_string()),
                    s(today),
                    DbValue::BigInt(Some(months)),
                ],
            )
            .await?;
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// `settlements/list_payments` — payments received and made, newest first.
async fn list_payments(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(
                r,
                &[
                    cap::PARTY_READ,
                    cap::PAYMENT_RECORD,
                    cap::REPORT_EXPORT,
                    cap::AUDIT_READ,
                ],
            )?;
            let kind =
                one_of(r.q_string("direction")?, "direction", &["RECEIVED", "MADE"])?.map(|d| {
                    if d == "RECEIVED" {
                        "RECEIPT"
                    } else {
                        "PAYMENT"
                    }
                    .to_string()
                });
            let party = uuid_text(r.q_uuid("party_id")?);
            let pattern = like(r.q_string("q")?);
            let limit = r.limit(50)?;
            let after = decode_cursor(r.cursor()?, 2)?;
            let mut params = vec![
                s(r.entity().to_string()),
                opt(kind),
                opt(party),
                opt(pattern),
            ];
            params.extend(cursor_values(&after, 2));
            params.push(DbValue::BigInt(Some(limit + 1)));
            let items = rows(tx, Q_LIST_PAYMENTS.sql, Q_LIST_PAYMENTS.order, params).await?;
            Ok(finish(items, limit, &["payment_date", "payment_id"]))
        })
    })
    .await
}

const ACCOUNT_SEARCH_READ: &[&str] = &[
    cap::PARTY_READ,
    cap::JOURNAL_POST,
    cap::REPORT_EXPORT,
    cap::INVOICE_DRAFT,
    cap::BILL_DRAFT,
    cap::BANK_IMPORT,
];

/// `core/search_records` — documents, contacts and accounts matching `q`, at
/// most five of each kind, only the kinds the caller may read.
async fn search_records(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let may = |caps: &[&str]| caps.iter().any(|c| r.ctx.has_capability(c));
            let (documents, contacts, accounts) =
                (may(DOC_READ), may(PARTY_READ), may(ACCOUNT_SEARCH_READ));
            if !(documents || contacts || accounts) {
                need_any(r, DOC_READ)?;
            }
            let Some(pattern) = like(r.q_string("q")?) else {
                return Ok(json!({ "items": [] }));
            };
            let mut items = Vec::new();
            if documents {
                let today = workspace_today(r, tx).await?;
                let found = rows(
                    tx,
                    &search_documents_sql(),
                    "kind, rank",
                    vec![
                        s(r.entity().to_string()),
                        opt(None),
                        opt(None),
                        s(pattern.clone()),
                        s(today),
                    ],
                )
                .await?;
                items.extend(found.into_iter().map(|mut row| {
                    if let Some(map) = row.as_object_mut() {
                        map.remove("rank");
                    }
                    row
                }));
            }
            if contacts {
                let params = vec![s(r.entity().to_string()), s(pattern.clone())];
                items.extend(
                    rows(tx, Q_SEARCH_CONTACTS.sql, Q_SEARCH_CONTACTS.order, params).await?,
                );
            }
            if accounts {
                items.extend(
                    rows(
                        tx,
                        Q_SEARCH_RECORD_ACCOUNTS.sql,
                        Q_SEARCH_RECORD_ACCOUNTS.order,
                        vec![s(pattern)],
                    )
                    .await?,
                );
            }
            Ok(json!({ "items": items }))
        })
    })
    .await
}

/// Every query this module runs, including the two bank-account reads that
/// share a column list (`sql` for those is built here, as the handlers do).
pub fn all_queries() -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = [
        &Q_SEARCH_PARTIES,
        &Q_GET_PARTY,
        &Q_LIST_BENEFICIARIES,
        &Q_LIST_PAYMENT_TERMS,
        &Q_LIST_HEADERS,
        &Q_LIST_CATALOG_ITEMS,
        &Q_LIST_STAGED_ROWS,
        &Q_LIST_CLAIMS,
        &Q_LIST_ITEMS,
        &Q_LIST_WAREHOUSES,
        &Q_LIST_LOCATIONS,
        &Q_STOCK_COSTING_POLICY,
        &Q_STOCK_ACCOUNT,
        &Q_LIST_POS,
        &Q_LIST_PO_LINES,
        &Q_LIST_RECEIPTS,
        &Q_LIST_RECEIPT_LINES,
        &Q_LIST_MATCHES,
        &Q_LIST_MATCH_LINES,
        &Q_MATCH_POLICY,
        &Q_LIST_ORDERS,
        &Q_LIST_ORDER_LINES,
        &Q_LIST_DELIVERIES,
        &Q_LIST_DELIVERY_LINES,
        &Q_INVOICE_FULFILMENT,
        &Q_INVOICE_FULFILMENT_LINES,
        &Q_LIST_PROJECTS,
        &Q_LIST_RECURRING_TEMPLATES,
        &Q_LIST_RECURRING_OCCURRENCES,
        &Q_SEARCH_ACCOUNTS,
        &Q_ACCOUNT_SUMMARIES,
        &Q_PREVIEW_RULE_LINES,
        &Q_SEARCH_CONTACTS,
        &Q_SEARCH_RECORD_ACCOUNTS,
        &Q_CASH_FLOW_MONTHLY,
        &Q_INCOME_STATEMENT_MONTHLY,
        &Q_LIST_PAYMENTS,
    ]
    .iter()
    .map(|q| (q.name.to_string(), q.sql.to_string(), q.order.to_string()))
    .collect();
    out.extend(
        turnaround_data::QUERIES
            .iter()
            .map(|(n, q, o)| (n.to_string(), q.to_string(), o.to_string())),
    );
    for (name, sql, order) in [
        (
            "review_queue",
            review_queue_sql(),
            "booking_date DESC, bank_line_id DESC",
        ),
        (
            "list_with_status",
            list_with_status_sql(),
            "created_at DESC, header_id DESC",
        ),
        (
            "list_rules",
            crate::finance::banking::rules::store::list_sql(),
            crate::finance::banking::rules::store::LIST_ORDER,
        ),
        (
            "run_candidates",
            crate::finance::payment_runs::store::CANDIDATES.to_string(),
            crate::finance::payment_runs::store::CANDIDATES_ORDER,
        ),
        (
            "list_runs",
            crate::finance::payment_runs::store::RUNS.to_string(),
            crate::finance::payment_runs::store::RUNS_ORDER,
        ),
        (
            "list_budgets",
            crate::finance::reporting::budgets::store::BUDGETS.to_string(),
            crate::finance::reporting::budgets::store::BUDGETS_ORDER,
        ),
        (
            "budget_revisions",
            crate::finance::reporting::budgets::store::REVISIONS.to_string(),
            "revision DESC",
        ),
        (
            "budget_lines",
            crate::finance::reporting::budgets::store::LINES.to_string(),
            "account_id, period_id",
        ),
        (
            "budget_year",
            crate::finance::reporting::budgets::store::YEAR.to_string(),
            "seq",
        ),
        (
            "budget_actuals",
            crate::finance::reporting::budgets::store::ACTUALS.to_string(),
            "account_id, period_id",
        ),
        (
            "cash_flow_accounts",
            crate::finance::reporting::cash_flow::ACCOUNTS.to_string(),
            "account_number, account_id",
        ),
        (
            "issued_input_credit",
            crate::finance::commercial::documents::input_credit::ISSUED.to_string(),
            "ordinal, line_id",
        ),
        (
            "list_waiting",
            crate::finance::payment_runs::store::WAITING.to_string(),
            crate::finance::payment_runs::store::WAITING_ORDER,
        ),
        (
            "list_waiting_lines",
            crate::finance::payment_runs::confirm::WAITING_LINES.to_string(),
            "booking_date, bank_line_id",
        ),
        (
            "get_run_lines",
            crate::finance::payment_runs::store::LINES.to_string(),
            crate::finance::payment_runs::store::LINES_ORDER,
        ),
        ("status_totals", status_totals_sql(), "currency, bucket"),
        (
            "search_records_documents",
            search_documents_sql(),
            "kind, rank",
        ),
    ] {
        out.push((name.into(), sql, order.into()));
    }
    use crate::api::v2::suite::sorting::{Sort, BANK_LINES, CLAIMS, DOCUMENTS};
    type SortedSql = fn(&Sort) -> String;
    for (list, columns, sql) in [
        (
            "list_with_status",
            DOCUMENTS,
            sorted_documents_sql as SortedSql,
        ),
        ("list_claims", CLAIMS, sorted_claims_sql as SortedSql),
        (
            "review_queue",
            BANK_LINES,
            sorted_review_queue_sql as SortedSql,
        ),
    ] {
        for column in columns {
            for descending in [false, true] {
                let direction = if descending { "desc" } else { "asc" };
                out.push((
                    format!("{list}:{}:{direction}", column.name),
                    sql(&Sort { column, descending }),
                    SORTED_ORDER.into(),
                ));
            }
        }
    }
    out.push((
        "list_accounts".into(),
        format!("{BANK_ACCOUNT_COLUMNS} WHERE entity_id = $1::uuid AND ($2::text IS NULL OR status = $2::text)"),
        "display_name, bank_account_id".into(),
    ));
    out.push((
        "get_account".into(),
        format!("{BANK_ACCOUNT_COLUMNS} WHERE entity_id = $1::uuid AND bank_account_id = $2::uuid"),
        "bank_account_id".into(),
    ));
    out
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/commercial/search_parties",
            get(search_parties),
        )
        .route("/api/v2/finance/reads/commercial/get_party", get(get_party))
        .route(
            "/api/v2/finance/reads/commercial/find_party_duplicates",
            get(find_party_duplicates),
        )
        .route(
            "/api/v2/finance/reads/commercial/preview_party_import",
            post(preview_party_import),
        )
        .route(
            "/api/v2/finance/reads/commercial/list_beneficiaries",
            get(list_beneficiaries),
        )
        .route(
            "/api/v2/finance/reads/commercial/list_payment_terms",
            get(list_payment_terms),
        )
        .route(
            "/api/v2/finance/reads/commercial/list_headers",
            get(list_headers),
        )
        .route(
            "/api/v2/finance/reads/commercial/preview_totals",
            get(preview_totals),
        )
        .route(
            "/api/v2/finance/reads/commercial/list_catalog_items",
            get(list_catalog_items),
        )
        .route(
            "/api/v2/finance/reads/banking/list_accounts",
            get(list_accounts),
        )
        .route(
            "/api/v2/finance/reads/banking/get_account",
            get(get_account),
        )
        .route(
            "/api/v2/finance/reads/banking/list_staged_rows",
            get(list_staged_rows),
        )
        .route(
            "/api/v2/finance/reads/expenses/list_claims",
            get(list_claims),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_items",
            get(list_items),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_warehouses",
            get(list_warehouses),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_locations",
            get(list_locations),
        )
        .route(
            "/api/v2/finance/reads/inventory/stock_defaults",
            get(stock_defaults),
        )
        .route("/api/v2/finance/reads/procurement/list_pos", get(list_pos))
        .route(
            "/api/v2/finance/reads/procurement/list_po_lines",
            get(list_po_lines),
        )
        .route(
            "/api/v2/finance/reads/procurement/list_receipts",
            get(list_receipts),
        )
        .route(
            "/api/v2/finance/reads/procurement/list_receipt_lines",
            get(list_receipt_lines),
        )
        .route(
            "/api/v2/finance/reads/procurement/list_matches",
            get(list_matches),
        )
        .route(
            "/api/v2/finance/reads/procurement/list_match_lines",
            get(list_match_lines),
        )
        .route(
            "/api/v2/finance/reads/procurement/match_policy",
            get(match_policy),
        )
        .route("/api/v2/finance/reads/sales/list_orders", get(list_orders))
        .route("/api/v2/finance/reads/sales/get_order", get(get_order))
        .route(
            "/api/v2/finance/reads/sales/list_deliveries",
            get(list_deliveries),
        )
        .route(
            "/api/v2/finance/reads/sales/get_delivery",
            get(get_delivery),
        )
        .route(
            "/api/v2/finance/reads/sales/invoice_fulfilment",
            get(invoice_fulfilment),
        )
        .route(
            "/api/v2/finance/reads/inventory/reorder_suggestions",
            get(reorder_suggestions),
        )
        .route(
            "/api/v2/finance/reads/inventory/turnaround",
            get(turnaround_read),
        )
        .route(
            "/api/v2/finance/reads/inventory/stock_aging",
            get(stock_aging),
        )
        .route("/api/v2/finance/reads/sales/order_cycle", get(order_cycle))
        .route("/api/v2/finance/reads/procurement/po_cycle", get(po_cycle))
        .route(
            "/api/v2/finance/reads/projects/list_projects",
            get(list_projects),
        )
        .route(
            "/api/v2/finance/reads/projects/list_recurring_templates",
            get(list_recurring_templates),
        )
        .route(
            "/api/v2/finance/reads/projects/list_recurring_occurrences",
            get(list_recurring_occurrences),
        )
        .route(
            "/api/v2/finance/reads/core/search_accounts",
            get(search_accounts),
        )
        .route(
            "/api/v2/finance/reads/banking/account_summaries",
            get(account_summaries),
        )
        .route(
            "/api/v2/finance/reads/banking/review_queue",
            get(review_queue),
        )
        .route("/api/v2/finance/reads/banking/list_rules", get(list_rules))
        .route(
            "/api/v2/finance/reads/banking/preview_rules",
            get(preview_rules),
        )
        .route(
            "/api/v2/finance/reads/payments/run_candidates",
            get(run_candidates),
        )
        .route("/api/v2/finance/reads/payments/list_runs", get(list_runs))
        .route("/api/v2/finance/reads/payments/get_run", get(get_run))
        .route(
            "/api/v2/finance/reads/payments/preview_vendor_advance",
            get(preview_vendor_advance),
        )
        .route(
            "/api/v2/finance/reads/commercial/issued_input_credit",
            get(issued_input_credit),
        )
        .route(
            "/api/v2/finance/reads/payments/list_waiting",
            get(list_waiting),
        )
        .route(
            "/api/v2/finance/reads/commercial/list_with_status",
            get(list_with_status),
        )
        .route(
            "/api/v2/finance/reads/commercial/status_totals",
            get(status_totals),
        )
        .route("/api/v2/finance/reads/reporting/cash_flow", get(cash_flow))
        .route(
            "/api/v2/finance/reads/reporting/list_budgets",
            get(list_budgets),
        )
        .route(
            "/api/v2/finance/reads/reporting/get_budget",
            get(get_budget),
        )
        .route(
            "/api/v2/finance/reads/reporting/budget_vs_actual",
            get(budget_vs_actual),
        )
        .route(
            "/api/v2/finance/reads/reporting/budget_prefill",
            get(budget_prefill),
        )
        .route(
            "/api/v2/finance/reads/reporting/list_cash_classes",
            get(list_cash_classes),
        )
        .route(
            "/api/v2/finance/reads/reporting/cash_flow_monthly",
            get(cash_flow_monthly),
        )
        .route(
            "/api/v2/finance/reads/reporting/income_statement_monthly",
            get(income_statement_monthly),
        )
        .route(
            "/api/v2/finance/reads/settlements/list_payments",
            get(list_payments),
        )
        .route(
            "/api/v2/finance/reads/core/search_records",
            get(search_records),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `rows` orders OUTSIDE the statement, so a `LIMIT` without its own
    /// `ORDER BY` would cut an arbitrary page and the cursor would skip rows.
    #[test]
    fn every_limited_query_orders_before_it_limits() {
        for (name, sql, _) in all_queries() {
            let Some((before, limit)) = sql.trim_end().rsplit_once("LIMIT $") else {
                continue;
            };
            if !limit.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let last = before.trim_end().rsplit('\n').next().unwrap_or_default();
            assert!(
                last.contains("ORDER BY"),
                "{name}: LIMIT without ORDER BY before it"
            );
        }
    }

    /// The order-line read runs its invoiced-quantity lateral once per line. The
    /// only index on `source_line_ref` is partial (`LIKE 'sales-line:%'`), and the
    /// planner uses it only when the query repeats that predicate beside the
    /// computed equality, so the read must keep it.
    #[test]
    fn order_line_invoiced_lateral_repeats_the_partial_index_predicate() {
        assert!(
            Q_LIST_ORDER_LINES
                .sql
                .contains("il.source_line_ref LIKE 'sales-line:%'"),
            "the invoiced quantity lateral must repeat the partial index predicate"
        );
    }
}
