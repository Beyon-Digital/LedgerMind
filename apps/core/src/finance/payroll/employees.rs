//! Employees: a person we pay, found by their code in a register (requirement
//! 3). Their name, PAN and bank details are their party's; this holds only what
//! payroll needs besides, as effective-dated revisions.

use std::collections::HashSet;

use chrono::NaiveDate;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use super::register::{employee_code, Known};
use super::{access, lock, parsed, today};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::master_data::types::{
    BeneficiaryStatus, PartyCreateSpec, PartyKind, PartyRoleKind, PartyStatus,
};
use crate::finance::commercial::master_data::{beneficiaries, parties};
use crate::finance::documents_out::{changed, envelope, id, require, row, rows, stmt, text};

pub const OP_ENROLL: &str = "payroll.employee.enroll";
pub const OP_REVISE: &str = "payroll.employee.revise";

/// Everything payroll knows of an employee beside who they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub joined_on: Option<NaiveDate>,
    pub exit_on: Option<NaiveDate>,
    /// Two letters, for professional tax.
    pub work_state: Option<String>,
    pub pt_category: Option<String>,
    pub pf_member: bool,
    pub uan: Option<String>,
    pub pf_on_actual: bool,
    pub esi_number: Option<String>,
    /// Which of the party's bank details salaries go to.
    pub beneficiary_id: Option<Uuid>,
}

/// One new employee: a contact we already have, or a new one with this name.
#[derive(Debug, Clone)]
pub struct Enrol {
    pub code: String,
    pub party_id: Option<Uuid>,
    pub name: Option<String>,
    pub profile: Profile,
}

impl Profile {
    fn json(&self) -> Value {
        json!({"joined_on": self.joined_on, "exit_on": self.exit_on,
               "work_state": self.work_state, "pt_category": self.pt_category,
               "pf_member": self.pf_member, "uan": self.uan, "pf_on_actual": self.pf_on_actual,
               "esi_number": self.esi_number,
               "beneficiary_id": self.beneficiary_id.map(|b| b.to_string())})
    }

    fn check(&self) -> Result<(), CommandError> {
        let refuse = |why: &str| Err(CommandError::forbidden(why));
        let digits = |t: &Option<String>, sizes: &[usize]| {
            t.as_ref()
                .is_none_or(|t| sizes.contains(&t.len()) && t.chars().all(|c| c.is_ascii_digit()))
        };
        if let (Some(joined), Some(left)) = (self.joined_on, self.exit_on) {
            if left < joined {
                return refuse("exit_before_joining");
            }
        }
        if self
            .work_state
            .as_ref()
            .is_some_and(|s| s.len() != 2 || !s.chars().all(|c| c.is_ascii_uppercase()))
        {
            return refuse("work_state_invalid");
        }
        if self.pt_category.as_ref().is_some_and(|c| {
            c.is_empty() || c.len() > 24 || !c.chars().all(|c| c.is_ascii_uppercase() || c == '_')
        }) {
            return refuse("pt_category_invalid");
        }
        if !digits(&self.uan, &[12]) {
            return refuse("uan_invalid");
        }
        if !digits(&self.esi_number, &[10, 17]) {
            return refuse("esi_number_invalid");
        }
        Ok(())
    }
}

/// The party is ours, active and somebody we pay.
async fn check_party(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    party_id: Uuid,
) -> Result<(), CommandError> {
    let party = parties::get(tx, party_id)
        .await?
        .filter(|p| p.entity_id == entity_id)
        .ok_or_else(|| CommandError::not_found("parties", party_id))?;
    if party.status != PartyStatus::Active {
        return Err(CommandError::forbidden("employee_not_active"));
    }
    let pays = parties::live_roles(tx, party_id)
        .await?
        .iter()
        .any(|r| r.role == PartyRoleKind::Payee);
    if !pays {
        return Err(CommandError::forbidden("employee_not_payee"));
    }
    Ok(())
}

