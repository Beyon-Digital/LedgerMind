//! Payroll settings: the accounts a run posts to, and the employer's numbers
//! (requirements 2.1, 2.2). Every save is a new revision.

use std::collections::BTreeMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::liabilities::{self, Authority};
use super::{access, done, lock, parsed, pay};
use crate::accounting::service::{insert_chart_account, AccountSpec};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::documents_out::{envelope, id, row, rows, stmt, text};

pub const OP_SAVE: &str = "payroll.settings.save";

/// What an account is for in payroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    SalaryExpense,
    EmployerPfExpense,
    EmployerEsiExpense,
    SalaryPayable,
    PfPayable,
    EsiPayable,
    PtPayable,
    TdsSalaryPayable,
    OtherDeductionsPayable,
}

impl Role {
    pub const ALL: [Role; 9] = [
        Role::SalaryExpense,
        Role::EmployerPfExpense,
        Role::EmployerEsiExpense,
        Role::SalaryPayable,
        Role::PfPayable,
        Role::EsiPayable,
        Role::PtPayable,
        Role::TdsSalaryPayable,
        Role::OtherDeductionsPayable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::SalaryExpense => "SALARY_EXPENSE",
            Role::EmployerPfExpense => "EMPLOYER_PF_EXPENSE",
            Role::EmployerEsiExpense => "EMPLOYER_ESI_EXPENSE",
            Role::SalaryPayable => "SALARY_PAYABLE",
            Role::PfPayable => "PF_PAYABLE",
            Role::EsiPayable => "ESI_PAYABLE",
            Role::PtPayable => "PT_PAYABLE",
            Role::TdsSalaryPayable => "TDS_SALARY_PAYABLE",
            Role::OtherDeductionsPayable => "OTHER_DEDUCTIONS_PAYABLE",
        }
    }

    pub fn parse(raw: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.as_str() == raw)
    }

    pub fn is_expense(self) -> bool {
        matches!(
            self,
            Role::SalaryExpense | Role::EmployerPfExpense | Role::EmployerEsiExpense
        )
    }

    fn account_type(self) -> &'static str {
        if self.is_expense() {
            "EXPENSE"
        } else {
            "LIABILITY"
        }
    }
}

/// The account a person gives a role: one they have, or a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Existing(Uuid),
    New { number: String, name: String },
}

/// `payroll.settings.save` input: everything, as it should be from now on.
#[derive(Debug, Clone, Default)]
pub struct SaveSpec {
    /// 0 before the first save.
    pub expected_revision: i32,
    pub accounts: BTreeMap<Role, Choice>,
    pub pay_day: Option<i32>,
    pub pf_establishment_code: Option<String>,
    pub esi_employer_code: Option<String>,
    /// State code to registration number.
    pub pt_registrations: BTreeMap<String, String>,
    pub bank_account_id: Option<Uuid>,
}

/// The settings in force.
#[derive(Debug, Clone)]
pub struct Settings {
    pub revision: i32,
    /// Account numbers, as a journal names accounts.
    pub accounts: BTreeMap<Role, String>,
}

/// The latest revision. `$1` entity.
pub const CURRENT: &str = "SELECT s.revision, s.account_map, s.pay_day, \
        s.pf_establishment_code, s.esi_employer_code, s.pt_registrations, \
        s.bank_account_id::text AS bank_account_id, s.created_at \
   FROM payroll_settings_revisions s WHERE s.entity_id = $1::uuid \
  ORDER BY s.revision DESC LIMIT 1";

/// The accounts a revision names, by role. `$1` the account map.
pub const ACCOUNTS: &str = "SELECT m.key AS role, c.id::text AS account_id, \
        c.account_number, c.account_name, c.is_active \
   FROM jsonb_each_text($1::text::jsonb) m \
   JOIN chart_of_accounts c ON c.id = m.value::uuid ORDER BY m.key";

pub async fn current(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Option<Settings>, CommandError> {
    let Some(found) = row(tx, CURRENT, vec![id(&entity_id)]).await? else {
        return Ok(None);
    };
    let accounts = rows(tx, ACCOUNTS, vec![found["account_map"].to_string().into()])
        .await?
        .iter()
        .filter_map(|a| {
            Some((
                Role::parse(text(a, "role")?)?,
                text(a, "account_number")?.to_string(),
            ))
        })
        .collect();
    Ok(Some(Settings {
        revision: found["revision"].as_i64().unwrap_or(0) as i32,
        accounts,
    }))
}

/// A number an authority gave the employer: letters, digits and separators.
fn reference(raw: &Option<String>, field: &str) -> Result<Option<String>, CommandError> {
    let Some(text) = raw.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let plain = text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '.' | ' '));
    if !plain || text.len() > 40 {
        return Err(CommandError::forbidden(format!("{field}_invalid")));
    }
    Ok(Some(text.to_uppercase()))
}

