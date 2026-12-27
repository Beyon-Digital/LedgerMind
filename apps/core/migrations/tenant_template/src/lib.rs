//! Tenant template migrator — the schema-agnostic ordered set (Req 12.1).
//!
//! The applier (`core_lib::db::provisioning`) pins the connection's
//! `search_path` to a validated, SQL-safe target schema before invoking
//! [`Migrator::up`], so every unqualified object resolves into exactly one
//! tenant's schema and each target carries its own `seaql_migrations` version
//! table.

pub use sea_orm_migration::prelude::*;
mod m20261029_000155_gst_drafts;
mod m20261118_000156_bank_detail_vault;
mod m20261119_000157_party_terms_link;
mod m20261119_000158_ai_run_profile;
mod m20261119_000159_party_commercial_fields;
mod m20261119_000160_party_merge_and_duplicate_keys;
mod m20261119_000161_item_master_links;
mod m20261119_000162_ai_run_origin;
mod m20261119_000163_agent_run_automations;
mod m20261119_000164_agent_run_trigger_slot;
mod m20261120_000165_inbound_email;
mod m20261120_000166_ai_run_accounting;
mod m20261120_000167_journal_reversal_once;
mod m20261120_000168_ai_activity_followups;
mod m20261120_000169_suggestion_accept_attempt;
mod m20261120_000170_ai_activity_indexes;
mod m20261120_000171_notification_cursors;
mod m20261120_000300_document_tax_determination;
mod m20261120_000400_inventory_account_roles;
mod m20261120_000401_inventory_vendor_return_kind;
mod m20261120_000402_sales_orders;
mod m20261120_000403_inventory_replenishment;
mod m20261202_000404_ai_message_feedback;
mod m20261208_000405_desktop_agent;
mod m20261225_000406_line_tax_charge_basis;
mod m20261225_000424_document_presentation;
mod m20261225_000425_customer_statements;
mod m20261225_000426_document_links;
mod m20261225_000427_delivery_messages;
mod m20261225_000428_email_preferences_and_notices;
mod m20261225_000429_dunning_policies;
mod m20261225_000431_ai_call_records;
mod m20261225_000453_workspace_exports;
mod m20261225_000454_webhooks;
mod m20261225_000461_client_imports;
mod m20261226_000407_bank_statement_formats;
mod m20261226_000408_bank_rules;
mod m20261225_000419_chart_account_parents;
mod m20261225_000420_opening_balances;
mod m20261225_000421_setup_choices;
mod m20261225_000410_payment_runs;
mod m20261225_000411_bank_rule_pause;
mod m20261225_000412_cash_flow_classes;
mod m20261225_000413_gl_budgets;
mod m20261225_000414_bank_rule_purchase;

mod m20260824_000101_create_tenant_template_tables;
mod m20260824_000102_enforce_events_append_only;
mod m20260824_000103_create_tenant_documents;
mod m20260824_000104_create_ai_tables;
mod m20260919_000105_create_finance_tables;
mod m20260921_000106_preferences;
mod m20260922_000107_commercial_documents;
mod m20260927_000108_tax_registrations;
mod m20260928_000109_tax_code_windows;
mod m20260929_000110_perf_indexes;
mod m20260929_000111_ai_run_tables;
mod m20260929_000112_account_ledger_index;
mod m20260929_000113_ai_execution_receipts;
mod m20261002_000114_create_finance_context_tables;
mod m20261002_000115_extend_legal_entity_profile_for_identity;
mod m20261002_000116_create_command_tables;
mod m20261002_000117_create_posting_tables;
mod m20261002_000118_create_job_substrate_tables;
mod m20261002_000119_create_evidence_tables;
mod m20261002_000120_create_workflow_tables;
mod m20261002_000121_create_migration_tables;
mod m20261002_000122_create_master_data_tables;
mod m20261002_000123_widen_evidence_principal_kind_columns;
mod m20261002_000124_create_banking_tables;
mod m20261002_000125_create_commercial_documents_v2;
mod m20261002_000126_create_commercial_document_snapshots;
mod m20261002_000127_create_finance_ar_lifecycle_v2;
mod m20261002_000128_create_finance_ap_lifecycle_v2;
mod m20261002_000129_create_document_delivery;
mod m20261003_000130_create_finance_settlements;
mod m20261003_000131_create_settlement_corrections;
mod m20261003_000132_create_finance_reconciliation;
mod m20261003_000133_create_finance_psp_connectors;
mod m20261003_000134_create_finance_fx;
mod m20261003_000135_create_finance_expenses;
mod m20261003_000136_create_finance_procurement;
mod m20261003_000137_create_finance_inventory;
mod m20261003_000138_create_finance_books;
mod m20261003_000139_create_finance_intercompany;
mod m20261003_000140_create_finance_procurement_matching;
mod m20261003_000141_create_finance_projects;
mod m20261003_000142_create_finance_consolidation;
mod m20261003_000143_create_finance_controls;
mod m20261003_000144_create_finance_extensions;
mod m20261003_000145_create_finance_revenue;
mod m20261003_000146_create_finance_temporal;
mod m20261003_000148_create_finance_treasury;
mod m20261004_000147_create_finance_assets;
mod m20261004_000149_create_finance_close;
mod m20261004_000150_create_finance_simulation;
mod m20261004_000151_create_finance_agent_enterprise;
mod m20261005_000152_create_worker_heartbeats;
mod m20261005_000153_posting_line_keyset_indexes;
mod m20261018_000154_create_tax_profile_revisions;
mod m20261225_000436_catalog_item_classifications;
mod m20261225_000437_line_tax_itc_eligibility;
mod m20261225_000438_gst_document_facts;
mod m20261225_000439_tax_registration_schemes;
mod m20261225_000440_party_withholding_profiles;
mod m20261225_000441_document_withholdings;
mod m20261225_000442_payment_withholdings;
mod m20261225_000446_payroll;
mod m20261225_000447_salary_payment_runs;
mod m20261225_000448_payroll_structures;
mod m20261225_000449_payroll_liabilities;
mod m20261225_000469_tax_filing_preferences;
mod m20261225_000470_tax_return_versions;
mod m20261225_000471_gstr2b_statements;
mod m20261225_000472_tax_return_filings;
mod m20261225_000473_tax_return_settlements;
mod m20261225_000474_several_registrations;
mod m20261225_000475_claim_line_purchase;
mod m20261225_000476_tax_return_trigger;
mod m20261225_000496_client_import_attempts;
mod m20261225_000477_claim_line_supplier;
mod m20261225_000497_paid_by_hand;

