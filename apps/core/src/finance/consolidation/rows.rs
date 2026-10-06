//! Tenant-local row layer for `cons_*` tables. Identity is always
//! deterministic — `cons_group_id`, `member_id`, `rule_id`, `run_id`,
//! journal and line ids are `commands::digest` derivations of the command
//! identity so a replay names the same rows.
//!
//! Inserts are `INSERT … ON CONFLICT DO NOTHING` + read-back (the lane's
//! claim idempotency pattern); updates carry `version = version + 1`
//! under the trigger's CAS check.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::ConsError;
use super::rowutil as ru;
use super::types::*;

/// `sha256` namespace-truncation — the dep-free deterministic id
/// derivation every lane uses (mirrors `intercompany::rows::operation_id`).
fn derive(namespace: &str, key: &str) -> Uuid {
    let digest = crate::finance::commands::digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// Deterministic group identity — `sha256` over (entity, code) so a
/// replayed `group.create` names the same row.
pub fn group_id(entity_id: &Uuid, code: &str) -> Uuid {
    derive(
        "ledgermind/finance/consolidation/group/v1",
        &format!("{entity_id}:{code}"),
    )
}

pub fn member_id(cons_group_id: &Uuid, source_entity_id: &Uuid) -> Uuid {
    derive(
        "ledgermind/finance/consolidation/member/v1",
        &format!("{cons_group_id}:{source_entity_id}"),
    )
}

pub fn rule_id(cons_group_id: &Uuid, due_to_account: &str, due_from_account: &str) -> Uuid {
    derive(
        "ledgermind/finance/consolidation/rule/v1",
        &format!("{cons_group_id}:{due_to_account}:{due_from_account}"),
    )
}

/// The run's identity derives from the command — a replayed
/// `run.execute` names the same run row.
pub fn run_id(command_id: &Uuid) -> Uuid {
    crate::finance::commands::digest::effect_identity(command_id, "cons-run:0")
}

// ---------------------------------------------------------------------------
// cons_groups
// ---------------------------------------------------------------------------

const GROUP_COLS: &str = "cons_group_id::text AS cons_group_id, entity_id::text AS entity_id, \
 code, name, reporting_currency::text AS reporting_currency, \
 rate_version_id::text AS rate_version_id, rounding_account, \
 status::text AS status, next_group_seq::text AS next_group_seq, \
 version::text AS version, created_by::text AS created_by, \
 created_command_id::text AS created_command_id";

fn group_from(row: &sea_orm::QueryResult) -> Result<ConsGroup, ConsError> {
    Ok(ConsGroup {
        cons_group_id: ru::req_uuid(row, "cons_group_id")?,
        entity_id: ru::req_uuid(row, "entity_id")?,
        code: ru::req_str(row, "code")?,
        name: ru::req_str(row, "name")?,
        reporting_currency: ru::req_str(row, "reporting_currency")?,
        rate_version_id: ru::opt_uuid(row, "rate_version_id")?,
        rounding_account: ru::opt_str(row, "rounding_account")?,
        status: GroupStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| ConsError::dependency("group_status_decode"))?,
        next_group_seq: ru::req_str(row, "next_group_seq")?
            .parse()
            .map_err(|_| ConsError::dependency("next_group_seq_decode"))?,
        version: ru::req_str(row, "version")?
            .parse()
            .map_err(|_| ConsError::dependency("version_decode"))?,
        created_by: ru::req_uuid(row, "created_by")?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
    })
}

/// Insert the group row; `false` = the natural key already exists.
pub async fn insert_group(tx: &DatabaseTransaction, g: &ConsGroup) -> Result<bool, ConsError> {
    let res = tx
        .execute(ru::stmt(
            "INSERT INTO cons_groups \
             (cons_group_id, entity_id, code, name, reporting_currency, \
              rate_version_id, rounding_account, status, next_group_seq, \
              version, created_by, created_command_id) \
             VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6::uuid,$7,$8,1,1,$9::uuid,$10::uuid) \
             ON CONFLICT DO NOTHING",
            vec![
                g.cons_group_id.to_string().into(),
                g.entity_id.to_string().into(),
                g.code.clone().into(),
                g.name.clone().into(),
                g.reporting_currency.clone().into(),
                g.rate_version_id.map(|u| u.to_string()).into(),
                g.rounding_account.clone().into(),
                g.status.as_str().into(),
                g.created_by.to_string().into(),
                g.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn get_group(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
) -> Result<Option<ConsGroup>, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            &format!("SELECT {GROUP_COLS} FROM cons_groups WHERE cons_group_id = $1::uuid"),
            vec![cons_group_id.to_string().into()],
        ))
        .await?;
    row.map(|r| group_from(&r)).transpose()
}

/// The group row under its lock — runs and config writes serialize on it
/// (the documented business-aggregate lock position).
pub async fn get_group_for_update(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
) -> Result<Option<ConsGroup>, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {GROUP_COLS} FROM cons_groups WHERE cons_group_id = $1::uuid \
                 FOR UPDATE"
            ),
            vec![cons_group_id.to_string().into()],
        ))
        .await?;
    row.map(|r| group_from(&r)).transpose()
}