/// The account behind a choice, made when it is new. An account that exists is
/// never taken for the new one a person asked for.
async fn resolve(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    role: Role,
    choice: &Choice,
) -> Result<Uuid, CommandError> {
    let wanted = role.account_type();
    match choice {
        Choice::Existing(account_id) => {
            let found = row(
                tx,
                "SELECT c.account_type, c.is_active AND NOT EXISTS ( \
                            SELECT 1 FROM account_role_mappings m WHERE m.account_id = c.id \
                               AND m.account_role IN ('AR_CONTROL', 'AP_CONTROL')) \
                        AND NOT EXISTS (SELECT 1 FROM bank_accounts b \
                             WHERE c.id IN (b.ledger_account_id, b.clearing_account_id)) AS usable \
                   FROM chart_of_accounts c WHERE c.id = $1::uuid",
                vec![id(account_id)],
            )
            .await?
            .ok_or_else(|| CommandError::not_found("chart_of_accounts", account_id))?;
            if found["usable"] != json!(true) || found["account_type"] != json!(wanted) {
                return Err(CommandError::forbidden(format!(
                    "account_not_usable:{}",
                    role.as_str()
                )));
            }
            Ok(*account_id)
        }
        Choice::New { number, name } => {
            let number = number.trim().to_string();
            let taken = row(
                tx,
                "SELECT 1 AS n FROM chart_of_accounts WHERE account_number = $1",
                vec![number.clone().into()],
            )
            .await?;
            if taken.is_some() {
                return Err(CommandError::forbidden(format!(
                    "account_number_taken:{number}"
                )));
            }
            let fits = |t: &str, most: usize| !t.trim().is_empty() && t.trim().len() <= most;
            if !fits(&number, 32) || !fits(name, 255) {
                return Err(CommandError::forbidden(format!(
                    "account_number_and_name_required:{}",
                    role.as_str()
                )));
            }
            let spec = AccountSpec {
                account_number: number,
                account_name: name.trim().to_string(),
                account_type: wanted.to_string(),
                is_active: Some(true),
            };
            Ok(insert_chart_account(tx, &ctx.tenant_id().to_string(), &spec).await?)
        }
    }
}

/// An account that still holds what is owed stays: paying it from another would
/// leave both wrong for good.
async fn settled(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    new: &BTreeMap<&str, String>,
) -> Result<(), CommandError> {
    let Some(before) = row(tx, CURRENT, vec![id(&entity_id)]).await? else {
        return Ok(());
    };
    let moved = |role: Role| {
        text(&before["account_map"], role.as_str())
            .is_some_and(|account| new.get(role.as_str()).map(String::as_str) != Some(account))
    };
    let mut owing = Vec::new();
    if moved(Role::SalaryPayable) {
        pay::lock_owed(tx, entity_id).await?;
        let all = pay::owed(tx, entity_id).await?;
        if all.iter().any(|o| !o.outstanding.is_zero()) {
            owing.push(Role::SalaryPayable);
        }
    }
    let authorities: Vec<Authority> = Authority::ALL
        .into_iter()
        .filter(|a| moved(a.role()))
        .collect();
    if !authorities.is_empty() {
        liabilities::lock_paid(tx, entity_id).await?;
        for authority in authorities {
            if liabilities::owes(tx, entity_id, authority).await? {
                owing.push(authority.role());
            }
        }
    }
    match owing.first() {
        None => Ok(()),
        Some(role) => Err(CommandError::new(
            "FORBIDDEN",
            format!("account_still_owed_from:{}", role.as_str()),
            "pay what is owed from the present account first",
        )),
    }
}

