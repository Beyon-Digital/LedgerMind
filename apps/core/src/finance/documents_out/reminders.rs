//! Payment reminders. One invoice, one email, one notice: the manual command
//! and the schedule (`dunning`) both queue through [`queue`].

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use uuid::Uuid;

use super::message::{Owed, Tone};
use super::outbound::Content;
use super::{changed, envelope, id, require, row, rows, stmt, table_exists, text};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::integrations::document_delivery::intents;
use crate::finance::integrations::document_delivery::types::{DeliveryChannel, DispatchSpec};
use crate::finance::reporting::coming_up;
use crate::render::format_money_printed;

pub const OP_SEND: &str = "receivables.reminder.send";

/// An invoice that is still owed.
#[derive(Debug, Clone)]
pub struct Item {
    pub open_item_id: Uuid,
    pub header_id: Uuid,
    pub party_id: Uuid,
    pub open_amount: Decimal,
    pub currency: String,
    pub due_date: NaiveDate,
    pub open: bool,
    pub disputed: bool,
    pub promised_date: Option<NaiveDate>,
}

/// What a notice is about beside the item.
#[derive(Debug, Clone, Copy)]
pub struct Step {
    /// `(days from the due date, policy revision)`; `None` for a manual one.
    pub scheduled: Option<(i32, i32)>,
    pub tone: Tone,
}

const COLUMNS: &str = "open_item_id, origin_header_id AS header_id, party_id, \
     open_amount::text AS open_amount, currency, due_date, lifecycle = 'OPEN' AS open, \
     dispute_state = 'DISPUTED' AS disputed, promised_date";

fn item_of(found: &Value) -> Option<Item> {
    let uuid = |key| text(found, key).and_then(|v| Uuid::parse_str(v).ok());
    let date = |key| text(found, key).and_then(|v| v.parse().ok());
    Some(Item {
        open_item_id: uuid("open_item_id")?,
        header_id: uuid("header_id")?,
        party_id: uuid("party_id")?,
        open_amount: text(found, "open_amount")?.parse().ok()?,
        currency: text(found, "currency")?.to_string(),
        due_date: date("due_date")?,
        open: found["open"] == json!(true),
        disputed: found["disputed"] == json!(true),
        promised_date: date("promised_date"),
    })
}

pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
) -> Result<Option<Item>, DbErr> {
    let found = row(
        tx,
        &format!(
            "SELECT {COLUMNS} FROM ar_open_items \
             WHERE entity_id = $1::uuid AND open_item_id = $2::uuid"
        ),
        vec![id(entity_id), id(open_item_id)],
    )
    .await?;
    Ok(found.as_ref().and_then(item_of))
}

/// [`read`] with the item's document locked first and then the item, the order
/// every command that touches both takes them in, so a reminder cannot deadlock
/// with a void.
pub async fn lock(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    open_item_id: &Uuid,
) -> Result<Item, CommandError> {
    let missing = || CommandError::not_found("ar_open_item", open_item_id);
    let item = read(tx, entity_id, open_item_id)
        .await?
        .ok_or_else(missing)?;
    doc_rows::get_header_for_update(tx, entity_id, &item.header_id)
        .await?
        .ok_or_else(missing)?;
    tx.execute(stmt(
        "SELECT 1 FROM ar_open_items WHERE open_item_id = $1::uuid FOR SHARE",
        vec![id(open_item_id)],
    ))
    .await?;
    read(tx, entity_id, open_item_id).await?.ok_or_else(missing)
}

/// Queue one reminder and write its notice, in the caller's transaction.
pub async fn queue(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    item: &Item,
    step: Step,
    today: NaiveDate,
    recipient: Option<Uuid>,
) -> Result<Uuid, CommandError> {
    let purpose = match step.scheduled {
        Some((offset, _)) => format!("RMD-D{offset}"),
        None => format!("RMD-M-{}", today.format("%Y%m%d")),
    };
    let content = Content::Reminder {
        owed: Owed {
            amount: format_money_printed(&item.open_amount, &item.currency),
            due_date: item.due_date.to_string(),
            tone: step.tone,
        },
        today: today.to_string(),
    };
    let spec = DispatchSpec {
        header_id: item.header_id,
        channel: DeliveryChannel::Email,
        recipient_channel_id: recipient,
        locale: None,
        purpose: Some(purpose),
    };
    let sent = intents::dispatch(tx, &inv.context, inv, &spec, &content).await?;
    notice(tx, inv, item, step, today, Ok(sent.intent_id)).await?;
    Ok(sent.intent_id)
}