/// Transition + config edits under the CAS guard.
pub async fn update_group(tx: &DatabaseTransaction, g: &ConsGroup) -> Result<(), ConsError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE cons_groups SET \
                name = $3, rate_version_id = $4::uuid, rounding_account = $5, \
                status = $6, next_group_seq = $7, version = version + 1, \
                updated_at = NOW() \
             WHERE cons_group_id = $1::uuid AND version = $2",
            vec![
                g.cons_group_id.to_string().into(),
                g.version.into(),
                g.name.clone().into(),
                g.rate_version_id.map(|u| u.to_string()).into(),
                g.rounding_account.clone().into(),
                g.status.as_str().into(),
                g.next_group_seq.into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ConsError::version_conflict("cons_groups", g.cons_group_id));
    }
    Ok(())
}

/// Status-filtered keyset read for pickers/inspectors — callers should
/// never need a pasted UUID to discover a group.
pub async fn list_groups(
    tx: &DatabaseTransaction,
    status: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> Result<Vec<ConsGroup>, ConsError> {
    let mut sql = format!("SELECT {GROUP_COLS} FROM cons_groups WHERE true");
    let mut params: Vec<sea_orm::Value> = Vec::new();
    let mut i = 1;
    if let Some(s) = status {
        sql += &format!(" AND status = ${i}");
        params.push(s.to_string().into());
        i += 1;
    }
    if let Some(c) = cursor {
        sql += &format!(" AND cons_group_id::text > ${i}");
        params.push(c.to_string().into());
        i += 1;
    }
    sql += &format!(" ORDER BY cons_group_id LIMIT ${i}");
    params.push(limit.clamp(1, 200).into());
    tx.query_all(ru::stmt(&sql, params))
        .await?
        .iter()
        .map(group_from)
        .collect()
}

/// Advance the group journal head by `n` under the row lock the caller
/// already holds — returns the first assigned `group_seq`.
pub async fn take_group_seqs(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
    n: i64,
) -> Result<i64, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            "UPDATE cons_groups SET next_group_seq = next_group_seq + $2, \
                version = version + 1, updated_at = NOW() \
             WHERE cons_group_id = $1::uuid \
             RETURNING (next_group_seq - $2)::text AS first",
            vec![cons_group_id.to_string().into(), n.into()],
        ))
        .await?
        .ok_or_else(|| ConsError::version_conflict("cons_groups", cons_group_id))?;
    ru::req_str(&row, "first")?
        .parse()
        .map_err(|_| ConsError::dependency("group_seq_decode"))
}

// ---------------------------------------------------------------------------
// cons_group_members
// ---------------------------------------------------------------------------

const MEMBER_COLS: &str = "member_id::text AS member_id, cons_group_id::text AS cons_group_id, \
 source_entity_id::text AS source_entity_id, source_tenant_id::text AS source_tenant_id, \
 source_book_id::text AS source_book_id, ownership_pct::text AS ownership_pct, \
 effective_from::text AS effective_from, effective_to::text AS effective_to, \
 included::text AS included, status::text AS status, \
 authorized_by::text AS authorized_by, authorized_principal_kind, \
 authorized_membership_id::text AS authorized_membership_id, \
 authorized_version::text AS authorized_version, version::text AS version, \
 created_command_id::text AS created_command_id";

fn member_from(row: &sea_orm::QueryResult) -> Result<ConsMember, ConsError> {
    Ok(ConsMember {
        member_id: ru::req_uuid(row, "member_id")?,
        cons_group_id: ru::req_uuid(row, "cons_group_id")?,
        source_entity_id: ru::req_uuid(row, "source_entity_id")?,
        source_tenant_id: ru::req_uuid(row, "source_tenant_id")?,
        source_book_id: ru::req_uuid(row, "source_book_id")?,
        ownership_pct: ru::req_dec(row, "ownership_pct")?,
        effective_from: ru::req_date(row, "effective_from")?,
        effective_to: ru::opt_date(row, "effective_to")?,
        included: ru::opt_bool(row, "included")?.unwrap_or(false),
        status: MemberStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| ConsError::dependency("member_status_decode"))?,
        authorized_by: ru::req_uuid(row, "authorized_by")?,
        authorized_principal_kind: ru::req_str(row, "authorized_principal_kind")?,
        authorized_membership_id: ru::req_uuid(row, "authorized_membership_id")?,
        authorized_version: ru::req_str(row, "authorized_version")?
            .parse()
            .map_err(|_| ConsError::dependency("authorized_version_decode"))?,
        version: ru::req_str(row, "version")?
            .parse()
            .map_err(|_| ConsError::dependency("version_decode"))?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
    })
}

