//! Bank-account domain — the entity-scoped account model (§12.1). One
//! row per declared account, `account_key` stable per entity; the raw
//! account number never lands here — `external_ref_masked` is masked
//! display only (same rule as C01 beneficiary details, §19.2).
//! `posting_role` + the optional account ids are the DECLARED link to
//! the chart of accounts — K01 stores the declaration; K02/K03 consume
//! it when matching/posting (this lane never posts).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::BankingError;
use super::rowutil::{self, opt_str, opt_uuid, req_i64, req_str, req_uuid};
use super::types::{
    AccountStatus, BankAccountRow, BankAccountSpec, BankAccountUpdateSpec, MAX_ACCOUNT_KEY_LEN,
    MAX_NAME_LEN, MAX_REF_LEN,
};
use crate::finance::commands::uow::Invocation;

const COLS: &str = "bank_account_id::text, entity_id::text, party_id::text, \
     account_key, display_name, institution, currency, external_ref_masked, \
     connector, posting_role, ledger_account_id::text, clearing_account_id::text, \
     status, row_version::text";

fn row_of(r: &sea_orm::QueryResult) -> Result<BankAccountRow, BankingError> {
    Ok(BankAccountRow {
        bank_account_id: req_uuid(opt_str(r, "bank_account_id")?, "bank_account_id")?,
        entity_id: req_uuid(opt_str(r, "entity_id")?, "entity_id")?,
        party_id: opt_uuid(opt_str(r, "party_id")?, "party_id")?,
        account_key: req_str(r, "account_key")?,
        display_name: req_str(r, "display_name")?,
        institution: opt_str(r, "institution")?,
        currency: req_str(r, "currency")?,
        external_ref_masked: req_str(r, "external_ref_masked")?,
        connector: req_str(r, "connector")?,
        posting_role: req_str(r, "posting_role")?,
        ledger_account_id: opt_uuid(opt_str(r, "ledger_account_id")?, "ledger_account_id")?,
        clearing_account_id: opt_uuid(opt_str(r, "clearing_account_id")?, "clearing_account_id")?,
        status: req_str(r, "status")?,
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get(
    tx: &DatabaseTransaction,
    id: Uuid,
) -> Result<Option<BankAccountRow>, BankingError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!("SELECT {COLS} FROM bank_accounts WHERE bank_account_id = $1::uuid"),
            vec![id.to_string().into()],
        ))
        .await
        .map_err(BankingError::storage)?;
    row.map(|r| row_of(&r)).transpose()
}

pub async fn get_for_update(
    tx: &DatabaseTransaction,
    id: Uuid,
) -> Result<Option<BankAccountRow>, BankingError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!(
                "SELECT {COLS} FROM bank_accounts WHERE bank_account_id = $1::uuid FOR UPDATE"
            ),
            vec![id.to_string().into()],
        ))
        .await
        .map_err(BankingError::storage)?;
    row.map(|r| row_of(&r)).transpose()
}

/// Same key resolves to an existing row → adopt only when the recorded
/// material matches byte-for-byte; divergent material under the same key
/// is IDEMPOTENCY_CONFLICT, never a silent second account.
fn material_matches(row: &BankAccountRow, spec: &BankAccountSpec) -> bool {
    row.display_name == spec.display_name
        && row.institution == spec.institution
        && row.currency == spec.currency
        && row.external_ref_masked == spec.external_ref_masked
        && row.connector == spec.connector.as_str()
        && row.posting_role == spec.posting_role.as_str()
        && row.ledger_account_id == spec.ledger_account_id
        && row.clearing_account_id == spec.clearing_account_id
        && row.party_id == spec.party_id
}

fn validate(spec: &BankAccountSpec) -> Result<(), BankingError> {
    // `bank_accounts.account_key` is VARCHAR(128) — count chars, not
    // bytes, so a valid key never fails at the insert.
    if spec.account_key.is_empty() || spec.account_key.chars().count() > MAX_ACCOUNT_KEY_LEN {
        return Err(BankingError::forbidden("account_key_bounds"));
    }
    if spec.display_name.is_empty() || spec.display_name.len() > MAX_NAME_LEN {
        return Err(BankingError::forbidden("display_name_bounds"));
    }
    if spec
        .institution
        .as_ref()
        .map(|s| s.len() > MAX_NAME_LEN)
        .unwrap_or(false)
    {
        return Err(BankingError::forbidden("institution_bounds"));
    }
    if spec.external_ref_masked.is_empty() || spec.external_ref_masked.len() > MAX_REF_LEN {
        return Err(BankingError::forbidden("external_ref_bounds"));
    }
    if crate::finance::context::CurrencyCode::parse(&spec.currency).is_err() {
        return Err(BankingError::forbidden("currency_invalid"));
    }
    Ok(())
}

async fn party_exists(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    party_id: Uuid,
) -> Result<bool, BankingError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM parties WHERE entity_id = $1::uuid AND party_id = $2::uuid",
            vec![entity_id.to_string().into(), party_id.to_string().into()],
        ))
        .await
        .map_err(BankingError::storage)?
        .ok_or_else(|| BankingError::dependency("party_probe"))?;
    Ok(req_i64(&row, "n")? > 0)
}

