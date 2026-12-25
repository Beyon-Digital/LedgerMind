//! A firm's setup templates (spec `suite-payments-onboarding-workbench`,
//! requirement 11; ADR-0018 for firms).
//!
//! An accounting firm sets up books for many clients the same way. A template
//! keeps that way once: a chart of accounts, and which setup steps the firm's
//! clients do not need. A partner or manager saves it; anyone in the firm can
//! read it. It lives in the catalog beside the firm and holds no client data.
//!
//! Applying a template is not done here. It is a finance command in the
//! client's workspace (`setup.template.apply`,
//! [`crate::finance::setup::template`]), so it runs as the signed-in person
//! under their own role there, with a receipt and an audit row in that
//! workspace. [`for_apply`] is what that command reads.
//!
//! Who is in a firm, and which workspaces are its clients, is the firm
//! module's to say ([`crate::firms`]); this module only asks it. Like firms,
//! these are catalog operations: not finance commands, not in the action
//! catalog, never offered to a model. Someone who is not in a firm learns
//! nothing about its templates: every lookup answers `NotFound`.

pub mod http;

use std::collections::BTreeSet;

use sea_orm::{ConnectionTrait, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::accounts::chart_plan::{self, Action, ChartRow, Policy, MAX_ROWS};
use crate::finance::setup::checklist::OPTIONAL;
use crate::firms;
use crate::workspaces::{sql, WorkspaceError};

const MAX_NAME_CHARS: usize = 120;
const MAX_DESCRIPTION_CHARS: usize = 500;
/// A firm keeps this many templates in use at once.
const MAX_ACTIVE: i64 = 100;

#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    /// What is wrong with the request, in words a person can act on.
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(&'static str),
    #[error("Template access denied")]
    Forbidden,
    #[error("Template not found")]
    NotFound,
    #[error("Template storage is temporarily unavailable")]
    Storage,
}

impl From<sea_orm::DbErr> for TemplateError {
    fn from(_: sea_orm::DbErr) -> Self {
        Self::Storage
    }
}

impl From<WorkspaceError> for TemplateError {
    fn from(error: WorkspaceError) -> Self {
        match error {
            WorkspaceError::Invalid(why) => Self::Invalid(why.to_string()),
            WorkspaceError::Conflict(why) => Self::Conflict(why),
            WorkspaceError::Forbidden | WorkspaceError::Refused { .. } => Self::Forbidden,
            WorkspaceError::NotFound => Self::NotFound,
            WorkspaceError::Storage => Self::Storage,
        }
    }
}

/// One account of a template's chart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateAccount {
    pub code: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// The code of the account this one sits under; `None` is the top.
    #[serde(default)]
    pub parent: Option<String>,
}

/// What a person saves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub accounts: Vec<TemplateAccount>,
    /// The optional setup steps this firm's clients do not need.
    #[serde(default)]
    pub not_needed: Vec<String>,
}

/// A template as stored, ready to apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub id: Uuid,
    pub firm_id: Uuid,
    pub name: String,
    pub version: i32,
    pub accounts: Vec<TemplateAccount>,
    pub not_needed: BTreeSet<String>,
}

impl Template {
    /// The chart as planner rows. A template always says where an account
    /// sits, so applying it sets parents too.
    pub fn rows(&self) -> Vec<ChartRow> {
        rows(&self.accounts)
    }
}

fn rows(accounts: &[TemplateAccount]) -> Vec<ChartRow> {
    accounts
        .iter()
        .enumerate()
        .map(|(index, account)| ChartRow {
            row: index + 1,
            number: account.code.clone(),
            name: account.name.clone(),
            kind: account.kind.clone(),
            parent: Some(account.parent.clone()),
        })
        .collect()
}