pub async fn insert_member(tx: &DatabaseTransaction, m: &ConsMember) -> Result<bool, ConsError> {
    let res = tx
        .execute(ru::stmt(
            "INSERT INTO cons_group_members \
             (member_id, cons_group_id, source_entity_id, source_tenant_id, \
              source_book_id, ownership_pct, effective_from, effective_to, \
              included, status, authorized_by, authorized_principal_kind, \
              authorized_membership_id, authorized_version, version, created_command_id) \
             VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6::numeric, \
                     $7::date,$8::date,$9,$10,$11::uuid,$12,$13::uuid,$14,1,$15::uuid) \
             ON CONFLICT DO NOTHING",
            vec![
                m.member_id.to_string().into(),
                m.cons_group_id.to_string().into(),
                m.source_entity_id.to_string().into(),
                m.source_tenant_id.to_string().into(),
                m.source_book_id.to_string().into(),
                ru::money(&m.ownership_pct),
                m.effective_from.to_db_string().into(),
                m.effective_to.map(|d| d.to_db_string()).into(),
                m.included.into(),
                m.status.as_str().into(),
                m.authorized_by.to_string().into(),
                m.authorized_principal_kind.clone().into(),
                m.authorized_membership_id.to_string().into(),
                m.authorized_version.into(),
                m.created_command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn list_members(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
) -> Result<Vec<ConsMember>, ConsError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {MEMBER_COLS} FROM cons_group_members \
                 WHERE cons_group_id = $1::uuid ORDER BY source_entity_id"
            ),
            vec![cons_group_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(member_from).collect()
}

pub async fn get_member(
    tx: &DatabaseTransaction,
    member_id: &Uuid,
) -> Result<Option<ConsMember>, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            &format!("SELECT {MEMBER_COLS} FROM cons_group_members WHERE member_id = $1::uuid"),
            vec![member_id.to_string().into()],
        ))
        .await?;
    row.map(|r| member_from(&r)).transpose()
}