/// `payroll.settings.save`.
pub async fn save(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SaveSpec,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    let makes_accounts = spec
        .accounts
        .values()
        .any(|c| matches!(c, Choice::New { .. }));
    if makes_accounts {
        crate::finance::documents_out::require(ctx, cap::ENTITY_MANAGE)?;
    }
    if spec.pay_day.is_some_and(|d| !(1..=31).contains(&d)) {
        return Err(CommandError::forbidden("pay_day_invalid"));
    }
    let pf = reference(&spec.pf_establishment_code, "pf_establishment_code")?;
    let esi = reference(&spec.esi_employer_code, "esi_employer_code")?;
    let mut pt = serde_json::Map::new();
    for (state, number) in &spec.pt_registrations {
        if state.len() != 2 || !state.chars().all(|c| c.is_ascii_uppercase()) {
            return Err(CommandError::forbidden("pt_state_invalid"));
        }
        if let Some(number) = reference(&Some(number.clone()), "pt_registration")? {
            pt.insert(state.clone(), json!(number));
        }
    }
    let accounts: BTreeMap<&str, Value> = spec
        .accounts
        .iter()
        .map(|(role, choice)| {
            let words = match choice {
                Choice::Existing(account_id) => json!(account_id.to_string()),
                Choice::New { number, name } => json!({"number": number, "name": name}),
            };
            (role.as_str(), words)
        })
        .collect();
    let payload = json!({"expected_revision": spec.expected_revision, "accounts": accounts,
        "pay_day": spec.pay_day, "pf_establishment_code": pf, "esi_employer_code": esi,
        "pt_registrations": pt, "bank_account_id": spec.bank_account_id.map(|b| b.to_string())});
    let target = Some(("payroll_settings", ctx.entity_id().to_string()));
    let env = envelope(ctx, OP_SAVE, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock(tx, "settings", entity_id).await?;
            let revision = current(tx, entity_id).await?.map_or(0, |s| s.revision);
            if revision != spec.expected_revision {
                return Err(CommandError::version_conflict(
                    "payroll_settings",
                    entity_id,
                ));
            }
            let mut map = BTreeMap::new();
            for (role, choice) in &spec.accounts {
                let account_id = resolve(tx, &inv.context, *role, choice).await?;
                map.insert(role.as_str(), account_id.to_string());
            }
            settled(tx, entity_id, &map).await?;
            // What employees are owed has an account of its own: the balance of it
            // is what is still to be paid (requirement 7.5).
            let payable = map.get(Role::SalaryPayable.as_str());
            if payable.is_some() && map.values().filter(|a| Some(*a) == payable).count() > 1 {
                return Err(CommandError::forbidden("salary_payable_shared"));
            }
            if let Some(bank) = spec.bank_account_id {
                let known = row(
                    tx,
                    "SELECT 1 AS n FROM bank_accounts WHERE bank_account_id = $1::uuid \
                        AND entity_id = $2::uuid AND status = 'ACTIVE'",
                    vec![id(&bank), id(&entity_id)],
                )
                .await?;
                if known.is_none() {
                    return Err(CommandError::not_found("bank_accounts", bank));
                }
            }
            let revision = revision + 1;
            tx.execute(stmt(
                "INSERT INTO payroll_settings_revisions \
                 (entity_id, revision, account_map, pay_day, pf_establishment_code, \
                  esi_employer_code, pt_registrations, bank_account_id, created_command_id, \
                  created_by_id) \
                 VALUES ($1::uuid, $2, $3::text::jsonb, $4::int::smallint, $5, $6, \
                         $7::text::jsonb, $8::uuid, $9::uuid, $10::uuid)",
                vec![
                    id(&entity_id),
                    revision.into(),
                    json!(map).to_string().into(),
                    spec.pay_day.into(),
                    pf.into(),
                    esi.into(),
                    Value::Object(pt).to_string().into(),
                    spec.bank_account_id.map(|b| b.to_string()).into(),
                    id(&inv.command_id),
                    id(&inv.context.principal().id()),
                ],
            ))
            .await?;
            Ok(done(
                "payroll_settings",
                "PAYROLL_SETTINGS",
                entity_id,
                json!({"revision": revision}),
            ))
        })
    })
    .await
}

/// The settings as a person sees them; revision 0 before the first save.
pub async fn read(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<Value, CommandError> {
    let mut found = row(tx, CURRENT, vec![id(&entity_id)])
        .await?
        .unwrap_or_else(|| json!({"revision": 0, "account_map": {}, "pt_registrations": {}}));
    let chosen = rows(tx, ACCOUNTS, vec![found["account_map"].to_string().into()]).await?;
    let accounts: Vec<Value> = Role::ALL
        .into_iter()
        .map(|role| {
            let account = chosen
                .iter()
                .find(|a| text(a, "role") == Some(role.as_str()));
            json!({"role": role.as_str(), "account_type": role.account_type(),
                   "account_id": account.map(|a| a["account_id"].clone()),
                   "account_number": account.map(|a| a["account_number"].clone()),
                   "account_name": account.map(|a| a["account_name"].clone())})
        })
        .collect();
    if let Some(map) = found.as_object_mut() {
        map.remove("account_map");
        map.insert("accounts".to_string(), json!(accounts));
    }
    Ok(found)
}

/// The ledger account of an active bank account of this company: its id and
/// number.
pub(super) async fn paying_account(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    bank_account_id: Uuid,
) -> Result<(Uuid, String), CommandError> {
    let account =
        crate::finance::reconciliation::service::rows::lock_account(tx, entity_id, bank_account_id)
            .await?
            .ok_or_else(|| CommandError::not_found("bank_accounts", bank_account_id))?;
    if account.status != "ACTIVE" {
        return Err(CommandError::forbidden("bank_account_not_active"));
    }
    let account_id = account.funding_account_id()?;
    let found = row(
        tx,
        "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
        vec![id(&account_id)],
    )
    .await?
    .ok_or_else(|| CommandError::not_found("chart_of_accounts", account_id))?;
    Ok((account_id, parsed(&found, "account_number")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_go_out_and_come_back() {
        for role in Role::ALL {
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
        assert_eq!(Role::parse("CASH"), None);
    }

    #[test]
    fn an_employer_number_is_plain() {
        let of = |t: &str| reference(&Some(t.to_string()), "x");
        assert_eq!(of(" mh/ban/123 ").unwrap().as_deref(), Some("MH/BAN/123"));
        assert_eq!(of("  ").unwrap(), None);
        assert_eq!(of("a;b").unwrap_err().reason(), "x_invalid");
    }
}