/// Record that a reminder was queued, or passed over and why.
pub async fn notice(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    item: &Item,
    step: Step,
    today: NaiveDate,
    outcome: Result<Uuid, &str>,
) -> Result<(), DbErr> {
    let (offset, revision) = step.scheduled.unzip();
    let status = if outcome.is_ok() { "QUEUED" } else { "SKIPPED" };
    tx.execute(stmt(
        "INSERT INTO dunning_notices (notice_id, entity_id, open_item_id, header_id, party_id, \
         offset_days, policy_revision, run_date, status, skip_reason, tone, open_amount, \
         currency, due_date, intent_id, created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, $8::date, $9, $10, \
                 $11, $12::numeric, $13, $14::date, $15::uuid, $16::uuid, $17, $18::uuid)",
        vec![
            id(&Uuid::new_v4()),
            id(&inv.envelope.entity_id),
            id(&item.open_item_id),
            id(&item.header_id),
            id(&item.party_id),
            offset.into(),
            revision.into(),
            today.to_string().into(),
            status.into(),
            outcome
                .err()
                .map(|reason| reason.chars().take(255).collect::<String>())
                .into(),
            step.tone.as_str().into(),
            item.open_amount.to_string().into(),
            item.currency.clone().into(),
            item.due_date.to_string().into(),
            outcome.ok().map(|intent| intent.to_string()).into(),
            id(&inv.command_id),
            inv.context.principal().kind_str().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// `receivables.reminder.send` — remind a customer about one invoice now. A
/// second one the same day, in the business's own time zone, is the first one.
pub async fn send(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    open_item_id: Uuid,
    recipient: Option<Uuid>,
) -> Result<Execution, CommandError> {
    require(ctx, cap::INVOICE_ISSUE)?;
    let payload = json!({
        "open_item_id": open_item_id.to_string(),
        "recipient_channel_id": recipient.map(|r| r.to_string()),
    });
    let target = Some(("ar_open_item", open_item_id.to_string()));
    let env = envelope(ctx, OP_SEND, idempotency_key, payload, target);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let item = lock(tx, &entity_id, &open_item_id).await?;
            let today = coming_up::clock(tx, &inv.context).await?.today;
            let earlier = row(
                tx,
                "SELECT intent_id FROM dunning_notices WHERE open_item_id = $1::uuid \
                 AND offset_days IS NULL AND run_date = $2::date",
                vec![id(&open_item_id), today.to_string().into()],
            )
            .await?;
            let (ids, effects) = changed("ar_open_item", "PAYMENT_REMINDER", open_item_id);
            if let Some(earlier) = earlier {
                let result = json!({ "intent_id": earlier["intent_id"], "deduplicated": true });
                return Ok(uow::succeeded(result, ids, effects));
            }
            if !item.open || item.open_amount <= Decimal::ZERO {
                return Err(CommandError::forbidden("nothing_is_owed"));
            }
            if item.disputed {
                return Err(CommandError::forbidden("invoice_disputed"));
            }
            let step = Step {
                scheduled: None,
                tone: Tone::Friendly,
            };
            let intent = queue(tx, &inv, &item, step, today, recipient).await?;
            Ok(uow::succeeded(
                json!({ "intent_id": intent.to_string(), "deduplicated": false }),
                ids,
                effects,
            ))
        })
    })
    .await
}

/// Why a queued reminder must not go out any more, if it must not. `None` also
/// for an intent that is not a reminder.
pub async fn no_longer_due(
    tx: &DatabaseTransaction,
    intent_id: &Uuid,
) -> Result<Option<&'static str>, DbErr> {
    if !table_exists(tx, "dunning_notices").await? {
        return Ok(None);
    }
    let item = row(
        tx,
        &format!(
            "SELECT {COLUMNS} FROM ar_open_items WHERE open_item_id = \
             (SELECT open_item_id FROM dunning_notices WHERE intent_id = $1::uuid)"
        ),
        vec![id(intent_id)],
    )
    .await?;
    Ok(item.as_ref().and_then(item_of).and_then(|item| {
        if !item.open || item.open_amount <= Decimal::ZERO {
            Some("invoice_paid")
        } else if item.disputed {
            Some("invoice_disputed")
        } else {
            None
        }
    }))
}

/// The notices of an invoice or a customer, newest first (requirement 4.7).
pub async fn notices(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: Option<Uuid>,
    party_id: Option<Uuid>,
) -> Result<Vec<Value>, DbErr> {
    rows(
        tx,
        "SELECT n.notice_id, n.open_item_id, n.header_id, h.document_number, n.party_id, \
                n.offset_days, n.run_date, n.status, n.skip_reason, n.tone, \
                n.open_amount::text AS open_amount, n.currency, n.due_date, n.intent_id, \
                n.created_by_kind, n.created_by_id, n.created_at, i.recipient_address, \
                i.status AS delivery_status, \
                CASE WHEN i.status IN ('DEAD', 'CANCELLED') THEN i.last_error_reason END \
                    AS delivery_reason, i.delivered_at \
         FROM dunning_notices n JOIN commercial_headers_v2 h USING (header_id) \
         LEFT JOIN delivery_intents i USING (intent_id) \
         WHERE n.entity_id = $1::uuid AND ($2::uuid IS NULL OR n.header_id = $2::uuid) \
           AND ($3::uuid IS NULL OR n.party_id IN (SELECT party_family($3::uuid))) \
         ORDER BY n.created_at DESC, n.notice_id LIMIT 200",
        vec![
            id(entity_id),
            header_id.map(|h| h.to_string()).into(),
            party_id.map(|p| p.to_string()).into(),
        ],
    )
    .await
}
