//! Container-suite proofs for party and item data (roadmap Phase 4,
//! `.kiro/specs/party-item-data/`). The assertions live in
//! `tests/support/party_item_cases.rs` and are shared with
//! `tests/party_item_data_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL.

mod common;
mod finance_harness;

#[path = "../../tests/support/party_item_cases.rs"]
mod cases;

use cases::Tenant;
use finance_harness::fixtures::FinanceHarness;
use sea_orm::ConnectionTrait;
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;

fn skip() -> bool {
    common::docker_tests_disabled()
}

async fn tenant(harness: &FinanceHarness, label: &str) -> Tenant {
    let fixture = harness.pool_tenant(label).await;
    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");
    harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('EUR','DE',1,'service')",
            fixture.table("workspace_preferences")
        ))
        .await
        .expect("workspace preferences seed");
    let owner = Uuid::new_v4();
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@party.test','!external-auth','','')"
        ))
        .await
        .unwrap();
    let scopes = format!(
        "ARRAY[{}]::text[]",
        OWNER_SCOPES
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    );
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{}','COMPANY_OWNER',{scopes})",
            fixture.tenant_id
        ))
        .await
        .unwrap();
    let mapped = identity::map_existing_tenant(&harness.registry, fixture.tenant_id)
        .await
        .expect("map tenant");
    let ht = harness.begin_tx(&fixture).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.commit().await.expect("book commit");
    let tctx = fixture.ctx(&owner.to_string());
    let ctx = authorization::resolve_rest(
        &harness.registry,
        &tctx,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("party-item-data".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    Tenant {
        schema: fixture.schema.clone(),
        tctx,
        ctx,
    }
}

async fn boot(label: &str) -> Option<(FinanceHarness, Tenant)> {
    if skip() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let harness = FinanceHarness::boot(label).await?;
    let t = tenant(&harness, label).await;
    Some((harness, t))
}

macro_rules! container_case {
    ($name:ident, $label:literal) => {
        #[tokio::test]
        async fn $name() {
            let Some((h, t)) = boot($label).await else {
                return;
            };
            cases::$name(&h.registry, &t).await;
            h.shutdown().await;
        }
    };
}

container_case!(p1_party_record_round_trips, "party-p1");
container_case!(
    p2_editing_an_address_or_channel_by_id_never_adds_a_row,
    "party-p2"
);
container_case!(p1b_default_terms_must_exist_in_the_entity, "party-p1b");
container_case!(p3_tax_identities_are_validated_and_stored_normalized, "party-p3");
container_case!(p4_state_mismatch_and_missing_gstin_are_warnings_not_errors, "party-p4");
container_case!(p5_credit_limit_currency_and_treatment_round_trip, "party-p5");
container_case!(p7_name_key_ignores_case_punctuation_spacing_and_legal_suffixes, "party-p7");
container_case!(p6_duplicates_are_found_by_tax_number_name_and_email, "party-p6");
container_case!(p8_merge_unions_records_and_rewrites_no_posted_document, "party-p8");
container_case!(p10_clearing_and_removing_fields_removes_them_everywhere, "party-p10");
container_case!(p11_reactivating_restores_the_same_party, "party-p11");
container_case!(p12_import_previews_without_writing_and_commits_exactly_the_preview, "party-p12");
container_case!(p13_bulk_update_applies_and_reports_skipped_parties, "party-p13");
container_case!(p14_item_master_links_codes_and_stock, "party-p14");
container_case!(p15_editing_an_item_never_rewrites_a_document_line, "party-p15");
