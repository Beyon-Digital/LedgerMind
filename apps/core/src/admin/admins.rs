//! Who the platform operators are: list, add, change a role, revoke. Owners
//! only (see [`super::roles`]). The first owner is made with SQL, as
//! `docs/admin/api-contract.md` ("Granting platform admin") describes.
//!
//! There is always an owner who can act: the last one can be neither revoked,
//! given a lower role nor deactivated. A deactivated account has no operator
//! access and does not count. Every change holds a table lock while it is judged, so two
//! owners who revoke each other at the same moment cannot both succeed.

use axum::{
    extract::{Path, State},
    Json,
};
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait, Value};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use super::{
    audit, auth::AdminPrincipal, error::AdminError, registry, roles::Role, sql, users, validate,
    AdminJson,
};
use crate::AppState;

/// One active operator, as the rules see them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Active {
    pub user_id: Uuid,
    pub role: Role,
    /// Whether the account itself is active.
    pub able: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Add an operator, or give one another role.
    Grant {
        user_id: Uuid,
        role: Role,
    },
    Revoke {
        user_id: Uuid,
    },
    /// Deactivate the account, whoever it belongs to.
    Deactivate {
        user_id: Uuid,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Yourself,
    LastOwner,
    NotActive,
}

/// May `actor` make this change? `active` holds every active operator.
pub fn decide(active: &[Active], actor: Uuid, change: Change) -> Result<(), Refusal> {
    let last_owner = |user_id: Uuid| {
        let mut owners = active
            .iter()
            .filter(|admin| admin.role == Role::Owner && admin.able);
        owners.clone().count() == 1 && owners.any(|admin| admin.user_id == user_id)
    };
    match change {
        Change::Grant { user_id, role } if role != Role::Owner && last_owner(user_id) => {
            Err(Refusal::LastOwner)
        }
        Change::Grant { .. } => Ok(()),
        Change::Revoke { user_id } if user_id == actor => Err(Refusal::Yourself),
        Change::Revoke { user_id } if !active.iter().any(|a| a.user_id == user_id) => {
            Err(Refusal::NotActive)
        }
        Change::Revoke { user_id } if last_owner(user_id) => Err(Refusal::LastOwner),
        Change::Deactivate { user_id } if last_owner(user_id) => Err(Refusal::LastOwner),
        Change::Revoke { .. } | Change::Deactivate { .. } => Ok(()),
    }
}

impl From<Refusal> for AdminError {
    fn from(refusal: Refusal) -> Self {
        AdminError::conflict(match refusal {
            Refusal::Yourself => "you cannot revoke yourself; ask another owner",
            Refusal::LastOwner => "this is the last owner; make someone else an owner first",
            Refusal::NotActive => "this person is not an active operator",
        })
    }
}

const SELECT: &str = "SELECT a.user_id::text AS user_id, u.email, a.role, a.granted_by, \
     a.granted_at, a.revoked_at, a.note \
     FROM global_catalog.platform_admins a \
     LEFT JOIN global_catalog.users u ON u.id = a.user_id";

fn item(row: &sea_orm::QueryResult) -> Result<JsonValue, AdminError> {
    Ok(json!({
        "user_id": sql::get::<String>(row, "user_id")?,
        "email": sql::get::<Option<String>>(row, "email")?,
        "role": sql::get::<String>(row, "role")?,
        "granted_by": sql::get::<String>(row, "granted_by")?,
        "granted_at": sql::ts(row, "granted_at")?,
        "revoked_at": sql::opt_ts(row, "revoked_at")?,
        "note": sql::get::<Option<String>>(row, "note")?,
    }))
}

async fn load<C: ConnectionTrait>(conn: &C, user_id: Uuid) -> Result<JsonValue, AdminError> {
    let row = conn
        .query_one(sql::stmt(
            format!("{SELECT} WHERE a.user_id = $1::uuid"),
            vec![Value::from(user_id.to_string())],
        ))
        .await?
        .ok_or_else(|| AdminError::not_found("operator not found"))?;
    item(&row)
}