/// A clean copy of what was sent, or the first thing wrong with it. The chart
/// is planned against an empty chart, so duplicate codes, unknown types,
/// missing parents and loops are refused when the template is saved, not when
/// it is applied to a client.
pub fn checked(input: TemplateInput) -> Result<TemplateInput, TemplateError> {
    let name = input.name.trim().to_string();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(TemplateError::Invalid(format!(
            "The name must be 1 to {MAX_NAME_CHARS} characters."
        )));
    }
    let description = input.description.trim().to_string();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(TemplateError::Invalid(format!(
            "The description is longer than {MAX_DESCRIPTION_CHARS} characters."
        )));
    }
    if input.accounts.is_empty() {
        return Err(TemplateError::Invalid(
            "A template needs at least one account.".to_string(),
        ));
    }
    if input.accounts.len() > MAX_ROWS {
        return Err(TemplateError::Invalid(format!(
            "A template holds at most {MAX_ROWS} accounts."
        )));
    }
    let planned = chart_plan::plan(&rows(&input.accounts), &[], Policy::Import);
    if let Some(bad) = planned.iter().find(|r| r.action == Action::Invalid) {
        return Err(TemplateError::Invalid(format!(
            "Account {} of the chart: {}",
            bad.row,
            bad.messages.join(" ")
        )));
    }
    let accounts = planned
        .iter()
        .map(|row| TemplateAccount {
            code: row.number.clone(),
            name: row.name.clone(),
            kind: row.kind.map(|k| k.as_str().to_string()).unwrap_or_default(),
            parent: row.parent.clone().flatten(),
        })
        .collect();
    let mut not_needed = BTreeSet::new();
    for step in &input.not_needed {
        let step = step.trim();
        if !OPTIONAL.contains(&step) {
            return Err(TemplateError::Invalid(format!(
                "\"{step}\" is not a setup step a template can leave out."
            )));
        }
        not_needed.insert(step.to_string());
    }
    Ok(TemplateInput {
        name,
        description,
        accounts,
        not_needed: not_needed.into_iter().collect(),
    })
}

async fn require_editor(
    conn: &impl ConnectionTrait,
    firm_id: Uuid,
    user: Uuid,
) -> Result<(), TemplateError> {
    match firms::firm_role(conn, firm_id, user).await?.as_str() {
        "PARTNER" | "MANAGER" => Ok(()),
        _ => Err(TemplateError::Forbidden),
    }
}

