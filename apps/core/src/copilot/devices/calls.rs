//! Client_Calls: one machine tool call waiting on, or done by, a device.
//!
//! Every state change is a compare-and-set, so a call is decided once and
//! answered once. An approval-needed call can only reach `completed` or
//! `failed` through `approved`: that is the server's half of "ask per action".

use chrono::{DateTime, Utc};
use sea_orm::QueryResult;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::{col, owner, query, uuid_col, DeviceError};
use crate::auth::TenantContext;
use crate::db::DbRegistry;

/// How long a call waits for its device before the run moves on.
pub const CALL_TTL_MINUTES: i64 = 60;

#[derive(Debug, Clone, Serialize)]
pub struct ClientCall {
    pub id: Uuid,
    pub run_id: Uuid,
    pub conversation_id: Uuid,
    pub tool_call_id: Uuid,
    pub device_id: Uuid,
    pub tool: String,
    pub arguments: Value,
    pub args_digest: String,
    /// `free` or `ask`.
    pub approval: String,
    pub state: String,
    pub result: Option<Value>,
    pub decided_at: Option<DateTime<Utc>>,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

const COLS: &str = "c.id::text AS id, c.run_id::text AS run_id, \
     r.conversation_id::text AS conversation_id, c.tool_call_id::text AS tool_call_id, \
     c.device_id::text AS device_id, c.tool, c.arguments, c.args_digest, c.approval, c.state, \
     c.result, c.decided_at, c.expires_at, c.created_at";

fn from_row(row: &QueryResult) -> Result<ClientCall, DeviceError> {
    Ok(ClientCall {
        id: uuid_col(row, "id")?,
        run_id: uuid_col(row, "run_id")?,
        conversation_id: uuid_col(row, "conversation_id")?,
        tool_call_id: uuid_col(row, "tool_call_id")?,
        device_id: uuid_col(row, "device_id")?,
        tool: col(row, "tool")?,
        arguments: col(row, "arguments")?,
        args_digest: col(row, "args_digest")?,
        approval: col(row, "approval")?,
        state: col(row, "state")?,
        result: col(row, "result")?,
        decided_at: col(row, "decided_at")?,
        expires_at: col(row, "expires_at")?,
        created_at: col(row, "created_at")?,
    })
}

fn many(rows: &[QueryResult]) -> Result<Vec<ClientCall>, DeviceError> {
    rows.iter().map(from_row).collect()
}

/// The person's call on this device, in any state.
pub async fn get(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
    id: Uuid,
) -> Result<Option<ClientCall>, DeviceError> {
    query(
        registry,
        ctx,
        format!(
            "SELECT {COLS} FROM ai_client_calls c JOIN ai_runs r ON r.id = c.run_id \
             WHERE c.id = $1::uuid AND c.device_id = $2::uuid AND c.owner_user_id = $3::uuid"
        ),
        vec![
            id.to_string().into(),
            device_id.to_string().into(),
            owner(ctx)?.to_string().into(),
        ],
    )
    .await?
    .first()
    .map(from_row)
    .transpose()
}

/// Calls this device still has to answer, oldest first.
pub async fn open_for_device(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
) -> Result<Vec<ClientCall>, DeviceError> {
    many(
        &query(
            registry,
            ctx,
            format!(
                "SELECT {COLS} FROM ai_client_calls c JOIN ai_runs r ON r.id = c.run_id \
                 WHERE c.device_id = $1::uuid AND c.owner_user_id = $2::uuid \
                 AND c.state IN ('pending', 'approved') AND r.status = 'client_tool_pending' \
                 ORDER BY c.created_at, c.id LIMIT 50"
            ),
            vec![device_id.to_string().into(), owner(ctx)?.to_string().into()],
        )
        .await?,
    )
}

/// Whether the person already approved a screen capture in this run.
pub async fn screen_granted(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<bool, DeviceError> {
    Ok(!query(
        registry,
        ctx,
        "SELECT 1 AS one FROM ai_client_calls WHERE run_id = $1::uuid \
         AND owner_user_id = $2::uuid AND tool = 'machine_computer' AND approval = 'ask' \
         AND arguments->>'action' IN ('screenshot', 'zoom') \
         AND state IN ('approved', 'completed', 'failed') AND decided_at IS NOT NULL LIMIT 1"
            .to_string(),
        vec![run_id.to_string().into(), owner(ctx)?.to_string().into()],
    )
    .await?
    .is_empty())
}

/// The person's decision on a pending approval-needed call whose run is still
/// waiting for it. `None` when something else got there first.
pub async fn decide(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
    id: Uuid,
    approve: bool,
    preview: &Value,
) -> Result<bool, DeviceError> {
    Ok(!query(
        registry,
        ctx,
        "UPDATE ai_client_calls c SET state = $4, preview = $5::jsonb, decided_at = NOW(), \
         updated_at = NOW() FROM ai_runs r \
         WHERE c.id = $1::uuid AND c.device_id = $2::uuid AND c.owner_user_id = $3::uuid \
         AND c.state = 'pending' AND c.approval = 'ask' AND c.expires_at > NOW() \
         AND r.id = c.run_id AND r.status = 'client_tool_pending' RETURNING c.id::text AS id"
            .to_string(),
        vec![
            id.to_string().into(),
            device_id.to_string().into(),
            owner(ctx)?.to_string().into(),
            if approve { "approved" } else { "denied" }.into(),
            preview.to_string().into(),
        ],
    )
    .await?
    .is_empty())
}

/// An image a result carried.
pub struct Image {
    pub bytes: Vec<u8>,
    pub media_type: String,
}

/// Record the device's answer. Accepted only for a `free` call still pending or
/// an `ask` call the person approved.
pub async fn finish(
    registry: &DbRegistry,
    ctx: &TenantContext,
    device_id: Uuid,
    id: Uuid,
    ok: bool,
    result: &Value,
    image: Option<Image>,
) -> Result<bool, DeviceError> {
    let (bytes, media_type) = match image {
        Some(i) => (Some(i.bytes), Some(i.media_type)),
        None => (None, None),
    };
    Ok(!query(
        registry,
        ctx,
        "UPDATE ai_client_calls c SET state = $4, result = $5::jsonb, image = $6, \
         image_type = $7, updated_at = NOW() FROM ai_runs r \
         WHERE c.id = $1::uuid AND c.device_id = $2::uuid AND c.owner_user_id = $3::uuid \
         AND ((c.approval = 'free' AND c.state = 'pending') OR c.state = 'approved') \
         AND r.id = c.run_id AND r.status = 'client_tool_pending' RETURNING c.id::text AS id"
            .to_string(),
        vec![
            id.to_string().into(),
            device_id.to_string().into(),
            owner(ctx)?.to_string().into(),
            if ok { "completed" } else { "failed" }.into(),
            result.to_string().into(),
            sea_orm::Value::Bytes(bytes.map(Box::new)),
            media_type.into(),
        ],
    )
    .await?
    .is_empty())
}

/// The run's newest screenshot and the tool call that produced it. Older ones
/// are not replayed to the model.
pub async fn latest_image(
    registry: &DbRegistry,
    ctx: &TenantContext,
    run_id: Uuid,
) -> Result<Option<(Uuid, Image)>, DeviceError> {
    let rows = query(
        registry,
        ctx,
        "SELECT tool_call_id::text AS tool_call_id, image, image_type FROM ai_client_calls \
         WHERE run_id = $1::uuid AND owner_user_id = $2::uuid AND image IS NOT NULL \
         ORDER BY created_at DESC, id DESC LIMIT 1"
            .to_string(),
        vec![run_id.to_string().into(), owner(ctx)?.to_string().into()],
    )
    .await?;
    rows.first()
        .map(|row| {
            Ok((
                uuid_col(row, "tool_call_id")?,
                Image {
                    bytes: col(row, "image")?,
                    media_type: col(row, "image_type")?,
                },
            ))
        })
        .transpose()
}

/// A parked run that must be resumed without the device: its call expired, its
/// device was revoked, or the answer was recorded and the resume was lost.
pub struct Stalled {
    pub call: ClientCall,
    pub owner_user_id: Uuid,
}

/// Expire overdue calls and return every parked run whose call is finished.
/// An approved call that expires has an unknown outcome, so it is recorded as
/// such and never reported as not done.
pub async fn sweep(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Vec<Stalled>, DeviceError> {
    query(
        registry,
        ctx,
        "UPDATE ai_client_calls c SET state = 'expired', updated_at = NOW(), \
         result = CASE WHEN c.state = 'approved' \
           THEN '{\"error\":\"outcome_unknown\",\"detail\":\"The action was approved but its \
result never arrived. Check what happened before trying it again.\"}'::jsonb \
           ELSE '{\"error\":\"no_response\",\"detail\":\"The computer did not respond, so nothing \
was done.\"}'::jsonb END \
         WHERE c.state IN ('pending', 'approved') AND (c.expires_at <= NOW() OR EXISTS \
           (SELECT 1 FROM ai_devices d WHERE d.id = c.device_id AND d.revoked_at IS NOT NULL))"
            .to_string(),
        vec![],
    )
    .await?;
    let rows = query(
        registry,
        ctx,
        format!(
            "SELECT {COLS}, c.owner_user_id::text AS owner_user_id \
             FROM ai_client_calls c JOIN ai_runs r ON r.id = c.run_id \
             WHERE r.status = 'client_tool_pending' \
             AND c.state IN ('completed', 'failed', 'denied', 'expired') \
             AND c.updated_at <= NOW() - INTERVAL '5 seconds' \
             AND NOT EXISTS (SELECT 1 FROM ai_client_calls o WHERE o.run_id = c.run_id \
                 AND o.state IN ('pending', 'approved')) \
             AND c.created_at = (SELECT MAX(created_at) FROM ai_client_calls m \
                 WHERE m.run_id = c.run_id) \
             LIMIT 20"
        ),
        vec![],
    )
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Stalled {
                call: from_row(row)?,
                owner_user_id: uuid_col(row, "owner_user_id")?,
            })
        })
        .collect()
}
