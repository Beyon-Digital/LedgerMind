//! Migration re-baseline parity (task 3.4, Requirement 12.2).
//!
//! Applies the SeaORM sets into an ephemeral PostgreSQL and verifies that the
//! result covers **every** object in the Alembic-head golden fixtures
//! (`schema_catalog.json`, `schema_template.json`), with the template's extra
//! tables being exactly the documented fold-in set. Index definitions carry
//! the `{SCHEMA}` placeholder substitution matching the capture script.

mod common;

use common::{canonical_structure, create_database, settings_for, start_postgres};
use core_lib::db::provisioner::apply_tenant_template;
use sea_orm_migration::MigratorTrait;

const DIFF_SCHEMA: &str = "tenant_diff_a";

fn load_fixture(name: &str) -> serde_json::Value {
    // Fixtures live in `{SCHEMA}`-placeholder space (see capture script);
    // canonical_structure normalizes the actual side into the same space.
    let path = format!("{}/../tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture present"))
        .expect("fixture parses")
}

/// Membership check: every fixture entry must appear in the actual set.
fn assert_covers(component: &str, actual: &[serde_json::Value], fixture: &[serde_json::Value]) {
    let actual_set: std::collections::HashSet<&serde_json::Value> = actual.iter().collect();
    let mut missing: Vec<&serde_json::Value> =
        fixture.iter().filter(|e| !actual_set.contains(e)).collect();
    if missing.is_empty() {
        return;
    }
    missing.sort_by_key(|v| v.to_string());
    // For columns, show the actual counterpart next to each expectation.
    let mut report = String::new();
    for m in &missing {
        report.push_str(&format!("  expected: {m}\n"));
        if component.ends_with("columns") {
            let key = &m[0];
            let matches: Vec<&serde_json::Value> = actual.iter().filter(|a| &a[0] == key).collect();
            for a in matches {
                report.push_str(&format!("  actual:   {a}\n"));
            }
        }
    }
    panic!(
        "{component}: {} fixture entries not covered:\n{report}",
        missing.len()
    );
}