async fn record(
    tx: &sea_orm::DatabaseTransaction,
    template_id: Uuid,
    firm_id: Uuid,
    actor: Uuid,
    action: &str,
    version: i32,
    detail: Value,
) -> Result<(), TemplateError> {
    tx.execute(sql(
        "INSERT INTO global_catalog.firm_template_events \
         (template_id, firm_id, actor_user_id, action, version, detail) \
         VALUES ($1, $2, $3, $4, $5, $6::jsonb)",
        vec![
            template_id.into(),
            firm_id.into(),
            actor.into(),
            action.into(),
            version.into(),
            detail.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

const SUMMARY: &str = "SELECT t.id::text AS id, t.name, t.description, t.status, t.version, \
     jsonb_array_length(t.accounts) AS account_count, to_jsonb(t.not_needed) AS not_needed, \
     t.created_at, t.updated_at \
     FROM global_catalog.firm_templates t";

fn json_rows(rows: Vec<sea_orm::QueryResult>) -> Result<Vec<Value>, TemplateError> {
    rows.iter()
        .map(|r| {
            let text: String = r.try_get("", "j")?;
            serde_json::from_str(&text).map_err(|_| TemplateError::Storage)
        })
        .collect()
}

/// The firm's templates in use, by name, without their charts. For anyone in
/// the firm.
pub async fn list(
    registry: &DbRegistry,
    firm_id: Uuid,
    user: Uuid,
) -> Result<Vec<Value>, TemplateError> {
    firms::firm_role(&registry.catalog, firm_id, user).await?;
    let rows = registry
        .catalog
        .query_all(sql(
            &format!(
                "SELECT to_jsonb(s)::text AS j FROM ({SUMMARY} \
                 WHERE t.firm_id = $1 AND t.status = 'ACTIVE' \
                 ORDER BY lower(t.name), t.id) s"
            ),
            vec![firm_id.into()],
        ))
        .await?;
    json_rows(rows)
}

/// One template with its chart. For anyone in the firm.
pub async fn get(
    registry: &DbRegistry,
    firm_id: Uuid,
    user: Uuid,
    template_id: Uuid,
) -> Result<Value, TemplateError> {
    firms::firm_role(&registry.catalog, firm_id, user).await?;
    let rows = registry
        .catalog
        .query_all(sql(
            "SELECT to_jsonb(s)::text AS j FROM ( \
               SELECT t.id::text AS id, t.name, t.description, t.status, t.version, \
                      t.accounts, to_jsonb(t.not_needed) AS not_needed, \
                      t.created_at, t.updated_at \
               FROM global_catalog.firm_templates t \
               WHERE t.firm_id = $1 AND t.id = $2) s",
            vec![firm_id.into(), template_id.into()],
        ))
        .await?;
    json_rows(rows)?
        .into_iter()
        .next()
        .ok_or(TemplateError::NotFound)
}

fn name_taken(error: sea_orm::DbErr) -> TemplateError {
    if error.to_string().contains("firm_templates_name") {
        TemplateError::Conflict("The firm already has a template with this name")
    } else {
        TemplateError::Storage
    }
}

/// Save a new template. PARTNER or MANAGER.
pub async fn create(
    registry: &DbRegistry,
    firm_id: Uuid,
    actor: Uuid,
    input: TemplateInput,
) -> Result<Value, TemplateError> {
    let input = checked(input)?;
    let tx = registry.catalog.begin().await?;
    require_editor(&tx, firm_id, actor).await?;
    // One writer a firm at a time, so the count below holds.
    tx.execute(sql(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        vec![format!("firm-templates:{firm_id}").into()],
    ))
    .await?;
    let in_use: i64 = tx
        .query_one(sql(
            "SELECT count(*)::bigint AS n FROM global_catalog.firm_templates \
             WHERE firm_id = $1 AND status = 'ACTIVE'",
            vec![firm_id.into()],
        ))
        .await?
        .map(|r| r.try_get("", "n"))
        .transpose()?
        .unwrap_or(0);
    if in_use >= MAX_ACTIVE {
        return Err(TemplateError::Conflict(
            "The firm has reached its limit of templates; archive one first",
        ));
    }
    let id = Uuid::new_v4();
    let accounts = serde_json::to_value(&input.accounts).map_err(|_| TemplateError::Storage)?;
    tx.execute(sql(
        "INSERT INTO global_catalog.firm_templates \
         (id, firm_id, name, description, accounts, not_needed, created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $5::jsonb, $6, $7, $7)",
        vec![
            id.into(),
            firm_id.into(),
            input.name.clone().into(),
            input.description.clone().into(),
            accounts.to_string().into(),
            input.not_needed.clone().into(),
            actor.into(),
        ],
    ))
    .await
    .map_err(name_taken)?;
    record(
        &tx,
        id,
        firm_id,
        actor,
        "CREATED",
        1,
        json!({"name": input.name, "accounts": input.accounts.len()}),
    )
    .await?;
    tx.commit().await?;
    get(registry, firm_id, actor, id).await
}

/// Replace a template's content. PARTNER or MANAGER; `expected_version` is the
/// version the editor read.
pub async fn update(
    registry: &DbRegistry,
    firm_id: Uuid,
    actor: Uuid,
    template_id: Uuid,
    expected_version: i32,
    input: TemplateInput,
) -> Result<Value, TemplateError> {
    let input = checked(input)?;
    let tx = registry.catalog.begin().await?;
    require_editor(&tx, firm_id, actor).await?;
    let row = tx
        .query_one(sql(
            "SELECT status, version FROM global_catalog.firm_templates \
             WHERE firm_id = $1 AND id = $2 FOR UPDATE",
            vec![firm_id.into(), template_id.into()],
        ))
        .await?
        .ok_or(TemplateError::NotFound)?;
    if row.try_get::<String>("", "status")? != "ACTIVE" {
        return Err(TemplateError::Conflict("The template is archived"));
    }
    let version: i32 = row.try_get("", "version")?;
    if version != expected_version {
        return Err(TemplateError::Conflict(
            "The template changed since you opened it",
        ));
    }
    let accounts = serde_json::to_value(&input.accounts).map_err(|_| TemplateError::Storage)?;
    tx.execute(sql(
        "UPDATE global_catalog.firm_templates \
         SET name = $3, description = $4, accounts = $5::jsonb, not_needed = $6, \
             version = version + 1, updated_by = $7, updated_at = NOW() \
         WHERE firm_id = $1 AND id = $2",
        vec![
            firm_id.into(),
            template_id.into(),
            input.name.clone().into(),
            input.description.clone().into(),
            accounts.to_string().into(),
            input.not_needed.clone().into(),
            actor.into(),
        ],
    ))
    .await
    .map_err(name_taken)?;
    record(
        &tx,
        template_id,
        firm_id,
        actor,
        "UPDATED",
        version + 1,
        json!({"name": input.name, "accounts": input.accounts.len()}),
    )
    .await?;
    tx.commit().await?;
    get(registry, firm_id, actor, template_id).await
}

/// Take a template out of use. It is kept, and can no longer be applied.
/// PARTNER or MANAGER.
pub async fn archive(
    registry: &DbRegistry,
    firm_id: Uuid,
    actor: Uuid,
    template_id: Uuid,
) -> Result<(), TemplateError> {
    let tx = registry.catalog.begin().await?;
    require_editor(&tx, firm_id, actor).await?;
    let row = tx
        .query_one(sql(
            "SELECT status, version FROM global_catalog.firm_templates \
             WHERE firm_id = $1 AND id = $2 FOR UPDATE",
            vec![firm_id.into(), template_id.into()],
        ))
        .await?
        .ok_or(TemplateError::NotFound)?;
    if row.try_get::<String>("", "status")? == "ARCHIVED" {
        return Ok(());
    }
    let version: i32 = row.try_get("", "version")?;
    tx.execute(sql(
        "UPDATE global_catalog.firm_templates \
         SET status = 'ARCHIVED', updated_by = $3, updated_at = NOW() \
         WHERE firm_id = $1 AND id = $2",
        vec![firm_id.into(), template_id.into(), actor.into()],
    ))
    .await?;
    record(
        &tx,
        template_id,
        firm_id,
        actor,
        "ARCHIVED",
        version,
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The template a person may apply to a workspace: they are in the firm, the
/// workspace is a client of the firm that they can see there (every client for
/// a partner or manager, the clients they are assigned to for staff), and the
/// template is in use. Anything else is `NotFound`, which tells an outsider
/// nothing.
pub async fn for_apply(
    registry: &DbRegistry,
    firm_id: Uuid,
    user: Uuid,
    tenant_id: Uuid,
    template_id: Uuid,
) -> Result<Template, TemplateError> {
    let clients = firms::clients(registry, firm_id, user).await?;
    let tenant = tenant_id.to_string();
    if !clients
        .iter()
        .any(|c| c.get("tenant_id").and_then(Value::as_str) == Some(tenant.as_str()))
    {
        return Err(TemplateError::NotFound);
    }
    let row = registry
        .catalog
        .query_one(sql(
            "SELECT name, version, accounts::text AS accounts, not_needed \
             FROM global_catalog.firm_templates \
             WHERE firm_id = $1 AND id = $2 AND status = 'ACTIVE'",
            vec![firm_id.into(), template_id.into()],
        ))
        .await?
        .ok_or(TemplateError::NotFound)?;
    let accounts: String = row.try_get("", "accounts")?;
    let not_needed: Vec<String> = row.try_get("", "not_needed")?;
    Ok(Template {
        id: template_id,
        firm_id,
        name: row.try_get("", "name")?,
        version: row.try_get("", "version")?,
        accounts: serde_json::from_str(&accounts).map_err(|_| TemplateError::Storage)?,
        not_needed: not_needed.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(code: &str, name: &str, kind: &str, parent: Option<&str>) -> TemplateAccount {
        TemplateAccount {
            code: code.into(),
            name: name.into(),
            kind: kind.into(),
            parent: parent.map(str::to_string),
        }
    }

    fn input(accounts: Vec<TemplateAccount>) -> TemplateInput {
        TemplateInput {
            name: "  Trading company  ".into(),
            description: String::new(),
            accounts,
            not_needed: vec!["bank_account".into(), "bank_account".into()],
        }
    }

    #[test]
    fn a_template_is_stored_clean() {
        let saved = checked(input(vec![
            account(" 1000 ", "Cash", "asset", None),
            account("1010", "Petty cash", "Assets", Some("1000")),
        ]))
        .expect("valid");
        assert_eq!(saved.name, "Trading company");
        assert_eq!(saved.accounts[0], account("1000", "Cash", "ASSET", None));
        assert_eq!(saved.accounts[1].parent.as_deref(), Some("1000"));
        assert_eq!(saved.not_needed, vec!["bank_account"]);
    }

    #[test]
    fn a_bad_chart_is_refused_when_saved() {
        let refusal = |accounts| match checked(input(accounts)) {
            Err(TemplateError::Invalid(why)) => why,
            other => panic!("expected a refusal, got {other:?}"),
        };
        assert_eq!(
            refusal(vec![
                account("1000", "Cash", "Asset", None),
                account("1000", "Bank", "Asset", None)
            ]),
            "Account 1 of the chart: Code 1000 is also on row 2."
        );
        assert_eq!(
            refusal(vec![account("1000", "Cash", "Money", None)]),
            "Account 1 of the chart: \"Money\" is not a type we know. Use Asset, Liability, \
             Equity, Income or Expense."
        );
        assert_eq!(refusal(vec![]), "A template needs at least one account.");
        let mut bad = input(vec![account("1000", "Cash", "Asset", None)]);
        bad.not_needed = vec!["company_details".into()];
        assert!(matches!(checked(bad), Err(TemplateError::Invalid(_))));
    }
}