/// Update the mutable member fields under the CAS guard.
pub async fn update_member(tx: &DatabaseTransaction, m: &ConsMember) -> Result<(), ConsError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE cons_group_members SET \
                included = $3, effective_from = $4::date, effective_to = $5::date, \
                status = $6, version = version + 1, updated_at = NOW() \
             WHERE member_id = $1::uuid AND version = $2",
            vec![
                m.member_id.to_string().into(),
                m.version.into(),
                m.included.into(),
                m.effective_from.to_db_string().into(),
                m.effective_to.map(|d| d.to_db_string()).into(),
                m.status.as_str().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ConsError::version_conflict(
            "cons_group_members",
            m.member_id,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// cons_mappings
// ---------------------------------------------------------------------------

/// Upsert one mapping; bumps `version` on update under the CAS guard.
pub async fn put_mapping(
    tx: &DatabaseTransaction,
    spec: &MappingPutSpec,
    created_by: &Uuid,
    command_id: &Uuid,
) -> Result<(), ConsError> {
    tx.execute(ru::stmt(
        "INSERT INTO cons_mappings \
         (cons_group_id, source_entity_id, source_account_number, \
          group_account_number, status, version, created_by, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,'ACTIVE',1,$5::uuid,$6::uuid) \
         ON CONFLICT (cons_group_id, source_entity_id, source_account_number) \
         DO UPDATE SET group_account_number = EXCLUDED.group_account_number, \
            status = 'ACTIVE', version = cons_mappings.version + 1, \
            updated_at = NOW()",
        vec![
            spec.cons_group_id.to_string().into(),
            spec.source_entity_id.to_string().into(),
            spec.source_account_number.clone().into(),
            spec.group_account_number.clone().into(),
            created_by.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Mark one mapping RETIRED (re-PUT reactivates it).
pub async fn retire_mapping(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
    source_entity_id: &Uuid,
    source_account_number: &str,
) -> Result<(), ConsError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE cons_mappings SET status = 'RETIRED', \
                version = version + 1, updated_at = NOW() \
             WHERE cons_group_id = $1::uuid AND source_entity_id = $2::uuid \
               AND source_account_number = $3 AND status = 'ACTIVE'",
            vec![
                cons_group_id.to_string().into(),
                source_entity_id.to_string().into(),
                source_account_number.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ConsError::not_found("cons_mappings", source_account_number));
    }
    Ok(())
}

/// All ACTIVE mappings for the group — `(source_entity_id,
/// source_account_number) → group_account_number`.
pub async fn list_mappings(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
) -> Result<Vec<ConsMapping>, ConsError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT cons_group_id::text AS cons_group_id, \
                    source_entity_id::text AS source_entity_id, \
                    source_account_number, group_account_number, \
                    status::text AS status, version::text AS version \
             FROM cons_mappings WHERE cons_group_id = $1::uuid \
             ORDER BY source_entity_id, source_account_number",
            vec![cons_group_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(ConsMapping {
                cons_group_id: ru::req_uuid(r, "cons_group_id")?,
                source_entity_id: ru::req_uuid(r, "source_entity_id")?,
                source_account_number: ru::req_str(r, "source_account_number")?,
                group_account_number: ru::req_str(r, "group_account_number")?,
                status: ru::req_str(r, "status")?,
                version: ru::req_str(r, "version")?
                    .parse()
                    .map_err(|_| ConsError::dependency("version_decode"))?,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// cons_elimination_rules
// ---------------------------------------------------------------------------

const RULE_COLS: &str = "rule_id::text AS rule_id, cons_group_id::text AS cons_group_id, \
 kind::text AS kind, due_to_group_account, due_from_group_account, \
 status::text AS status, created_by::text AS created_by, \
 reviewed_by::text AS reviewed_by, version::text AS version";

fn rule_from(row: &sea_orm::QueryResult) -> Result<ConsEliminationRule, ConsError> {
    Ok(ConsEliminationRule {
        rule_id: ru::req_uuid(row, "rule_id")?,
        cons_group_id: ru::req_uuid(row, "cons_group_id")?,
        kind: EliminationKind::parse(&ru::req_str(row, "kind")?)
            .ok_or_else(|| ConsError::dependency("rule_kind_decode"))?,
        due_to_group_account: ru::req_str(row, "due_to_group_account")?,
        due_from_group_account: ru::req_str(row, "due_from_group_account")?,
        status: RuleStatus::parse(&ru::req_str(row, "status")?)
            .ok_or_else(|| ConsError::dependency("rule_status_decode"))?,
        created_by: ru::req_uuid(row, "created_by")?,
        reviewed_by: ru::opt_uuid(row, "reviewed_by")?,
        version: ru::req_str(row, "version")?
            .parse()
            .map_err(|_| ConsError::dependency("version_decode"))?,
    })
}

/// Insert a DRAFT rule; `false` = the natural key (the account pair)
/// already exists.
pub async fn insert_rule(
    tx: &DatabaseTransaction,
    r: &ConsEliminationRule,
    created_command_id: &Uuid,
) -> Result<bool, ConsError> {
    let res = tx
        .execute(ru::stmt(
            "INSERT INTO cons_elimination_rules \
             (rule_id, cons_group_id, kind, due_to_group_account, \
              due_from_group_account, status, created_by, created_command_id, \
              version) \
             VALUES ($1::uuid,$2::uuid,$3,$4,$5,'DRAFT',$6::uuid,$7::uuid,1) \
             ON CONFLICT DO NOTHING",
            vec![
                r.rule_id.to_string().into(),
                r.cons_group_id.to_string().into(),
                r.kind.as_str().into(),
                r.due_to_group_account.clone().into(),
                r.due_from_group_account.clone().into(),
                r.created_by.to_string().into(),
                created_command_id.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Review a DRAFT rule: arm it under a DIFFERENT principal (SoD) — the
/// trigger also hard-rejects self-review.
pub async fn review_rule(
    tx: &DatabaseTransaction,
    rule_id: &Uuid,
    reviewer: &Uuid,
    command_id: &Uuid,
) -> Result<(), ConsError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE cons_elimination_rules SET \
                status = 'ACTIVE', reviewed_by = $2::uuid, \
                reviewed_command_id = $3::uuid, \
                version = version + 1, updated_at = NOW() \
             WHERE rule_id = $1::uuid AND status = 'DRAFT' \
               AND created_by <> $2::uuid",
            vec![
                rule_id.to_string().into(),
                reviewer.to_string().into(),
                command_id.to_string().into(),
            ],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ConsError::forbidden("rule_review_self_or_state"));
    }
    Ok(())
}

pub async fn retire_rule(tx: &DatabaseTransaction, rule_id: &Uuid) -> Result<(), ConsError> {
    let res = tx
        .execute(ru::stmt(
            "UPDATE cons_elimination_rules SET status = 'RETIRED', \
                version = version + 1, updated_at = NOW() \
             WHERE rule_id = $1::uuid AND status <> 'RETIRED'",
            vec![rule_id.to_string().into()],
        ))
        .await?;
    if res.rows_affected() == 0 {
        return Err(ConsError::not_found("cons_elimination_rules", rule_id));
    }
    Ok(())
}

pub async fn list_rules(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
) -> Result<Vec<ConsEliminationRule>, ConsError> {
    let rows = tx
        .query_all(ru::stmt(
            &format!(
                "SELECT {RULE_COLS} FROM cons_elimination_rules \
                 WHERE cons_group_id = $1::uuid ORDER BY created_at"
            ),
            vec![cons_group_id.to_string().into()],
        ))
        .await?;
    rows.iter().map(rule_from).collect()
}

/// One rule by id — the entity-scope check happens on its group.
pub async fn get_rule(
    tx: &DatabaseTransaction,
    rule_id: &Uuid,
) -> Result<Option<ConsEliminationRule>, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            &format!(
                "SELECT {RULE_COLS} FROM cons_elimination_rules \
                 WHERE rule_id = $1::uuid"
            ),
            vec![rule_id.to_string().into()],
        ))
        .await?;
    row.map(|r| rule_from(&r)).transpose()
}

// ---------------------------------------------------------------------------
// cons_runs + cons_run_sources — append-only facts.
// ---------------------------------------------------------------------------

pub async fn insert_run(tx: &DatabaseTransaction, r: &ConsRun) -> Result<bool, ConsError> {
    let res = tx
        .execute(ru::stmt(
            "INSERT INTO cons_runs \
             (run_id, cons_group_id, cutoff_date, state, reporting_currency, \
              rate_version_id, blockers, manifest_digest, source_count, \
              journal_count, line_count, elimination_count, \
              created_command_id, created_by) \
             VALUES ($1::uuid,$2::uuid,$3::date,$4,$5,$6::uuid,$7::jsonb,$8, \
                     $9,$10,$11,$12,$13::uuid,$14::uuid) \
             ON CONFLICT DO NOTHING",
            vec![
                r.run_id.to_string().into(),
                r.cons_group_id.to_string().into(),
                r.cutoff_date.to_db_string().into(),
                r.state.as_str().into(),
                r.reporting_currency.clone().into(),
                r.rate_version_id.map(|u| u.to_string()).into(),
                sea_orm::Value::Json(Some(Box::new(r.blockers.clone()))),
                r.manifest_digest.clone().into(),
                r.source_count.into(),
                r.journal_count.into(),
                r.line_count.into(),
                r.elimination_count.into(),
                r.created_command_id.to_string().into(),
                r.created_by.to_string().into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn insert_run_source(
    tx: &DatabaseTransaction,
    s: &ConsRunSource,
) -> Result<(), ConsError> {
    tx.execute(ru::stmt(
        "INSERT INTO cons_run_sources \
         (run_id, member_id, source_entity_id, source_tenant_id, source_book_id, \
          status, reason, cutoff_date, head_seq, book_kind, book_lifecycle, \
          book_version, book_currency, book_policy_version, \
          entity_config_version, authorized_membership_id, authorized_version, \
          mapping_digest, journals_read, lines_read, ic_rows_read, observed_at) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5::uuid,$6,$7,$8::date,$9, \
                 $10,$11,$12,$13,$14,$15,$16::uuid,$17,$18,$19,$20,$21,$22::timestamptz) \
         ON CONFLICT DO NOTHING",
        vec![
            s.run_id.to_string().into(),
            s.member_id.to_string().into(),
            s.source_entity_id.to_string().into(),
            s.source_tenant_id.map(|u| u.to_string()).into(),
            s.source_book_id.to_string().into(),
            s.status.as_str().into(),
            s.reason.clone().into(),
            s.cutoff_date.to_db_string().into(),
            s.head_seq.into(),
            s.book_kind.clone().into(),
            s.book_lifecycle.clone().into(),
            s.book_version.into(),
            s.book_currency.clone().into(),
            s.book_policy_version.clone().into(),
            s.entity_config_version.into(),
            s.authorized_membership_id.map(|u| u.to_string()).into(),
            s.authorized_version.into(),
            s.mapping_digest.clone().into(),
            s.journals_read.into(),
            s.lines_read.into(),
            s.ic_rows_read.into(),
            s.observed_at.clone().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// One consolidation journal header — `group_seq` assigned from the group
/// head inside the same transaction.
#[allow(clippy::too_many_arguments)]
pub async fn insert_journal(
    tx: &DatabaseTransaction,
    cons_journal_id: &Uuid,
    run_id: &Uuid,
    cons_group_id: &Uuid,
    group_seq: i64,
    kind: ConsJournalKind,
    source_entity_id: Option<Uuid>,
    source_book_id: Option<Uuid>,
    source_journal_id: Option<Uuid>,
    description: &str,
) -> Result<(), ConsError> {
    tx.execute(ru::stmt(
        "INSERT INTO cons_journals \
         (cons_journal_id, run_id, cons_group_id, group_seq, journal_kind, \
          source_entity_id, source_book_id, source_journal_id, description) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::uuid,$7::uuid,$8::uuid,$9)",
        vec![
            cons_journal_id.to_string().into(),
            run_id.to_string().into(),
            cons_group_id.to_string().into(),
            group_seq.into(),
            kind.as_str().into(),
            source_entity_id.map(|u| u.to_string()).into(),
            source_book_id.map(|u| u.to_string()).into(),
            source_journal_id.map(|u| u.to_string()).into(),
            description.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// One consolidation journal line — both the reporting-currency amounts
/// and the verbatim functional provenance ride the row (drilldown).
#[allow(clippy::too_many_arguments)]
pub async fn insert_line(
    tx: &DatabaseTransaction,
    l: &super::build::ConsLine,
) -> Result<(), ConsError> {
    tx.execute(ru::stmt(
        "INSERT INTO cons_journal_lines \
         (cons_line_id, cons_journal_id, run_id, ordinal, line_kind, \
          group_account_number, debit_amount, credit_amount, currency, \
          source_entity_id, source_book_id, source_journal_id, source_line_id, \
          source_account_number, source_debit, source_credit, source_currency, \
          rate_version_id, rate_id, detail) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::numeric,$8::numeric,$9, \
                 $10::uuid,$11::uuid,$12::uuid,$13::uuid,$14,$15::numeric,$16::numeric,$17, \
                 $18::uuid,$19::uuid,$20::jsonb)",
        vec![
            l.cons_line_id.to_string().into(),
            l.cons_journal_id.to_string().into(),
            l.run_id.to_string().into(),
            l.ordinal.into(),
            l.line_kind.as_str().into(),
            l.group_account_number.clone().into(),
            ru::money(&l.debit),
            ru::money(&l.credit),
            l.currency.clone().into(),
            l.source_entity_id.map(|u| u.to_string()).into(),
            l.source_book_id.map(|u| u.to_string()).into(),
            l.source_journal_id.map(|u| u.to_string()).into(),
            l.source_line_id.map(|u| u.to_string()).into(),
            l.source_account_number.clone().into(),
            l.source_debit
                .map(|d| crate::render::format_money(&d))
                .into(),
            l.source_credit
                .map(|d| crate::render::format_money(&d))
                .into(),
            l.source_currency.clone().into(),
            l.rate_version_id.map(|u| u.to_string()).into(),
            l.rate_id.map(|u| u.to_string()).into(),
            sea_orm::Value::Json(Some(Box::new(l.detail.clone()))),
        ],
    ))
    .await?;
    Ok(())
}

/// One elimination disposition row per observed correlation.
#[allow(clippy::too_many_arguments)]
pub async fn insert_elimination(
    tx: &DatabaseTransaction,
    elimination_id: &Uuid,
    run_id: &Uuid,
    cons_group_id: &Uuid,
    rule_id: Option<Uuid>,
    correlation_id: &str,
    entity_a: &Uuid,
    entity_b: &Uuid,
    operation_id_a: Option<Uuid>,
    operation_id_b: Option<Uuid>,
    cons_journal_id: Option<Uuid>,
    status: EliminationStatus,
    reason: Option<&str>,
    amount_reporting: Option<&rust_decimal::Decimal>,
    detail: &serde_json::Value,
) -> Result<(), ConsError> {
    tx.execute(ru::stmt(
        "INSERT INTO cons_elimination_entries \
         (elimination_id, run_id, cons_group_id, rule_id, correlation_id, \
          entity_a, entity_b, operation_id_a, operation_id_b, cons_journal_id, \
          status, reason, amount_reporting, detail) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6::uuid,$7::uuid, \
                 $8::uuid,$9::uuid,$10::uuid,$11,$12,$13::numeric,$14::jsonb)",
        vec![
            elimination_id.to_string().into(),
            run_id.to_string().into(),
            cons_group_id.to_string().into(),
            rule_id.map(|u| u.to_string()).into(),
            correlation_id.to_string().into(),
            entity_a.to_string().into(),
            entity_b.to_string().into(),
            operation_id_a.map(|u| u.to_string()).into(),
            operation_id_b.map(|u| u.to_string()).into(),
            cons_journal_id.map(|u| u.to_string()).into(),
            status.as_str().into(),
            reason.map(|s| s.to_string()).into(),
            amount_reporting.map(crate::render::format_money).into(),
            sea_orm::Value::Json(Some(Box::new(detail.clone()))),
        ],
    ))
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Reads — the consolidation read model's own surface.
// ---------------------------------------------------------------------------

/// A run row for reads.
pub async fn get_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Option<ConsRun>, ConsError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT run_id::text AS run_id, cons_group_id::text AS cons_group_id, \
                    cutoff_date::text AS cutoff_date, state::text AS state, \
                    reporting_currency::text AS reporting_currency, \
                    rate_version_id::text AS rate_version_id, \
                    blockers::text AS blockers, manifest_digest, \
                    source_count::text AS source_count, \
                    journal_count::text AS journal_count, \
                    line_count::text AS line_count, \
                    elimination_count::text AS elimination_count, \
                    created_command_id::text AS created_command_id, \
                    created_by::text AS created_by \
             FROM cons_runs WHERE run_id = $1::uuid",
            vec![run_id.to_string().into()],
        ))
        .await?;
    row.map(|r| run_from(&r)).transpose()
}

fn run_from(row: &sea_orm::QueryResult) -> Result<ConsRun, ConsError> {
    let blockers_raw = ru::req_str(row, "blockers")?;
    Ok(ConsRun {
        run_id: ru::req_uuid(row, "run_id")?,
        cons_group_id: ru::req_uuid(row, "cons_group_id")?,
        cutoff_date: ru::req_date(row, "cutoff_date")?,
        state: RunState::parse(&ru::req_str(row, "state")?)
            .ok_or_else(|| ConsError::dependency("run_state_decode"))?,
        reporting_currency: ru::req_str(row, "reporting_currency")?,
        rate_version_id: ru::opt_uuid(row, "rate_version_id")?,
        blockers: serde_json::from_str(&blockers_raw)
            .map_err(|e| ConsError::dependency(format!("blockers_decode:{e}")))?,
        manifest_digest: ru::req_str(row, "manifest_digest")?,
        source_count: ru::req_str(row, "source_count")?
            .parse()
            .map_err(|_| ConsError::dependency("source_count_decode"))?,
        journal_count: ru::req_str(row, "journal_count")?
            .parse()
            .map_err(|_| ConsError::dependency("journal_count_decode"))?,
        line_count: ru::req_str(row, "line_count")?
            .parse()
            .map_err(|_| ConsError::dependency("line_count_decode"))?,
        elimination_count: ru::req_str(row, "elimination_count")?
            .parse()
            .map_err(|_| ConsError::dependency("elimination_count_decode"))?,
        created_command_id: ru::req_uuid(row, "created_command_id")?,
        created_by: ru::req_uuid(row, "created_by")?,
    })
}

/// Newest-first runs for a group.
pub async fn list_runs(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
    limit: i64,
) -> Result<Vec<ConsRun>, ConsError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT run_id::text AS run_id, cons_group_id::text AS cons_group_id, \
                    cutoff_date::text AS cutoff_date, state::text AS state, \
                    reporting_currency::text AS reporting_currency, \
                    rate_version_id::text AS rate_version_id, \
                    blockers::text AS blockers, manifest_digest, \
                    source_count::text AS source_count, \
                    journal_count::text AS journal_count, \
                    line_count::text AS line_count, \
                    elimination_count::text AS elimination_count, \
                    created_command_id::text AS created_command_id, \
                    created_by::text AS created_by \
             FROM cons_runs WHERE cons_group_id = $1::uuid \
             ORDER BY created_at DESC LIMIT $2",
            vec![cons_group_id.to_string().into(), limit.into()],
        ))
        .await?;
    rows.iter().map(run_from).collect()
}

/// The manifest rows for a run.
pub async fn list_run_sources(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Vec<ConsRunSource>, ConsError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT run_id::text AS run_id, member_id::text AS member_id, \
                    source_entity_id::text AS source_entity_id, \
                    source_tenant_id::text AS source_tenant_id, \
                    source_book_id::text AS source_book_id, \
                    status::text AS status, reason, \
                    cutoff_date::text AS cutoff_date, head_seq::text AS head_seq, \
                    book_kind, book_lifecycle, book_version::text AS book_version, \
                    book_currency::text AS book_currency, book_policy_version, \
                    entity_config_version::text AS entity_config_version, \
                    authorized_membership_id::text AS authorized_membership_id, \
                    authorized_version::text AS authorized_version, \
                    mapping_digest, journals_read::text AS journals_read, \
                    lines_read::text AS lines_read, ic_rows_read::text AS ic_rows_read, \
                    observed_at::text AS observed_at \
             FROM cons_run_sources WHERE run_id = $1::uuid \
             ORDER BY source_entity_id",
            vec![run_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(ConsRunSource {
                run_id: ru::req_uuid(r, "run_id")?,
                member_id: ru::req_uuid(r, "member_id")?,
                source_entity_id: ru::req_uuid(r, "source_entity_id")?,
                source_tenant_id: ru::opt_uuid(r, "source_tenant_id")?,
                source_book_id: ru::req_uuid(r, "source_book_id")?,
                status: SourceStatus::parse(&ru::req_str(r, "status")?)
                    .ok_or_else(|| ConsError::dependency("source_status_decode"))?,
                reason: ru::opt_str(r, "reason")?,
                cutoff_date: ru::req_date(r, "cutoff_date")?,
                head_seq: ru::opt_i64(r, "head_seq")?,
                book_kind: ru::opt_str(r, "book_kind")?,
                book_lifecycle: ru::opt_str(r, "book_lifecycle")?,
                book_version: ru::opt_i32(r, "book_version")?,
                book_currency: ru::opt_str(r, "book_currency")?,
                book_policy_version: ru::opt_str(r, "book_policy_version")?,
                entity_config_version: ru::opt_i32(r, "entity_config_version")?,
                authorized_membership_id: ru::opt_uuid(r, "authorized_membership_id")?,
                authorized_version: ru::opt_i32(r, "authorized_version")?,
                mapping_digest: ru::opt_str(r, "mapping_digest")?,
                journals_read: ru::opt_i32(r, "journals_read")?.unwrap_or(0),
                lines_read: ru::opt_i32(r, "lines_read")?.unwrap_or(0),
                ic_rows_read: ru::opt_i32(r, "ic_rows_read")?.unwrap_or(0),
                observed_at: ru::req_str(r, "observed_at")?,
            })
        })
        .collect()
}

/// Drilldown: the consolidation lines a group account carries for a run,
/// each joined to its journal's group number + source lineage.
pub async fn drilldown_lines(
    tx: &DatabaseTransaction,
    cons_group_id: &Uuid,
    run_id: &Uuid,
    group_account_number: Option<&str>,
) -> Result<Vec<serde_json::Value>, ConsError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT l.cons_line_id::text AS cons_line_id, \
                    l.cons_journal_id::text AS cons_journal_id, \
                    j.group_seq::text AS group_seq, j.journal_kind::text AS journal_kind, \
                    l.ordinal::text AS ordinal, l.line_kind::text AS line_kind, \
                    l.group_account_number, \
                    l.debit_amount::text AS debit_amount, \
                    l.credit_amount::text AS credit_amount, \
                    l.currency::text AS currency, \
                    l.source_entity_id::text AS source_entity_id, \
                    l.source_book_id::text AS source_book_id, \
                    l.source_journal_id::text AS source_journal_id, \
                    l.source_line_id::text AS source_line_id, \
                    l.source_account_number, \
                    l.source_debit::text AS source_debit, \
                    l.source_credit::text AS source_credit, \
                    l.source_currency::text AS source_currency \
             FROM cons_journal_lines l \
             JOIN cons_journals j ON j.cons_journal_id = l.cons_journal_id \
             WHERE l.run_id = $1::uuid AND j.cons_group_id = $2::uuid \
               AND ($3::text IS NULL OR l.group_account_number = $3) \
             ORDER BY j.group_seq, l.ordinal",
            vec![
                run_id.to_string().into(),
                cons_group_id.to_string().into(),
                group_account_number.map(|s| s.to_string()).into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(serde_json::json!({
                "cons_line_id": ru::opt_str(r, "cons_line_id")?,
                "cons_journal_id": ru::opt_str(r, "cons_journal_id")?,
                "group_seq": ru::opt_str(r, "group_seq")?,
                "journal_kind": ru::opt_str(r, "journal_kind")?,
                "ordinal": ru::opt_str(r, "ordinal")?,
                "line_kind": ru::opt_str(r, "line_kind")?,
                "group_account_number": ru::opt_str(r, "group_account_number")?,
                "debit_amount": ru::opt_str(r, "debit_amount")?,
                "credit_amount": ru::opt_str(r, "credit_amount")?,
                "currency": ru::opt_str(r, "currency")?,
                "source_entity_id": ru::opt_str(r, "source_entity_id")?,
                "source_book_id": ru::opt_str(r, "source_book_id")?,
                "source_journal_id": ru::opt_str(r, "source_journal_id")?,
                "source_line_id": ru::opt_str(r, "source_line_id")?,
                "source_account_number": ru::opt_str(r, "source_account_number")?,
                "source_debit": ru::opt_str(r, "source_debit")?,
                "source_credit": ru::opt_str(r, "source_credit")?,
                "source_currency": ru::opt_str(r, "source_currency")?,
            }))
        })
        .collect()
}

/// The elimination dispositions a run recorded — full lineage on each.
pub async fn list_run_eliminations(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
) -> Result<Vec<serde_json::Value>, ConsError> {
    let rows = tx
        .query_all(ru::stmt(
            "SELECT elimination_id::text AS elimination_id, \
                    rule_id::text AS rule_id, correlation_id, \
                    entity_a::text AS entity_a, entity_b::text AS entity_b, \
                    operation_id_a::text AS operation_id_a, \
                    operation_id_b::text AS operation_id_b, \
                    cons_journal_id::text AS cons_journal_id, \
                    status::text AS status, reason, \
                    amount_reporting::text AS amount_reporting, \
                    detail::text AS detail \
             FROM cons_elimination_entries WHERE run_id = $1::uuid \
             ORDER BY correlation_id",
            vec![run_id.to_string().into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(serde_json::json!({
                "elimination_id": ru::opt_str(r, "elimination_id")?,
                "rule_id": ru::opt_str(r, "rule_id")?,
                "correlation_id": ru::opt_str(r, "correlation_id")?,
                "entity_a": ru::opt_str(r, "entity_a")?,
                "entity_b": ru::opt_str(r, "entity_b")?,
                "operation_id_a": ru::opt_str(r, "operation_id_a")?,
                "operation_id_b": ru::opt_str(r, "operation_id_b")?,
                "cons_journal_id": ru::opt_str(r, "cons_journal_id")?,
                "status": ru::opt_str(r, "status")?,
                "reason": ru::opt_str(r, "reason")?,
                "amount_reporting": ru::opt_str(r, "amount_reporting")?,
                "detail": ru::opt_str(r, "detail")?,
            }))
        })
        .collect()
}