#[tokio::test]
async fn seaorm_sets_cover_alembic_head_ddl() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();

    // Two distinct logical environments on one instance, mirroring the capture.
    create_database(&base_url, "diff_global_catalog").await;
    create_database(&base_url, "diff_tenant_pool").await;
    let settings = settings_for(&host, port, "diff_global_catalog", "diff_tenant_pool");

    // Apply the re-baselined sets.
    let catalog_conn = core_lib::db::DbRegistry::from_settings(&settings)
        .await
        .expect("registry")
        .dedicated_catalog_connection()
        .await
        .expect("catalog conn");
    global_catalog_migration::Migrator::up(&catalog_conn, None)
        .await
        .expect("global catalog migrates");

    let pool_registry = core_lib::db::DbRegistry::from_settings(&settings)
        .await
        .unwrap();
    let pool_conn = pool_registry
        .dedicated_tenant_pool_connection()
        .await
        .expect("pool conn");
    // Provisioning's step 1 (the template applier targets an existing schema).
    sea_orm::ConnectionTrait::execute_unprepared(
        &pool_conn,
        &format!("CREATE SCHEMA IF NOT EXISTS \"{DIFF_SCHEMA}\""),
    )
    .await
    .expect("create schema");
    apply_tenant_template(&pool_conn, DIFF_SCHEMA)
        .await
        .expect("tenant template migrates");

    // Introspect and compare against the Alembic-head fixtures.
    let catalog_actual = canonical_structure(&catalog_conn, "global_catalog")
        .await
        .expect("introspect");
    let pool_actual = canonical_structure(&pool_conn, DIFF_SCHEMA)
        .await
        .expect("introspect");

    let catalog_fixture = load_fixture("schema_catalog.json");
    let template_fixture = load_fixture("schema_template.json");

    for component in ["tables", "columns", "constraints", "indexes"] {
        assert_covers(
            &format!("catalog.{component}"),
            catalog_actual[component].as_array().unwrap(),
            catalog_fixture[component].as_array().unwrap(),
        );
        assert_covers(
            &format!("template.{component}"),
            pool_actual[component].as_array().unwrap(),
            template_fixture[component].as_array().unwrap(),
        );
    }

    // Enum label maps compare as full subsets.
    for (typname, labels) in catalog_fixture["enums"].as_object().unwrap() {
        let actual_labels = catalog_actual["enums"][typname]
            .as_array()
            .unwrap_or_else(|| panic!("enum {typname} missing"));
        for label in labels.as_array().expect("labels array") {
            assert!(
                actual_labels.contains(label),
                "enum {typname} missing {label}"
            );
        }
    }

    // The template's extra tables are exactly the documented fold-in set
    // (Requirement 12.3) — previously unversioned runtime tables.
    let mut extra_tables: Vec<String> = pool_actual["tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .filter(|t| {
            !template_fixture["tables"]
                .as_array()
                .unwrap()
                .contains(&serde_json::Value::String(t.clone()))
        })
        .collect();
    extra_tables.sort();
    assert_eq!(
        extra_tables,
        vec![
            "account_role_mappings",
            "action_previews",
            "agent_automations",
            "agent_eval_cases",
            "agent_eval_datasets",
            "agent_eval_runs",
            "ai_action_audit",
            "ai_activity_followups",
            "ai_automation_definitions",
            "ai_automation_runs",
            "ai_call_records",
            "ai_chat_sessions",
            "ai_chat_turns",
            "ai_client_calls",
            "ai_conversations",
            "ai_device_schedules",
            "ai_devices",
            "ai_executions",
            "ai_message_feedback",
            "ai_messages",
            "ai_reconciliation_proposals",
            "ai_record_events",
            "ai_record_policy",
            "ai_run_events",
            "ai_runs",
            "ai_suggestions",
            "ai_tool_calls",
            "ai_write_proposals",
            "ap_allocation_events",
            "ap_bill_events",
            "ap_bills",
            "ap_open_item_events",
            "ap_open_items",
            "ap_settlement_sources",
            "approval_steps",
            "approvals",
            "ar_allocation_events",
            "ar_document_conversions",
            "ar_open_item_events",
            "ar_open_items",
            "ar_settlement_sources",
            "bank_accounts",
            "bank_detail_secrets",
            "bank_import_rows",
            "bank_imports",
            "bank_rules",
            "bank_statement_lines",
            "beneficiary_details",
            "beneficiary_revisions",
            "book_calendar_guard",
            "book_effect_sources",
            "book_heads",
            "book_initializations",
            "book_journal_lines",
            "book_journals",
            "book_treatment_maps",
            "book_treatment_rules",
            "books",
            "cash_flow_account_classes",
            "catalog_item_classifications",
            "catalog_items",
            "chart_account_parents",
            "client_import_choices",
            "client_import_files",
            "client_import_rows",
            "client_imports",
            "close_definition_checks",
            "close_definitions",
            "close_invalidations",
            "close_period_epochs",
            "close_readiness_results",
            "close_readiness_snapshots",
            "close_run_evidence",
            "close_runs",
            "close_signoffs",
            "command_audit_events",
            "command_effects",
            "command_receipts",
            "commercial_document_credits",
            "commercial_document_fulfillments",
            "commercial_document_gst_facts",
            "commercial_document_payments",
            "commercial_document_presentation",
            "commercial_document_schedules",
            "commercial_document_series",
            "commercial_document_snapshots",
            "commercial_document_withholdings",
            "commercial_documents",
            "commercial_headers_v2",
            "commercial_line_taxes",
            "commercial_lines_v2",
            "commercial_series_counters",
            "cons_elimination_entries",
            "cons_elimination_rules",
            "cons_group_members",
            "cons_groups",
            "cons_journal_lines",
            "cons_journals",
            "cons_mappings",
            "cons_run_sources",
            "cons_runs",
            "contacts",
            "control_definitions",
            "control_evaluations",
            "control_findings",
            "control_threshold_policies",
            "customer_statements",
            "dead_letters",
            "delivery_attempts",
            "delivery_intents",
            "delivery_messages",
            "delivery_render_artifacts",
            "dimension_definitions",
            "dimension_set_members",
            "dimension_sets",
            "dimension_values",
            "document_link_views",
            "document_links",
            "document_sequences",
            "dunning_notices",
            "dunning_policy_activations",
            "dunning_policy_revisions",
            "evidence_links",
            "evidence_objects",
            "evidence_versions",
            "expense_card_clearings",
            "expense_claim_events",
            "expense_claim_lines",
            "expense_claim_receipts",
            "expense_claims",
            "expense_policy_profiles",
            "expense_policy_rates",
            "extension_activations",
            "extension_pack_config_rows",
            "extension_packs",
            "external_effects",
            "extraction_runs",
            "fa_asset_components",
            "fa_assets",
            "fa_deferrals",
            "fa_events",
            "fa_journal_links",
            "fa_lease_profiles",
            "fa_leases",
            "fa_schedule_occurrences",
            "fa_schedule_versions",
            "fa_schedules",
            "fiscal_periods",
            "fiscal_years",
            "fx_conversions",
            "fx_rate_versions",
            "fx_rates",
            "fx_revaluation_lines",
            "fx_revaluation_runs",
            "gl_budget_lines",
            "gl_budget_revisions",
            "gl_budget_status_events",
            "gl_budgets",
            "gst_draft_revisions",
            "gstr2b_statements",
            "ic_operations",
            "inbound_email_routes",
            "inbound_email_senders",
            "inbox_messages",
            "inv_costing_policies",
            "inv_item_uom_conversions",
            "inv_items",
            "inv_locations",
            "inv_replenishment_rules",
            "inv_reservation_events",
            "inv_reservations",
            "inv_source_document_lines",
            "inv_source_documents",
            "inv_stock_balances",
            "inv_stock_movements",
            "inv_transfers",
            "inv_valuation_layers",
            "inv_warehouses",
            "jobs",
            "legacy_contact_map",
            "legal_entity_profile",
            "media_objects",
            "migration_approvals",
            "migration_event_map",
            "migration_external_reports",
            "migration_fences",
            "migration_operations",
            "migration_parity_reports",
            "migration_postcheck_reports",
            "migration_preflight_reports",
            "migration_quiesced_work",
            "migration_recovery_sets",
            "notification_cursors",
            "opening_batch_items",
            "opening_batch_lines",
            "opening_batches",
            "outbox_deliveries",
            "outbox_events",
            "parties",
            "party_addresses",
            "party_aliases",
            "party_contact_channels",
            "party_email_preferences",
            "party_roles",
            "party_tax_identities",
            "party_withholding_profiles",
            "payment_events",
            "payment_intent_events",
            "payment_intents",
            "payment_records",
            "payment_run_lines",
            "payment_runs",
            "payment_source_events",
            "payment_terms",
            "payment_withholding_events",
            "payment_withholdings",
            "payroll_assignments",
            "payroll_component_revisions",
            "payroll_employee_revisions",
            "payroll_employees",
            "payroll_liability_payment_reversals",
            "payroll_liability_payments",
            "payroll_registers",
            "payroll_run_events",
            "payroll_run_lines",
            "payroll_runs",
            "payroll_salary_payment_lines",
            "payroll_salary_payment_reversals",
            "payroll_salary_payments",
            "payroll_settings_revisions",
            "payroll_structure_revisions",
            "payroll_tax_declarations",
            "policy_decisions",
            "policy_rules",
            "policy_sets",
            "prices",
            "proc_budget_events",
            "proc_budgets",
            "proc_link_refs",
            "proc_match_consumptions",
            "proc_match_events",
            "proc_match_lines",
            "proc_match_links",
            "proc_match_policies",
            "proc_po_events",
            "proc_po_lines",
            "proc_purchase_orders",
            "proc_receipt_events",
            "proc_receipt_lines",
            "proc_receipts",
            "proc_requisition_events",
            "proc_requisition_lines",
            "proc_requisitions",
            "proj_allocation_drivers",
            "proj_allocation_lines",
            "proj_allocations",
            "proj_budget_events",
            "proj_budgets",
            "proj_commitment_events",
            "proj_commitments",
            "proj_cost_centers",
            "proj_cost_entries",
            "proj_milestones",
            "proj_project_events",
            "proj_projects",
            "proj_rate_profiles",
            "proj_rate_version_lines",
            "proj_rate_versions",
            "proj_recur_events",
            "proj_recur_occurrences",
            "proj_recur_template_versions",
            "proj_recur_templates",
            "proj_recur_usage",
            "proj_time_entries",
            "proj_wip_evaluations",
            "proj_wip_policies",
            "provider_connections",
            "provider_dispatches",
            "provider_events",
            "provider_settlement_lines",
            "provider_settlement_reports",
            "recon_adjustments",
            "recon_match_events",
            "recon_match_lines",
            "recon_matches",
            "recon_session_events",
            "recon_session_lines",
            "recon_sessions",
            "rev_billing_events",
            "rev_contract_events",
            "rev_contract_versions",
            "rev_contracts",
            "rev_credit_events",
            "rev_obligations",
            "rev_recognition_occurrences",
            "sales_deliveries",
            "sales_delivery_lines",
            "sales_order_counters",
            "sales_order_events",
            "sales_order_lines",
            "sales_orders",
            "sender_logos",
            "sender_profile_revisions",
            "settlement_corrections",
            "setup_choices",
            "simulation_baseline_lines",
            "simulation_diff_reports",
            "simulation_journal_batches",
            "simulation_journal_lines",
            "simulation_proposals",
            "simulation_runs",
            "simulation_scenarios",
            "tax_codes",
            "tax_filing_preferences",
            "tax_postings",
            "tax_profile_revisions",
            "tax_registration_details",
            "tax_registration_schemes",
            "tax_return_filings",
            "tax_return_reviews",
            "tax_return_settlements",
            "tax_return_versions",
            "temporal_snapshot_manifests",
            "tenant_documents",
            "tenant_tax_registrations",
            "treasury_assumptions",
            "treasury_cash_accounts",
            "treasury_forecast_lines",
            "treasury_forecast_runs",
            "treasury_scenario_evaluations",
            "treasury_suggestion_events",
            "treasury_suggestions",
            "units_of_measure",
            "webhook_attempts",
            "webhook_deliveries",
            "webhook_endpoints",
            "work_items",
            "worker_heartbeats",
            "workspace_exports",
            "workspace_preferences",
        ]
    );

    // Idempotency spot-check (Requirement 12.4): a second apply is a no-op.
    apply_tenant_template(&pool_conn, DIFF_SCHEMA)
        .await
        .expect("second apply is a success no-op");

    // Append-only enforcement survived the migration path: UPDATE is rejected.
    let insert_row = sea_orm::ConnectionTrait::query_one(
        &pool_conn,
        sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "INSERT INTO \"{DIFF_SCHEMA}\".events (aggregate_type, aggregate_id, version, event_type, data, metadata) \
                 VALUES ('LEDGER', uuid_generate_v4(), 1, 'X', '{{}}', '{{}}') RETURNING id::text AS id"
            ),
        ),
    )
    .await
    .expect("insert works")
    .expect("inserted row");
    let id: String = insert_row.try_get("", "id").expect("id");

    let update_err = sea_orm::ConnectionTrait::execute(
        &pool_conn,
        sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!("UPDATE \"{DIFF_SCHEMA}\".events SET event_type = 'Y' WHERE id = '{id}'"),
        ),
    )
    .await;
    assert!(
        update_err.is_err(),
        "append-only trigger must reject UPDATE"
    );
}
