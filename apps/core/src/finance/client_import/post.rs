//! `setup.import.post`: an approved import, posted as one command.
//!
//! The worker runs it as the person who approved it, with the access they have
//! at that moment. Everything is planned again inside the transaction, under a
//! lock on the chart, and nothing is written unless the plan is the one that
//! was approved.

use std::collections::HashMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::plan::{Plan, PlannedParty, LIMITS};
use super::store;
use crate::db::DbRegistry;
use crate::finance::accounts::chart_plan;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandTarget, PostingScope};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, NewEffect};
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::master_data::import::{self, CommitRow};
use crate::finance::commercial::master_data::parties;
use crate::finance::commercial::master_data::types::{PartyRoleKind, PartyUpdateSpec};
use crate::finance::context::AccountingDate;
use crate::finance::setup::{envelope, opening, require};
use crate::workspaces::sql;

pub const OP_POST: &str = "setup.import.post";

/// The access posting this plan takes: what doing each part by hand takes.
pub fn require_access(ctx: &ResolvedExecutionContext, plan: &Plan) -> Result<(), CommandError> {
    require(ctx, cap::JOURNAL_POST)?;
    if plan.parties.iter().any(|p| p.creates || p.gains_role) {
        require(ctx, cap::PARTY_WRITE)?;
    }
    if !plan.batch.receivables.is_empty() {
        require(ctx, cap::INVOICE_ISSUE)?;
    }
    if !plan.batch.payables.is_empty() {
        require(ctx, cap::BILL_POST)?;
    }
    Ok(())
}

/// Create the new contacts; each stand-in id's real one.
async fn create_parties(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    plan: &Plan,
) -> Result<HashMap<Uuid, Uuid>, CommandError> {
    let new: Vec<&PlannedParty> = plan.parties.iter().filter(|p| p.creates).collect();
    let mut ids = HashMap::with_capacity(new.len());
    for chunk in new.chunks(import::MAX_ROWS) {
        let rows: Vec<CommitRow> = chunk
            .iter()
            .map(|p| CommitRow {
                row: p.row.clone(),
                create: true,
                party_id: None,
                expected_version: None,
            })
            .collect();
        let report = import::apply(tx, inv, &rows).await?;
        if report.party_ids.len() != chunk.len() {
            return Err(CommandError::dependency("import_contacts_created"));
        }
        ids.extend(chunk.iter().map(|p| p.party_id).zip(report.party_ids));
    }
    Ok(ids)
}

/// An existing contact that now owes, or is owed, for the first time.
async fn add_role(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    party: &PlannedParty,
) -> Result<(), CommandError> {
    let version: i64 = tx
        .query_one(sql(
            "SELECT row_version FROM parties WHERE party_id = $1 FOR UPDATE",
            vec![party.party_id.into()],
        ))
        .await?
        .ok_or_else(|| CommandError::not_found("parties", party.party_id))?
        .try_get("", "row_version")?;
    let mut open_roles = Vec::new();
    if party.customer {
        open_roles.push(PartyRoleKind::Customer);
    }
    if party.vendor {
        open_roles.push(PartyRoleKind::Vendor);
    }
    parties::update(
        tx,
        inv,
        &PartyUpdateSpec {
            party_id: party.party_id,
            expected_version: version,
            display_name: None,
            status: None,
            notes: None,
            default_payment_terms_id: None,
            credit_limit: None,
            default_currency: None,
            tax_treatment: None,
            clear_fields: vec![],
            remove_address_ids: vec![],
            remove_channel_ids: vec![],
            remove_tax_identities: vec![],
            acknowledge_duplicates: false,
            open_roles,
            close_roles: vec![],
            addresses: vec![],
            channels: vec![],
            tax_identities: vec![],
        },
    )
    .await?;
    Ok(())
}

async fn write(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    import_id: Uuid,
    version: i32,
    digest: &str,
) -> Result<(Value, Vec<BusinessId>, Vec<NewEffect>), CommandError> {
    let ctx = &inv.context;
    chart_plan::lock_chart(tx).await?;
    let found = store::locked(tx, import_id)
        .await?
        .ok_or_else(|| CommandError::not_found("client_imports", import_id))?;
    if found.state != "POSTING" || found.version != version {
        return Err(CommandError::forbidden("import_not_waiting_to_post"));
    }
    let (plan, books) = store::planned_with_books(tx, ctx, &found).await?;
    if let Some(first) = plan.problems.first() {
        return Err(CommandError::forbidden(format!("import_problem:{first}")));
    }
    if plan.digest() != digest {
        return Err(CommandError::forbidden("import_plan_changed"));
    }
    require_access(ctx, &plan)?;

    let applied = chart_plan::apply(
        tx,
        &ctx.tenant_id().to_string(),
        &plan.chart,
        &books.accounts,
    )
    .await?;
    let ids = create_parties(tx, inv, &plan).await?;
    for party in plan.parties.iter().filter(|p| p.gains_role) {
        add_role(tx, inv, party).await?;
    }
    let mut batch = plan.batch.clone();
    for item in batch
        .receivables
        .iter_mut()
        .chain(batch.payables.iter_mut())
    {
        if let Some(id) = ids.get(&item.party_id) {
            item.party_id = *id;
        }
    }
    let (posted, mut business_ids, effects) =
        opening::write_post(tx, inv, &batch, found.book_id, LIMITS).await?;
    let batch_id = posted["batch_id"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .ok_or_else(|| CommandError::dependency("import_batch_id"))?;
    tx.execute(sql(
        "UPDATE client_imports SET state = 'POSTED', batch_id = $2, lease_until = NULL, \
                problem = NULL, updated_at = NOW() WHERE import_id = $1",
        vec![import_id.into(), batch_id.into()],
    ))
    .await?;
    // Thousands of documents are listed as the command's effects; what it is
    // about is the batch.
    business_ids.retain(|id| id.kind != "COMMERCIAL_DOCUMENT");
    Ok((
        json!({
            "import_id": import_id.to_string(),
            "batch_id": batch_id.to_string(),
            "as_of_date": found.as_of.to_string(),
            "accounts_created": applied.created,
            "contacts_created": ids.len(),
            "open_invoices": batch.receivables.len(),
            "open_bills": batch.payables.len(),
            "journal_id": posted["journal_id"],
            "totals": posted["totals"],
        }),
        business_ids,
        effects,
    ))
}

/// Post the import `ctx`'s person approved. The key is the approval's, so a
/// worker that comes back to it gets the first result.
pub async fn post(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    found: &store::Import,
    digest: String,
) -> Result<Execution, CommandError> {
    let (import_id, version) = (found.id, found.version);
    let mut env = envelope(
        ctx,
        OP_POST,
        &format!("client-import:{import_id}:{version}"),
        json!({
            "import_id": import_id.to_string(),
            "version": version,
            "plan_digest": digest,
        }),
        Some(CommandTarget {
            resource_kind: "client_imports".to_string(),
            resource_id: import_id.to_string(),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: AccountingDate::from_naive(found.as_of),
            book_ids: vec![found.book_id],
        }),
    );
    env.book_id = Some(found.book_id);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (result, ids, effects) = write(tx, &inv, import_id, version, &digest).await?;
            Ok(uow::succeeded(result, ids, effects))
        })
    })
    .await
}