/// `banking.account.open` — deterministic id + `account_key` claim:
/// replay/adopt on identical material, conflict on divergence.
pub async fn open(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &BankAccountSpec,
) -> Result<(BankAccountRow, bool), BankingError> {
    validate(spec)?;
    let entity_id = inv.envelope.entity_id;
    if let Some(party_id) = spec.party_id {
        if !party_exists(tx, entity_id, party_id).await? {
            return Err(BankingError::not_found("party", party_id));
        }
    }
    let id = digest::bank_account_id(&entity_id, &spec.account_key);
    if let Some(existing) = get_for_update(tx, id).await? {
        if material_matches(&existing, spec) {
            return Ok((existing, true));
        }
        return Err(BankingError::idempotency_conflict(
            "bank_account",
            spec.account_key.clone(),
        ));
    }
    let ctx = &inv.context;
    tx.execute(rowutil::stmt(
        "INSERT INTO bank_accounts \
         (bank_account_id, entity_id, party_id, account_key, display_name, \
          institution, currency, external_ref_masked, connector, posting_role, \
          ledger_account_id, clearing_account_id, status, opened_command_id, \
          opened_by_kind, opened_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, $9, $10, \
                 $11::uuid, $12::uuid, 'ACTIVE', $13::uuid, $14, $15::uuid)",
        vec![
            id.to_string().into(),
            entity_id.to_string().into(),
            spec.party_id.map(|p| p.to_string()).into(),
            spec.account_key.clone().into(),
            spec.display_name.clone().into(),
            spec.institution.clone().into(),
            spec.currency.clone().into(),
            spec.external_ref_masked.clone().into(),
            spec.connector.as_str().into(),
            spec.posting_role.as_str().into(),
            spec.ledger_account_id.map(|u| u.to_string()).into(),
            spec.clearing_account_id.map(|u| u.to_string()).into(),
            inv.command_id.to_string().into(),
            ctx.principal().kind_str().into(),
            ctx.principal().id().to_string().into(),
        ],
    ))
    .await
    .map_err(BankingError::storage)?;
    let row = get(tx, id)
        .await?
        .ok_or_else(|| BankingError::dependency("account_inserted_vanished"))?;
    Ok((row, false))
}

/// `banking.account.update` — optimistic-gated mutation of the mutable
/// surface only; `Active → Closed` is the one status move (terminal).
pub async fn update(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &BankAccountUpdateSpec,
) -> Result<BankAccountRow, BankingError> {
    let current = get_for_update(tx, spec.bank_account_id)
        .await?
        .ok_or_else(|| BankingError::not_found("bank_account", spec.bank_account_id))?;
    if current.entity_id != inv.envelope.entity_id {
        return Err(BankingError::not_found(
            "bank_account",
            spec.bank_account_id,
        ));
    }
    if current.row_version != spec.expected_version {
        return Err(BankingError::version_conflict(
            "bank_account",
            spec.bank_account_id,
        ));
    }
    if let Some(status) = spec.status {
        if current.status == AccountStatus::Closed.as_str() && status != AccountStatus::Closed {
            return Err(BankingError::forbidden("account_reopen"));
        }
    }
    if let Some(party_id) = spec.party_id {
        if !party_exists(tx, inv.envelope.entity_id, party_id).await? {
            return Err(BankingError::not_found("party", party_id));
        }
    }

    let display_name = spec
        .display_name
        .clone()
        .unwrap_or_else(|| current.display_name.clone());
    if display_name.is_empty() || display_name.len() > MAX_NAME_LEN {
        return Err(BankingError::forbidden("display_name_bounds"));
    }
    let institution = spec.institution.clone().or(current.institution.clone());
    let status = spec
        .status
        .map(|s| s.as_str().to_string())
        .unwrap_or(current.status.clone());
    let closed_at_sql = if status == AccountStatus::Closed.as_str() {
        "COALESCE(closed_at, NOW())"
    } else {
        "closed_at"
    };

    tx.execute(rowutil::stmt(
        &format!(
            "UPDATE bank_accounts SET \
               display_name = $3, institution = $4, ledger_account_id = $5::uuid, \
               clearing_account_id = $6::uuid, party_id = $7::uuid, status = $8, \
               closed_at = {closed_at_sql}, updated_at = NOW(), \
               row_version = row_version + 1 \
             WHERE bank_account_id = $1::uuid AND entity_id = $2::uuid"
        ),
        vec![
            spec.bank_account_id.to_string().into(),
            inv.envelope.entity_id.to_string().into(),
            display_name.into(),
            institution.into(),
            spec.ledger_account_id
                .or(current.ledger_account_id)
                .map(|u| u.to_string())
                .into(),
            spec.clearing_account_id
                .or(current.clearing_account_id)
                .map(|u| u.to_string())
                .into(),
            spec.party_id
                .or(current.party_id)
                .map(|u| u.to_string())
                .into(),
            status.into(),
        ],
    ))
    .await
    .map_err(BankingError::storage)?;
    get(tx, spec.bank_account_id)
        .await?
        .ok_or_else(|| BankingError::dependency("account_updated_vanished"))
}
