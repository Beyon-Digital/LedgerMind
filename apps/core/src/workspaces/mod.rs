//! Self-service provisioning. Catalog row locks serialize retries across processes;
//! activation follows committed schema migrations and tenant seeds.
pub(crate) mod http;
pub mod members;
pub use http::router;

use crate::{
    auth::TenantContext,
    db::{
        routing::{resolve_target, with_tenant_connection},
        DbRegistry,
    },
    errors::PersistenceError,
};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseTransaction, DbErr, Statement, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{0}")]
    Conflict(&'static str),
    #[error("Workspace access denied")]
    Forbidden,
    /// A refusal the caller must be able to tell from the others: answered
    /// 403 with its own stable code and words.
    #[error("{message}")]
    Refused {
        code: &'static str,
        message: &'static str,
    },
    #[error("Workspace not found")]
    NotFound,
    #[error("Workspace storage is temporarily unavailable")]
    Storage,
}
impl From<DbErr> for WorkspaceError {
    fn from(_: DbErr) -> Self {
        Self::Storage
    }
}
impl From<PersistenceError> for WorkspaceError {
    fn from(_: PersistenceError) -> Self {
        Self::Storage
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub base_currency: String,
    pub country: String,
    pub fiscal_year_start_month: i32,
    pub business_type: String,
}
impl Preferences {
    pub fn validate(&self) -> Result<(), WorkspaceError> {
        // Supported ISO-4217 accounting currencies; rejecting unknown codes also
        // prevents silently creating books in a non-currency like XXX or XTS.
        const CURRENCIES: &str = "AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB BRL BSD BTN BWP BYN BZD CAD CDF CHF CLP CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB EUR FJD FKP GBP GEL GHS GIP GMD GNF GTQ GYD HKD HNL HTG HUF IDR ILS INR IQD IRR ISK JMD JOD JPY KES KGS KHR KMF KPW KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON RSD RUB RWF SAR SBD SCR SDG SEK SGD SHP SLE SOS SRD SSP STN SVC SYP SZL THB TJS TMT TND TOP TRY TTD TWD TZS UAH UGX USD UYU UZS VES VND VUV WST XAF XCD XOF XPF YER ZAR ZMW ZWG";
        if !CURRENCIES
            .split_whitespace()
            .any(|c| c == self.base_currency)
        {
            return Err(WorkspaceError::Invalid("Unsupported base_currency"));
        }
        if self.country.len() != 2 || !self.country.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(WorkspaceError::Invalid(
                "country must be a two-letter uppercase code",
            ));
        }
        if !(1..=12).contains(&self.fiscal_year_start_month) {
            return Err(WorkspaceError::Invalid(
                "fiscal_year_start_month must be between 1 and 12",
            ));
        }
        if !matches!(self.business_type.as_str(), "service" | "retail") {
            return Err(WorkspaceError::Invalid(
                "business_type must be service or retail",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateWorkspace {
    pub name: String,
    pub preferences: Preferences,
}
impl CreateWorkspace {
    pub fn validate(&self) -> Result<(), WorkspaceError> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 255
            || self.name.chars().any(char::is_control)
        {
            return Err(WorkspaceError::Invalid(
                "name must contain 1 to 255 printable characters",
            ));
        }
        self.preferences.validate()
    }
}

#[derive(Debug, Serialize)]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    pub failure_code: Option<String>,
}

pub fn provisioning_id(owner: Uuid, key: &str) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(b"ledgermind/workspace/v1\0");
    hash.update(owner.as_bytes());
    hash.update(key.as_bytes());
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}
pub fn schema_name(id: Uuid) -> String {
    format!("tenant_{}", id.simple())
}
pub(crate) fn sql(query: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, query, values)
}
pub(crate) fn token_hash(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

pub const OWNER_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "tax:read",
    "tax:write",
    "media:read",
    "media:write",
    "copilot:write",
    "invoice:approve",
    "workspace:read",
    "workspace:write",
];

pub(crate) async fn bind_profile(
    tx: &DatabaseTransaction,
    owner: Uuid,
    issuer: &str,
) -> Result<(), WorkspaceError> {
    // Historical users columns remain frozen. These values are non-authenticating
    // FK anchors, never a source of verified email or credential authority.
    tx.execute(sql("INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) VALUES ($1,$2,'!external-auth','','') ON CONFLICT (id) DO NOTHING", vec![owner.into(), format!("{owner}@external.invalid").into()])).await?;
    tx.execute(sql("INSERT INTO global_catalog.external_identity_profiles (user_id,issuer) VALUES ($1,$2) ON CONFLICT (user_id) DO NOTHING", vec![owner.into(), issuer.into()])).await?;
    let row = tx.query_one(sql("SELECT u.is_active, p.issuer FROM global_catalog.users u JOIN global_catalog.external_identity_profiles p ON p.user_id=u.id WHERE u.id=$1", vec![owner.into()])).await?.ok_or(WorkspaceError::Forbidden)?;
    if !row.try_get::<bool>("", "is_active")? || row.try_get::<String>("", "issuer")? != issuer {
        return Err(WorkspaceError::Forbidden);
    }
    Ok(())
}

pub async fn status(
    registry: &DbRegistry,
    owner: Uuid,
    id: Uuid,
) -> Result<Workspace, WorkspaceError> {
    let row = registry.catalog.query_one(sql("SELECT id,name,status,failure_code FROM global_catalog.tenants WHERE id=$1 AND provisioning_owner=$2", vec![id.into(), owner.into()])).await?.ok_or(WorkspaceError::NotFound)?;
    Ok(Workspace {
        id: row.try_get("", "id")?,
        name: row.try_get("", "name")?,
        status: row.try_get("", "status")?,
        failure_code: row.try_get("", "failure_code")?,
    })
}

async fn member_status(
    registry: &DbRegistry,
    identity: Uuid,
    id: Uuid,
) -> Result<Workspace, WorkspaceError> {
    let row = registry
        .catalog
        .query_one(sql(
            // A `\` line continuation drops the newline AND the next line's
            // indentation, so each line needs its own trailing space.
            "SELECT t.id,t.name,t.status,t.failure_code \
             FROM global_catalog.tenants t \
             JOIN global_catalog.tenant_assignments ta ON ta.tenant_id=t.id \
             WHERE t.id=$1 AND ta.user_id=$2",
            vec![id.into(), identity.into()],
        ))
        .await?
        .ok_or(WorkspaceError::NotFound)?;
    Ok(Workspace {
        id: row.try_get("", "id")?,
        name: row.try_get("", "name")?,
        status: row.try_get("", "status")?,
        failure_code: row.try_get("", "failure_code")?,
    })
}

pub async fn provision(
    registry: &DbRegistry,
    owner: Uuid,
    issuer: &str,
    key: &str,
    request: CreateWorkspace,
) -> Result<Workspace, WorkspaceError> {
    request.validate()?;
    if key.is_empty()
        || key.len() > 128
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
    {
        return Err(WorkspaceError::Invalid(
            "Idempotency-Key must contain 1 to 128 URL-safe characters",
        ));
    }
    let id = provisioning_id(owner, key);
    let schema = schema_name(id);
    let payload = serde_json::to_value(&request).map_err(|_| WorkspaceError::Storage)?;
    let tx = registry.catalog.begin().await?;
    // Serializes different keys from one identity as well as retries. The
    // owner uniqueness constraint is a second invariant against race duplicates.
    tx.query_one(sql(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        vec![owner.to_string().into()],
    ))
    .await?;
    let existing = tx.query_one(sql("SELECT id,provisioning_payload FROM global_catalog.tenants WHERE provisioning_owner=$1", vec![owner.into()])).await?;
    if let Some(row) = existing {
        if row.try_get::<Uuid>("", "id")? != id
            || row.try_get::<serde_json::Value>("", "provisioning_payload")? != payload
        {
            return Err(WorkspaceError::Conflict(
                "A workspace request already exists with different defaults or idempotency key",
            ));
        }
    } else {
        if tx.query_one(sql("SELECT 1 AS assigned FROM global_catalog.tenant_assignments WHERE user_id=$1 LIMIT 1", vec![owner.into()])).await?.is_some() { return Err(WorkspaceError::Conflict("Identity already has a workspace assignment")); }
        tx.execute(sql("INSERT INTO global_catalog.tenants (id,name,target_schema_name,status,provisioning_key,provisioning_owner,provisioning_payload) VALUES ($1,$2,$3,'PROVISIONING',$1,$4,$5)", vec![id.into(), request.name.trim().into(), schema.clone().into(), owner.into(), payload.into()])).await?;
    }
    tx.commit().await?;

    let tx = registry.catalog.begin().await?;
    let row = tx
        .query_one(sql(
            "SELECT status FROM global_catalog.tenants WHERE id=$1 FOR UPDATE",
            vec![id.into()],
        ))
        .await?
        .ok_or(WorkspaceError::NotFound)?;
    if row.try_get::<String>("", "status")? == "ACTIVE" {
        tx.commit().await?;
        return status(registry, owner, id).await;
    }
    tx.execute(sql(
        "UPDATE global_catalog.tenants SET status='PROVISIONING',failure_code=NULL WHERE id=$1",
        vec![id.into()],
    ))
    .await?;
    if seed_tenant(registry, id, &schema, request.preferences)
        .await
        .is_err()
    {
        tx.execute(sql("UPDATE global_catalog.tenants SET status='FAILED',failure_code='TENANT_STORAGE_UNAVAILABLE' WHERE id=$1", vec![id.into()])).await?;
        tx.commit().await?;
        return Err(WorkspaceError::Storage);
    }
    bind_profile(&tx, owner, issuer).await?;
    tx.execute(sql("INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) VALUES ($1,$2,'COMPANY_OWNER',$3) ON CONFLICT (user_id,tenant_id) DO NOTHING", vec![owner.into(), id.into(), OWNER_SCOPES.iter().map(|s| s.to_string()).collect::<Vec<_>>().into()])).await?;
    tx.execute(sql(
        "UPDATE global_catalog.tenants SET status='ACTIVE',failure_code=NULL WHERE id=$1",
        vec![id.into()],
    ))
    .await?;
    tx.commit().await?;
    status(registry, owner, id).await
}

async fn seed_tenant(
    registry: &DbRegistry,
    id: Uuid,
    schema: &str,
    preferences: Preferences,
) -> Result<(), WorkspaceError> {
    let safe =
        crate::identifiers::assert_safe_schema_name(schema).map_err(|_| WorkspaceError::Storage)?;
    let conn = registry.dedicated_tenant_pool_connection().await?;
    conn.execute_unprepared(&format!("CREATE SCHEMA IF NOT EXISTS \"{safe}\""))
        .await?;
    crate::db::provisioner::apply_tenant_template(&conn, safe).await?;
    let context = TenantContext {
        user_id: String::new(),
        tenant_id: id.to_string(),
        schema_name: schema.into(),
        scopes: vec![],
    };
    let business_type = preferences.business_type.clone();
    let country = preferences.country.clone();
    let tenant_id = context.tenant_id.clone();
    let target = resolve_target(registry, &context).await?;
    with_tenant_connection(registry, target, move |tx| Box::pin(async move {
        tx.execute(sql("INSERT INTO workspace_preferences (base_currency,country,fiscal_year_start_month,business_type) VALUES ($1,$2,$3,$4) ON CONFLICT (singleton) DO NOTHING", vec![preferences.base_currency.into(), preferences.country.into(), preferences.fiscal_year_start_month.into(), preferences.business_type.clone().into()])).await?;
        // Seed the country's starter chart inside this atomic provisioning
        // tx. HC11: the ACCOUNT_UPSERT commit path is retired — chart rows
        // are written directly (chart_of_accounts is the canonical account
        // master on both lanes).
        crate::accounting::seed_starter_chart(tx, &tenant_id, &country, &business_type).await?;
        Ok(())
    })).await
}

#[derive(Debug, Serialize)]
pub struct PreferenceView {
    #[serde(flatten)]
    pub preferences: Preferences,
    pub version: i32,
    pub updated_at: String,
}
pub async fn preferences(
    registry: &DbRegistry,
    context: &TenantContext,
    update: Option<(Preferences, i32)>,
) -> Result<PreferenceView, WorkspaceError> {
    if let Some((value, expected)) = &update {
        value.validate()?;
        if !(0..i32::MAX).contains(expected) {
            return Err(WorkspaceError::Invalid("expected_version is out of range"));
        }
    }
    let target = resolve_target(registry, context).await?;
    with_tenant_connection(registry, target, move |tx| Box::pin(async move {
        // Prevent the first posting from racing a base-currency change. Ledger
        // INSERT takes ROW EXCLUSIVE on this table, conflicting with SHARE.
        // HC03: on an activated tenant the canonical runtime writes
        // book_journal_lines instead — lock the lane's write table.
        if update.is_some() {
            let lock_sql = match crate::accounting::canonical::scope(tx).await? {
                crate::accounting::canonical::LaneScope::Canonical { .. } => {
                    "LOCK TABLE book_journal_lines IN SHARE MODE"
                }
                crate::accounting::canonical::LaneScope::Legacy => {
                    "LOCK TABLE projected_ledger_entries IN SHARE MODE"
                }
            };
            tx.execute_unprepared(lock_sql).await?;
        }
        let row = tx.query_one(sql("SELECT base_currency,country,fiscal_year_start_month,business_type,version,updated_at FROM workspace_preferences WHERE singleton=TRUE FOR UPDATE", vec![])).await?.ok_or(WorkspaceError::NotFound)?;
        let mut result = PreferenceView { preferences: Preferences { base_currency: row.try_get("", "base_currency")?, country: row.try_get("", "country")?, fiscal_year_start_month: row.try_get("", "fiscal_year_start_month")?, business_type: row.try_get("", "business_type")? }, version: row.try_get("", "version")?, updated_at: crate::render::format_utc_isoformat(row.try_get("", "updated_at")?) };
        if let Some((value, expected)) = update {
            if result.version != expected { return Err(WorkspaceError::Conflict("Preferences version is stale")); }
            // A posting on EITHER era's table freezes the base currency —
            // projected_ledger_entries covers pre-cutover history,
            // book_journal_lines covers the canonical runtime.
            if result.preferences.base_currency != value.base_currency && tx.query_one(sql("SELECT 1 AS posted FROM (SELECT 1 FROM projected_ledger_entries LIMIT 1 UNION ALL SELECT 1 FROM book_journal_lines LIMIT 1) p LIMIT 1",vec![])).await?.is_some() { return Err(WorkspaceError::Conflict("Base currency cannot change after the first posting")); }
            let now = chrono::Utc::now();
            tx.execute(sql("UPDATE workspace_preferences SET base_currency=$1,country=$2,fiscal_year_start_month=$3,business_type=$4,version=version+1,updated_at=$5 WHERE singleton=TRUE", vec![value.base_currency.clone().into(),value.country.clone().into(),value.fiscal_year_start_month.into(),value.business_type.clone().into(),now.into()])).await?;
            result.preferences=value; result.version+=1; result.updated_at=crate::render::format_utc_isoformat(now);
        }
        Ok(result)
    })).await
}

pub async fn accept_invitation(
    registry: &DbRegistry,
    identity: Uuid,
    issuer: &str,
    raw_token: &str,
) -> Result<Workspace, WorkspaceError> {
    if raw_token.trim().is_empty() || raw_token.len() > 512 {
        return Err(WorkspaceError::Invalid("invitation token is invalid"));
    }
    // Copy-link invitations: a token that is a link is handled there; anything
    // else falls through to the identity-bound invitation table below.
    if let Some(workspace) = members::accept_link(registry, identity, issuer, raw_token).await? {
        return Ok(workspace);
    }
    let hash = token_hash(raw_token);
    let tx = registry.catalog.begin().await?;
    let row = tx.query_one(sql(
        "SELECT id,tenant_id,intended_identity,assigned_role,granted_scopes,expires_at,accepted_at FROM global_catalog.workspace_invitations WHERE token_hash=$1 FOR UPDATE",
        vec![hash.into()],
    )).await?.ok_or(WorkspaceError::NotFound)?;
    let intended: Uuid = row.try_get("", "intended_identity")?;
    let accepted: Option<chrono::DateTime<chrono::Utc>> = row.try_get("", "accepted_at")?;
    let expires: chrono::DateTime<chrono::Utc> = row.try_get("", "expires_at")?;
    if intended != identity || accepted.is_some() || expires <= chrono::Utc::now() {
        return Err(WorkspaceError::Forbidden);
    }
    bind_profile(&tx, identity, issuer).await?;
    let tenant_id: Uuid = row.try_get("", "tenant_id")?;
    let role: String = row.try_get("", "assigned_role")?;
    let scopes: Vec<String> = row.try_get("", "granted_scopes")?;
    tx.execute(sql(
        "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) SELECT $1,$2,$3::global_catalog.user_role,$4 WHERE NOT EXISTS (SELECT 1 FROM global_catalog.tenant_assignments WHERE user_id=$1 AND tenant_id=$2)",
        vec![identity.into(), tenant_id.into(), role.into(), scopes.into()],
    )).await?;
    tx.execute(sql("UPDATE global_catalog.workspace_invitations SET accepted_identity=$1,accepted_at=NOW() WHERE id=$2", vec![identity.into(), row.try_get::<Uuid>("", "id")?.into()])).await?;
    tx.commit().await?;
    member_status(registry, identity, tenant_id).await
}

#[cfg(test)]
mod owner_scope_tests {
    #[test]
    fn provisioned_owner_can_approve_supported_financial_work() {
        let scopes = super::OWNER_SCOPES
            .iter()
            .map(|scope| scope.to_string())
            .collect::<Vec<_>>();
        let capabilities =
            crate::finance::authorization::roles::capabilities_for("COMPANY_OWNER", &scopes);
        for required in [
            "invoice:issue",
            "invoice:correct",
            "bill:approve",
            "payment:approve",
        ] {
            assert!(
                capabilities.iter().any(|capability| capability == required),
                "a freshly provisioned owner is missing {required}"
            );
        }
    }
}
