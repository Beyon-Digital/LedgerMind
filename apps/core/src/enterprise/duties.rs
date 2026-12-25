//! Duty conflicts: people whose access lets them do two steps that are meant to
//! be two people's. Decided from capabilities alone, so it says what somebody
//! could do. An approval rule may still stop them approving their own request.

use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::roles::{capability::*, Source, SOURCE_COLUMNS, SOURCE_JOINS};
use crate::workspaces::{sql, WorkspaceError};

/// One pair of duties that should not meet in one person.
#[derive(Debug, PartialEq, Eq)]
pub struct Rule {
    pub code: &'static str,
    /// Holding all of these is the conflict.
    pub capabilities: &'static [&'static str],
    pub reason: &'static str,
}

pub const RULES: &[Rule] = &[
    Rule {
        code: "create_and_approve_bill",
        capabilities: &[BILL_DRAFT, BILL_APPROVE],
        reason: "Can enter a bill and approve it, so a bill nobody else has seen could be paid.",
    },
    Rule {
        code: "prepare_and_approve_payment",
        capabilities: &[PAYMENT_PREPARE, PAYMENT_APPROVE],
        reason: "Can prepare a payment and approve it, so no second person checks who is paid or how much.",
    },
    Rule {
        code: "approve_and_release_payment",
        capabilities: &[PAYMENT_APPROVE, PAYMENT_RELEASE],
        reason: "Can approve a payment and release it, so one person can send money out.",
    },
    Rule {
        code: "change_bank_details_and_pay",
        capabilities: &[PARTY_WRITE, PAYMENT_RELEASE],
        reason: "Can change a vendor's bank details and release a payment to that vendor, so money could be sent to another account.",
    },
    Rule {
        code: "prepare_and_approve_payroll",
        capabilities: &[PAYROLL_PREPARE, PAYROLL_APPROVE],
        reason: "Can prepare a month's payroll and approve it, so no second person checks who is paid or how much.",
    },
];

/// The rules these capabilities break.
pub fn conflicts(capabilities: &[String]) -> Vec<&'static Rule> {
    RULES
        .iter()
        .filter(|rule| {
            rule.capabilities
                .iter()
                .all(|needed| capabilities.iter().any(|held| held == needed))
        })
        .collect()
}

/// Everybody with a conflict, and how many were looked at. API keys are looked
/// at too; the platform's own worker is not a person's access and is left out.
pub async fn report(
    registry: &DbRegistry,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Value, WorkspaceError> {
    let rows = registry
        .catalog
        .query_all(sql(
            &format!(
                "SELECT m.id::text AS membership_id, m.user_id::text AS user_id, m.granted_scopes, \
                        ak.id::text AS api_key_id, ak.name AS key_name, \
                        (SELECT l.note FROM global_catalog.workspace_invite_links l \
                          WHERE l.tenant_id = $2 AND l.accepted_by = m.user_id \
                          ORDER BY l.accepted_at DESC LIMIT 1) AS label, {SOURCE_COLUMNS} \
                 FROM global_catalog.entity_memberships m {SOURCE_JOINS} \
                 WHERE m.entity_id = $1 AND m.status = 'ACTIVE' \
                   AND (m.user_id IS NOT NULL OR (ak.revoked_at IS NULL AND ak.expires_at > NOW())) \
                   AND COALESCE((SELECT u.is_active FROM global_catalog.users u \
                                  WHERE u.id = m.user_id), TRUE) \
                 ORDER BY m.created_at, m.id"
            ),
            vec![entity_id.into(), tenant_id.into()],
        ))
        .await?;
    let mut people = Vec::new();
    for row in &rows {
        let source = Source::from_row(row)?;
        let scopes: Vec<String> = row.try_get("", "granted_scopes")?;
        let found = conflicts(&source.capabilities(&scopes));
        if found.is_empty() {
            continue;
        }
        let text = |column: &str| row.try_get::<Option<String>>("", column);
        let label = match text("key_name")? {
            Some(name) => Some(name),
            None => text("label")?,
        };
        people.push(json!({
            "membership_id": text("membership_id")?,
            "user_id": text("user_id")?,
            "api_key_id": text("api_key_id")?,
            "label": label,
            "role": source.role(),
            "role_name": text("custom_role_name")?,
            "conflicts": found.iter().map(|rule| json!({
                "code": rule.code,
                "reason": rule.reason,
                "capabilities": rule.capabilities,
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({
        "checked": rows.len(),
        "people": people,
        "rules": RULES.iter().map(|rule| json!({
            "code": rule.code,
            "reason": rule.reason,
            "capabilities": rule.capabilities,
        })).collect::<Vec<_>>(),
    }))
}