use m20260824_000101_create_tenant_template_tables::Migration as M20260824_000101;
use m20260824_000102_enforce_events_append_only::Migration as M20260824_000102;
use m20260824_000103_create_tenant_documents::Migration as M20260824_000103;
use m20260824_000104_create_ai_tables::Migration as M20260824_000104;
use m20260919_000105_create_finance_tables::Migration as M20260919_000105;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(M20260824_000101),
            Box::new(M20260824_000102),
            Box::new(M20260824_000103),
            Box::new(M20260824_000104),
            Box::new(M20260919_000105),
            Box::new(m20260921_000106_preferences::Migration),
            Box::new(m20260922_000107_commercial_documents::Migration),
            Box::new(m20260927_000108_tax_registrations::Migration),
            Box::new(m20260928_000109_tax_code_windows::Migration),
            Box::new(m20260929_000110_perf_indexes::Migration),
            Box::new(m20260929_000111_ai_run_tables::Migration),
            Box::new(m20260929_000112_account_ledger_index::Migration),
            Box::new(m20260929_000113_ai_execution_receipts::Migration),
            Box::new(m20261002_000114_create_finance_context_tables::Migration),
            Box::new(m20261002_000115_extend_legal_entity_profile_for_identity::Migration),
            Box::new(m20261002_000116_create_command_tables::Migration),
            Box::new(m20261002_000117_create_posting_tables::Migration),
            Box::new(m20261002_000118_create_job_substrate_tables::Migration),
            Box::new(m20261002_000119_create_evidence_tables::Migration),
            Box::new(m20261002_000120_create_workflow_tables::Migration),
            Box::new(m20261002_000121_create_migration_tables::Migration),
            Box::new(m20261002_000122_create_master_data_tables::Migration),
            Box::new(m20261002_000123_widen_evidence_principal_kind_columns::Migration),
            Box::new(m20261002_000124_create_banking_tables::Migration),
            Box::new(m20261002_000125_create_commercial_documents_v2::Migration),
            Box::new(m20261002_000126_create_commercial_document_snapshots::Migration),
            Box::new(m20261002_000127_create_finance_ar_lifecycle_v2::Migration),
            Box::new(m20261002_000128_create_finance_ap_lifecycle_v2::Migration),
            Box::new(m20261002_000129_create_document_delivery::Migration),
            Box::new(m20261003_000130_create_finance_settlements::Migration),
            Box::new(m20261003_000131_create_settlement_corrections::Migration),
            Box::new(m20261003_000132_create_finance_reconciliation::Migration),
            Box::new(m20261003_000133_create_finance_psp_connectors::Migration),
            Box::new(m20261003_000134_create_finance_fx::Migration),
            Box::new(m20261003_000135_create_finance_expenses::Migration),
            Box::new(m20261003_000136_create_finance_procurement::Migration),
            Box::new(m20261003_000137_create_finance_inventory::Migration),
            Box::new(m20261003_000138_create_finance_books::Migration),
            Box::new(m20261003_000139_create_finance_intercompany::Migration),
            Box::new(m20261003_000140_create_finance_procurement_matching::Migration),
            Box::new(m20261003_000141_create_finance_projects::Migration),
            Box::new(m20261003_000142_create_finance_consolidation::Migration),
            Box::new(m20261003_000143_create_finance_controls::Migration),
            Box::new(m20261003_000144_create_finance_extensions::Migration),
            Box::new(m20261003_000145_create_finance_revenue::Migration),
            Box::new(m20261003_000146_create_finance_temporal::Migration),
            Box::new(m20261004_000147_create_finance_assets::Migration),
            Box::new(m20261003_000148_create_finance_treasury::Migration),
            Box::new(m20261004_000149_create_finance_close::Migration),
            Box::new(m20261004_000150_create_finance_simulation::Migration),
            Box::new(m20261004_000151_create_finance_agent_enterprise::Migration),
            Box::new(m20261005_000152_create_worker_heartbeats::Migration),
            Box::new(m20261005_000153_posting_line_keyset_indexes::Migration),
            Box::new(m20261018_000154_create_tax_profile_revisions::Migration),
            Box::new(m20261029_000155_gst_drafts::Migration),
            Box::new(m20261118_000156_bank_detail_vault::Migration),
            Box::new(m20261119_000157_party_terms_link::Migration),
            Box::new(m20261119_000158_ai_run_profile::Migration),
            Box::new(m20261119_000159_party_commercial_fields::Migration),
            Box::new(m20261119_000160_party_merge_and_duplicate_keys::Migration),
            Box::new(m20261119_000161_item_master_links::Migration),
            Box::new(m20261119_000162_ai_run_origin::Migration),
            Box::new(m20261119_000163_agent_run_automations::Migration),
            Box::new(m20261119_000164_agent_run_trigger_slot::Migration),
            Box::new(m20261120_000165_inbound_email::Migration),
            Box::new(m20261120_000166_ai_run_accounting::Migration),
            Box::new(m20261120_000167_journal_reversal_once::Migration),
            Box::new(m20261120_000168_ai_activity_followups::Migration),
            Box::new(m20261120_000169_suggestion_accept_attempt::Migration),
            Box::new(m20261120_000170_ai_activity_indexes::Migration),
            Box::new(m20261120_000171_notification_cursors::Migration),
            Box::new(m20261120_000300_document_tax_determination::Migration),
            Box::new(m20261120_000400_inventory_account_roles::Migration),
            Box::new(m20261120_000401_inventory_vendor_return_kind::Migration),
            Box::new(m20261120_000402_sales_orders::Migration),
            Box::new(m20261120_000403_inventory_replenishment::Migration),
            Box::new(m20261202_000404_ai_message_feedback::Migration),
            Box::new(m20261208_000405_desktop_agent::Migration),
            Box::new(m20261225_000406_line_tax_charge_basis::Migration),
            Box::new(m20261226_000407_bank_statement_formats::Migration),
            Box::new(m20261226_000408_bank_rules::Migration),
            Box::new(m20261225_000419_chart_account_parents::Migration),
            Box::new(m20261225_000420_opening_balances::Migration),
            Box::new(m20261225_000421_setup_choices::Migration),
            Box::new(m20261225_000424_document_presentation::Migration),
            Box::new(m20261225_000425_customer_statements::Migration),
            Box::new(m20261225_000426_document_links::Migration),
            Box::new(m20261225_000427_delivery_messages::Migration),
            Box::new(m20261225_000428_email_preferences_and_notices::Migration),
            Box::new(m20261225_000429_dunning_policies::Migration),
            Box::new(m20261225_000431_ai_call_records::Migration),
            Box::new(m20261225_000453_workspace_exports::Migration),
            Box::new(m20261225_000454_webhooks::Migration),
            Box::new(m20261225_000410_payment_runs::Migration),
            Box::new(m20261225_000436_catalog_item_classifications::Migration),
            Box::new(m20261225_000437_line_tax_itc_eligibility::Migration),
            Box::new(m20261225_000438_gst_document_facts::Migration),
            Box::new(m20261225_000439_tax_registration_schemes::Migration),
            Box::new(m20261225_000440_party_withholding_profiles::Migration),
            Box::new(m20261225_000441_document_withholdings::Migration),
            Box::new(m20261225_000442_payment_withholdings::Migration),
            Box::new(m20261225_000461_client_imports::Migration),
            Box::new(m20261225_000411_bank_rule_pause::Migration),
            Box::new(m20261225_000412_cash_flow_classes::Migration),
            Box::new(m20261225_000413_gl_budgets::Migration),
            Box::new(m20261225_000469_tax_filing_preferences::Migration),
            Box::new(m20261225_000470_tax_return_versions::Migration),
            Box::new(m20261225_000471_gstr2b_statements::Migration),
            Box::new(m20261225_000472_tax_return_filings::Migration),
            Box::new(m20261225_000473_tax_return_settlements::Migration),
            Box::new(m20261225_000474_several_registrations::Migration),
            Box::new(m20261225_000414_bank_rule_purchase::Migration),
            Box::new(m20261225_000475_claim_line_purchase::Migration),
            Box::new(m20261225_000476_tax_return_trigger::Migration),
            Box::new(m20261225_000496_client_import_attempts::Migration),
            Box::new(m20261225_000477_claim_line_supplier::Migration),
            Box::new(m20261225_000497_paid_by_hand::Migration),
            Box::new(m20261225_000446_payroll::Migration),
            Box::new(m20261225_000447_salary_payment_runs::Migration),
            Box::new(m20261225_000448_payroll_structures::Migration),
            Box::new(m20261225_000449_payroll_liabilities::Migration),
        ]
    }
}