/// Every active operator, with changes to the table held off until the
/// transaction ends.
pub(super) async fn lock_active(tx: &DatabaseTransaction) -> Result<Vec<Active>, AdminError> {
    tx.execute_unprepared("LOCK TABLE global_catalog.platform_admins IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    let rows = tx
        .query_all(sql::stmt(
            "SELECT a.user_id::text AS user_id, a.role, COALESCE(u.is_active, TRUE) AS able \
             FROM global_catalog.platform_admins a \
             LEFT JOIN global_catalog.users u ON u.id = a.user_id \
             WHERE a.revoked_at IS NULL",
            vec![],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            let role: String = sql::get(row, "role")?;
            Ok(Active {
                user_id: sql::uuid_col(row, "user_id")?,
                role: Role::parse(&role)
                    .ok_or_else(|| AdminError::Internal("unknown operator role".to_string()))?,
                able: sql::get(row, "able")?,
            })
        })
        .collect()
}

fn actor_id(admin: &AdminPrincipal) -> Result<Uuid, AdminError> {
    Uuid::parse_str(admin.subject.trim())
        .map_err(|_| AdminError::Internal("operator subject is not a uuid".to_string()))
}

/// `GET /admins`: active operators first, then the revoked ones.
pub async fn list(
    State(state): State<AppState>,
    _admin: AdminPrincipal,
) -> Result<Json<JsonValue>, AdminError> {
    let rows = registry(&state)?
        .catalog
        .query_all(sql::stmt(
            format!("{SELECT} ORDER BY (a.revoked_at IS NOT NULL), a.granted_at, a.user_id"),
            vec![],
        ))
        .await?;
    let items: Result<Vec<_>, _> = rows.iter().map(item).collect();
    Ok(Json(json!({ "items": items? })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantBody {
    user_id: String,
    role: String,
    reason: String,
}

/// `POST /admins`: add an operator, bring a revoked one back, or change a role.
pub async fn grant(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    AdminJson(body): AdminJson<GrantBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user_id = sql::parse_uuid(&body.user_id, "user_id")?;
    let role = Role::parse(body.role.trim())
        .ok_or_else(|| AdminError::invalid("role must be viewer, support, operator or owner"))?;
    let reason = validate::require_reason(&body.reason)?;
    let tx = registry.catalog.begin().await?;
    users::require_user(&tx, user_id).await?;
    let active = lock_active(&tx).await?;
    decide(&active, actor_id(&admin)?, Change::Grant { user_id, role })?;
    let previous = active
        .iter()
        .find(|admin| admin.user_id == user_id)
        .map(|admin| admin.role.as_str());
    tx.execute(sql::stmt(
        "INSERT INTO global_catalog.platform_admins (user_id, granted_by, note, role) \
         VALUES ($1::uuid, $2, $3, $4) \
         ON CONFLICT (user_id) DO UPDATE SET role = EXCLUDED.role, \
           granted_by = EXCLUDED.granted_by, note = EXCLUDED.note, granted_at = NOW(), \
           revoked_at = NULL",
        vec![
            Value::from(user_id.to_string()),
            Value::from(admin.subject.clone()),
            Value::from(reason.clone()),
            Value::from(role.as_str().to_string()),
        ],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "admin.grant",
        "user",
        &user_id.to_string(),
        json!({ "role": role.as_str(), "previous_role": previous, "reason": reason }),
    )
    .await?;
    let view = load(&tx, user_id).await?;
    tx.commit().await?;
    Ok(Json(view))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevokeBody {
    reason: String,
}

/// `POST /admins/{user_id}/revoke`
pub async fn revoke(
    State(state): State<AppState>,
    admin: AdminPrincipal,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<RevokeBody>,
) -> Result<Json<JsonValue>, AdminError> {
    let registry = registry(&state)?;
    let user_id = sql::parse_uuid(&id, "user id")?;
    let reason = validate::require_reason(&body.reason)?;
    let tx = registry.catalog.begin().await?;
    let active = lock_active(&tx).await?;
    load(&tx, user_id).await?;
    decide(&active, actor_id(&admin)?, Change::Revoke { user_id })?;
    tx.execute(sql::stmt(
        "UPDATE global_catalog.platform_admins SET revoked_at = NOW() WHERE user_id = $1::uuid",
        vec![Value::from(user_id.to_string())],
    ))
    .await?;
    audit::record(
        &tx,
        &admin,
        "admin.revoke",
        "user",
        &user_id.to_string(),
        json!({ "reason": reason }),
    )
    .await?;
    let view = load(&tx, user_id).await?;
    tx.commit().await?;
    Ok(Json(view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn change() -> impl Strategy<Value = (u128, Change)> {
        (0_u128..5, 0_u128..5, 0_usize..6).prop_map(|(actor, target, kind)| {
            let user_id = Uuid::from_u128(target);
            let change = match kind {
                4 => Change::Revoke { user_id },
                5 => Change::Deactivate { user_id },
                role => Change::Grant {
                    user_id,
                    role: Role::ALL[role],
                },
            };
            (actor, change)
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 11: from any set of operators with an owner, any sequence of
        /// accepted changes leaves at least one owner who can act, and no accepted
        /// change is a self-revoke.
        /// Validates: Requirements 8.8
        #[test]
        fn property_11_there_is_always_an_owner(changes in prop::collection::vec(change(), 0..40)) {
            let mut active = vec![Active { user_id: Uuid::from_u128(0), role: Role::Owner, able: true }];
            for (actor, change) in changes {
                let actor = Uuid::from_u128(actor);
                if decide(&active, actor, change).is_err() {
                    continue;
                }
                match change {
                    Change::Grant { user_id, role } => {
                        let able = active.iter().all(|a| a.user_id != user_id || a.able);
                        active.retain(|admin| admin.user_id != user_id);
                        active.push(Active { user_id, role, able });
                    }
                    Change::Revoke { user_id } => {
                        prop_assert_ne!(user_id, actor);
                        active.retain(|admin| admin.user_id != user_id);
                    }
                    Change::Deactivate { user_id } => {
                        for admin in active.iter_mut().filter(|a| a.user_id == user_id) {
                            admin.able = false;
                        }
                    }
                }
                prop_assert!(active.iter().any(|a| a.role == Role::Owner && a.able));
            }
        }
    }

    #[test]
    fn refusals_name_what_is_wrong() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let active = [
            Active {
                user_id: a,
                role: Role::Owner,
                able: true,
            },
            Active {
                user_id: b,
                role: Role::Viewer,
                able: true,
            },
        ];
        let revoke = |user_id| Change::Revoke { user_id };
        assert_eq!(decide(&active, a, revoke(a)), Err(Refusal::Yourself));
        assert_eq!(decide(&active, b, revoke(a)), Err(Refusal::LastOwner));
        assert_eq!(decide(&active, a, revoke(b)), Ok(()));
        assert_eq!(
            decide(&active, a, revoke(Uuid::from_u128(3))),
            Err(Refusal::NotActive)
        );
        let lower = Change::Grant {
            user_id: a,
            role: Role::Operator,
        };
        assert_eq!(decide(&active, a, lower), Err(Refusal::LastOwner));
    }
}