async fn check_beneficiary(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    party_id: Uuid,
    beneficiary_id: Uuid,
) -> Result<(), CommandError> {
    let found = beneficiaries::get(tx, beneficiary_id)
        .await?
        .filter(|b| b.entity_id == entity_id)
        .ok_or_else(|| CommandError::not_found("beneficiary_details", beneficiary_id))?;
    let currency = crate::finance::reporting::cash_flow::functional_currency(tx, entity_id).await?;
    let why = if found.party_id != party_id {
        "beneficiary_party_mismatch"
    } else if found.status != BeneficiaryStatus::Active {
        "beneficiary_not_active"
    } else if found.currency != currency {
        "beneficiary_currency_mismatch"
    } else {
        return Ok(());
    };
    Err(CommandError::forbidden(why))
}

async fn insert_revision(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    employee_id: Uuid,
    revision: i32,
    effective_from: NaiveDate,
    profile: &Profile,
) -> Result<(), CommandError> {
    let date = |d: Option<NaiveDate>| d.map(|d| d.to_string());
    tx.execute(stmt(
        "INSERT INTO payroll_employee_revisions \
         (employee_id, revision, effective_from, joined_on, exit_on, work_state, pt_category, \
          pf_member, uan, pf_on_actual, esi_number, beneficiary_id, created_command_id, \
          created_by_id) \
         VALUES ($1::uuid, $2, $3::date, $4::date, $5::date, $6, COALESCE($7, 'DEFAULT'), $8, \
                 $9, $10, $11, $12::uuid, $13::uuid, $14::uuid)",
        vec![
            id(&employee_id),
            revision.into(),
            effective_from.to_string().into(),
            date(profile.joined_on).into(),
            date(profile.exit_on).into(),
            profile.work_state.clone().into(),
            profile.pt_category.clone().into(),
            profile.pf_member.into(),
            profile.uan.clone().into(),
            profile.pf_on_actual.into(),
            profile.esi_number.clone().into(),
            profile.beneficiary_id.map(|b| b.to_string()).into(),
            id(&inv.command_id),
            id(&inv.context.principal().id()),
        ],
    ))
    .await?;
    Ok(())
}

/// `payroll.employee.enroll` — add employees, all or none.
pub async fn enroll(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    people: Vec<Enrol>,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    if people.is_empty() {
        return Err(CommandError::forbidden("employees_required"));
    }
    if people.iter().any(|p| p.party_id.is_none()) {
        // A new contact is made for them, as anybody adding one may.
        require(ctx, cap::PARTY_WRITE)?;
    }
    let mut codes = HashSet::new();
    let mut checked = Vec::with_capacity(people.len());
    for (at, person) in people.into_iter().enumerate() {
        let code = employee_code(&person.code)
            .ok_or_else(|| CommandError::forbidden(format!("employee_code_invalid:{at}")))?;
        if !codes.insert(code.clone()) {
            return Err(CommandError::forbidden(format!("employee_code_twice:{at}")));
        }
        person.profile.check()?;
        let name = person
            .name
            .as_deref()
            .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|n| !n.is_empty());
        if person.party_id.is_none() && name.is_none() {
            return Err(CommandError::forbidden(format!(
                "employee_name_required:{at}"
            )));
        }
        checked.push(Enrol {
            code,
            name,
            ..person
        });
    }
    let payload = json!({"employees": checked.iter().map(|p| json!({
        "code": p.code, "name": p.name, "party_id": p.party_id.map(|i| i.to_string()),
        "profile": p.profile.json()})).collect::<Vec<_>>()});
    let env = envelope(ctx, OP_ENROLL, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock(tx, "employees", entity_id).await?;
            let today = today(tx, entity_id).await?;
            let mut made = Vec::with_capacity(checked.len());
            for (at, person) in checked.iter().enumerate() {
                let taken = row(
                    tx,
                    "SELECT CASE WHEN employee_code = $2 THEN 'employee_code_taken' \
                                 ELSE 'already_an_employee' END AS why \
                       FROM payroll_employees \
                      WHERE entity_id = $1::uuid \
                        AND (employee_code = $2 OR party_id = $3::uuid) \
                      ORDER BY (employee_code = $2) DESC LIMIT 1",
                    vec![
                        id(&entity_id),
                        person.code.clone().into(),
                        person.party_id.map(|p| p.to_string()).into(),
                    ],
                )
                .await?;
                if let Some(why) = taken.as_ref().and_then(|t| text(t, "why")) {
                    return Err(CommandError::forbidden(format!("{why}:{at}")));
                }
                let party_id = match (person.party_id, &person.name) {
                    (Some(party_id), _) => {
                        check_party(tx, entity_id, party_id).await?;
                        party_id
                    }
                    (None, Some(name)) => {
                        let spec = new_party(name.clone());
                        let key = format!("{}#{at}", inv.envelope.idempotency_key);
                        parties::create_with_key(tx, &inv, &spec, &key)
                            .await?
                            .0
                            .party_id
                    }
                    (None, None) => return Err(CommandError::forbidden("employee_name_required")),
                };
                if let Some(beneficiary_id) = person.profile.beneficiary_id {
                    check_beneficiary(tx, entity_id, party_id, beneficiary_id).await?;
                }
                // Random, unlike other ids: nobody who lacks payroll can work it
                // out and try amounts against a command's digest.
                let employee_id = Uuid::new_v4();
                tx.execute(stmt(
                    "INSERT INTO payroll_employees \
                     (employee_id, entity_id, party_id, employee_code, created_command_id) \
                     VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5::uuid)",
                    vec![
                        id(&employee_id),
                        id(&entity_id),
                        id(&party_id),
                        person.code.clone().into(),
                        id(&inv.command_id),
                    ],
                ))
                .await?;
                let from = person.profile.joined_on.unwrap_or(today);
                insert_revision(tx, &inv, employee_id, 1, from, &person.profile).await?;
                made.push(employee_id);
            }
            // The answer names nobody: receipts are read without payroll.
            let (ids, effects) = changed("payroll_employees", "PAYROLL_EMPLOYEES", inv.command_id);
            Ok(uow::succeeded(json!({"added": true}), ids, effects))
        })
    })
    .await
}

fn new_party(name: String) -> PartyCreateSpec {
    PartyCreateSpec {
        display_name: name,
        party_kind: PartyKind::Person,
        external_ref: None,
        notes: String::new(),
        default_payment_terms_id: None,
        credit_limit: None,
        default_currency: None,
        tax_treatment: None,
        acknowledge_duplicates: false,
        roles: vec![PartyRoleKind::Payee],
        addresses: vec![],
        channels: vec![],
        tax_identities: vec![],
    }
}

/// `payroll.employee.revise` — the whole profile, as it is from a date.
pub async fn revise(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    employee_id: Uuid,
    expected_revision: i32,
    effective_from: NaiveDate,
    profile: Profile,
) -> Result<Execution, CommandError> {
    access::require(ctx, cap::PAYROLL_MANAGE)?;
    profile.check()?;
    let payload = json!({"employee_id": employee_id.to_string(),
        "expected_revision": expected_revision, "effective_from": effective_from,
        "profile": profile.json()});
    let env = envelope(ctx, OP_REVISE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            lock(tx, "employees", entity_id).await?;
            let found = row(
                tx,
                "SELECT e.party_id::text AS party_id, \
                        (SELECT MAX(r.revision) FROM payroll_employee_revisions r \
                          WHERE r.employee_id = e.employee_id) AS revision \
                   FROM payroll_employees e \
                  WHERE e.entity_id = $1::uuid AND e.employee_id = $2::uuid",
                vec![id(&entity_id), id(&employee_id)],
            )
            .await?
            .ok_or_else(|| CommandError::not_found("payroll_employees", "unknown"))?;
            if found["revision"] != json!(expected_revision) {
                return Err(CommandError::version_conflict(
                    "payroll_employees",
                    "changed",
                ));
            }
            if let Some(beneficiary_id) = profile.beneficiary_id {
                let party_id = parsed(&found, "party_id")?;
                check_beneficiary(tx, entity_id, party_id, beneficiary_id).await?;
            }
            let next = expected_revision + 1;
            insert_revision(tx, &inv, employee_id, next, effective_from, &profile).await?;
            let (ids, effects) = changed("payroll_employees", "PAYROLL_EMPLOYEES", inv.command_id);
            Ok(uow::succeeded(json!({"revision": next}), ids, effects))
        })
    })
    .await
}

/// The employees, each with the profile written last. `$1` entity.
pub const EMPLOYEES: &str = "SELECT e.employee_id::text AS employee_id, e.employee_code, \
        e.party_id::text AS party_id, p.display_name AS employee_name, r.revision, \
        r.effective_from::text AS effective_from, r.joined_on::text AS joined_on, \
        r.exit_on::text AS exit_on, r.work_state, r.pt_category, r.pf_member, r.uan, \
        r.pf_on_actual, r.esi_number, r.beneficiary_id::text AS beneficiary_id, \
        b.account_display AS bank_account, \
        CASE WHEN r.beneficiary_id IS NULL THEN 'no_bank_details' \
             WHEN b.status <> 'ACTIVE' THEN 'payee_retired' \
             WHEN k.secret_ref IS NULL THEN 'payee_details_not_in_vault' \
             WHEN k.account_display <> b.account_display THEN 'payee_account_mismatch' \
        END AS bank_problem \
   FROM payroll_employees e \
   JOIN parties p ON p.party_id = e.party_id \
   JOIN LATERAL (SELECT x.* FROM payroll_employee_revisions x \
                  WHERE x.employee_id = e.employee_id ORDER BY x.revision DESC LIMIT 1) r ON TRUE \
   LEFT JOIN beneficiary_details b ON b.beneficiary_id = r.beneficiary_id \
   LEFT JOIN bank_detail_secrets k ON k.secret_ref = b.secret_ref \
         AND k.entity_id = b.entity_id AND k.retired_at IS NULL \
  WHERE e.entity_id = $1::uuid ORDER BY e.employee_code";

/// The employees as the register's checks need them.
pub async fn known(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<Vec<Known>, CommandError> {
    let date = |r: &Value, key: &str| text(r, key).and_then(|d| d.parse().ok());
    rows(tx, EMPLOYEES, vec![id(&entity_id)])
        .await?
        .iter()
        .map(|r| {
            Ok(Known {
                employee_id: parsed(r, "employee_id")?,
                code: parsed(r, "employee_code")?,
                name: parsed(r, "employee_name")?,
                joined_on: date(r, "joined_on"),
                exit_on: date(r, "exit_on"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_says_which_part_is_wrong() {
        let day = |d| NaiveDate::from_ymd_opt(2027, 3, d);
        let some = |t: &str| Some(t.to_string());
        let ok = Profile {
            joined_on: day(1),
            exit_on: day(1),
            work_state: some("MH"),
            pt_category: some("WOMEN"),
            uan: some("100123456789"),
            esi_number: some("3100123456"),
            ..Profile::default()
        };
        assert_eq!(ok.check(), Ok(()));
        for (wrong, why) in [
            (
                Profile {
                    joined_on: day(2),
                    exit_on: day(1),
                    ..Profile::default()
                },
                "exit_before_joining",
            ),
            (
                Profile {
                    work_state: some("Mh"),
                    ..Profile::default()
                },
                "work_state_invalid",
            ),
            (
                Profile {
                    pt_category: some(""),
                    ..Profile::default()
                },
                "pt_category_invalid",
            ),
            (
                Profile {
                    uan: some("12"),
                    ..Profile::default()
                },
                "uan_invalid",
            ),
            (
                Profile {
                    esi_number: some("310012345x"),
                    ..Profile::default()
                },
                "esi_number_invalid",
            ),
        ] {
            assert_eq!(wrong.check().unwrap_err().reason(), why);
        }
    }
}
