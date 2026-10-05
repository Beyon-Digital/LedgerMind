//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::rows::RowJson;
use crate::api::v2::wire::ApiErr;
use crate::api::v2::{specs, wire};
use crate::AppState;
use sea_orm::ConnectionTrait;

async fn c_commercial_account_role_map(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.account_role.map", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_accountrolespec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::map_account_role(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_beneficiary_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "commercial.beneficiary.register",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_beneficiaryspec(c)?;
                Ok(
                    crate::finance::commercial::master_data::service::register_beneficiary(
                        c.registry,
                        c.ctx,
                        c.key(),
                        spec_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_commercial_beneficiary_revise(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.beneficiary.revise", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_beneficiaryrevisionspec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::revise_beneficiary(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_catalog_upsert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.catalog.upsert", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_catalogitemspec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::upsert_catalog_item(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_contact_map(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.contact.map", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_contactmapspec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::map_contact(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_contacts_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.contacts.import", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_importspec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::import_contacts(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_cancel_replace(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "commercial.document.cancel_replace",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_cancelreplacespec(c)?;
                Ok(
                    crate::finance::commercial::documents::service::cancel_replace(
                        c.registry,
                        c.ctx,
                        c.key(),
                        spec_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_commercial_document_correct(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.document.correct", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_correctspec(c)?;
            Ok(
                crate::finance::commercial::documents::service::correct_document(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_discard(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.document.discard", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_discardspec(c)?;
            Ok(
                crate::finance::commercial::documents::service::discard_document(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_draft(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.document.draft", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_draftspec(c)?;
            Ok(
                crate::finance::commercial::documents::service::draft_document(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_fulfill(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.document.fulfill", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_fulfillspec(c)?;
            Ok(
                crate::finance::commercial::documents::service::fulfill_document(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_issue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.document.issue", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commercial_documents_issuespec(c)?;
            Ok(
                crate::finance::commercial::documents::service::issue_document(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.document.update", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_updatedraftspec(c)?;
            Ok(
                crate::finance::commercial::documents::service::update_document(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_void(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.document.void", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commercial_documents_voidspec(c)?;
            Ok(
                crate::finance::commercial::documents::service::void_document(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_document_series_upsert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "commercial.document_series.upsert",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_seriesupsertspec(c)?;
                Ok(
                    crate::finance::commercial::documents::service::upsert_series(
                        c.registry,
                        c.ctx,
                        c.key(),
                        spec_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_commercial_party_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.party.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_partycreatespec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::create_party(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_party_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.party.update", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_partyupdatespec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::update_party(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_commercial_terms_upsert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "commercial.terms.upsert", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_termsspec(c)?;
            Ok(
                crate::finance::commercial::master_data::service::upsert_terms(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn r_commercial_load_journal_mirror(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let journal_id_v = r.q_uuid_req("journal_id")?;
            let v = crate::finance::commercial::documents::posting::load_journal_mirror(
                tx,
                &journal_id_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_commercial_get_series(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let series_id_v = r.q_uuid_req("series_id")?;
            let v = crate::finance::commercial::documents::rows::get_series(
                tx,
                &r.ctx.entity_id(),
                &series_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_header(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let header_id_v = r.q_uuid_req("header_id")?;
            let v = crate::finance::commercial::documents::rows::get_header(
                tx,
                &r.ctx.entity_id(),
                &header_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_list_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let header_id_v = r.q_uuid_req("header_id")?;
            let v =
                crate::finance::commercial::documents::rows::list_lines(tx, &header_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_commercial_load_tax_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let code_v = r.q_string_req("code")?;
            let v = crate::finance::commercial::documents::tax::load_tax_code(tx, &code_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_by_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            let account_role_v: crate::finance::commercial::master_data::types::AccountRole =
                r.q_enum_req("account_role")?;
            let currency_v = r.q_string("currency")?;
            let v = crate::finance::commercial::master_data::account_roles::get_by_key(
                tx,
                book_id_v,
                account_role_v,
                currency_v.as_deref(),
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_by_label(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let party_id_v = r.q_uuid_req("party_id")?;
            let label_v = r.q_string_req("label")?;
            let v = crate::finance::commercial::master_data::beneficiaries::get_by_label(
                tx, party_id_v, &label_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_current_revision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let beneficiary_id_v = r.q_uuid_req("beneficiary_id")?;
            let v = crate::finance::commercial::master_data::beneficiaries::current_revision(
                tx,
                beneficiary_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let sku_v = r.q_string_req("sku")?;
            let v = crate::finance::commercial::master_data::catalog::get_item(
                tx,
                r.ctx.entity_id(),
                &sku_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_item_by_id(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let catalog_item_id_v = r.q_uuid_req("catalog_item_id")?;
            let v = crate::finance::commercial::master_data::catalog::get_item_by_id(
                tx,
                catalog_item_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_uom(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let uom_code_v = r.q_string_req("uom_code")?;
            let v = crate::finance::commercial::master_data::catalog::get_uom(
                tx,
                r.ctx.entity_id(),
                &uom_code_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_price(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let price_id_v = r.q_uuid_req("price_id")?;
            let v =
                crate::finance::commercial::master_data::catalog::get_price(tx, price_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commercial_get_by_external_ref(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let external_ref_v = r.q_string_req("external_ref")?;
            let v = crate::finance::commercial::master_data::parties::get_by_external_ref(
                tx,
                r.ctx.entity_id(),
                &external_ref_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// HC11-C — hand-written SPA-compatibility read (not generator output).
// Re-expresses the retired `GET /api/v1/contacts` over the surviving tables:
// canonical parties carrying a live CUSTOMER/VENDOR role (entity-scoped)
// UNION legacy `contacts` rows not yet claimed in `legacy_contact_map`.
// `party_id`/`row_version` ride along so the SPA can issue
// `commercial.party.update` commands; unmapped legacy rows carry NULL and
// stay read-only until `commercial.contacts.import` claims them.

/// Opaque `(kind, name, id)` keyset token — `~`/`%` are percent-escaped in
/// the name slot so the tuple always splits on exactly two separators.
/// Percent-escape every byte outside the RFC 3986 unreserved set so the
/// cursor is URL-safe verbatim (spaces, UTF-8, `~` and `%` all travel as
/// %XX); `~` remains the field separator.
fn contact_cursor_escape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn contact_cursor_unescape(s: &str) -> Result<String, ApiErr> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3).ok_or_else(|| {
                ApiErr::invalid_field("cursor", "malformed_cursor")
            })?;
            let b = u8::from_str_radix(hex, 16).map_err(|_| {
                ApiErr::invalid_field("cursor", "malformed_cursor")
            })?;
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ApiErr::invalid_field("cursor", "malformed_cursor"))
}

fn contact_cursor_parse(cursor: &str) -> Result<(String, String, String), ApiErr> {
    let mut parts = cursor.split('~');
    let (Some(kind), Some(name), Some(id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ApiErr::invalid_field("cursor", "malformed_cursor"));
    };
    if !matches!(kind, "CUSTOMER" | "VENDOR") {
        return Err(ApiErr::invalid_field("cursor", "malformed_cursor"));
    }
    Ok((
        kind.to_string(),
        contact_cursor_unescape(name)?,
        id.to_string(),
    ))
}

const LIST_CONTACTS_SQL: &str = r#"
SELECT kind, id::text AS id, name, email, phone, notes, is_active,
       party_id::text AS party_id, row_version::text AS row_version
FROM (
    SELECT r.role AS kind,
           p.party_id AS id,
           p.display_name AS name,
           e.channel_value AS email,
           ph.channel_value AS phone,
           p.notes AS notes,
           (p.status = 'ACTIVE') AS is_active,
           p.party_id AS party_id,
           p.row_version::text AS row_version
    FROM parties p
    JOIN party_roles r
      ON r.party_id = p.party_id
     AND r.entity_id = p.entity_id
     AND r.closed_at IS NULL
     AND r.role IN ('CUSTOMER', 'VENDOR')
    LEFT JOIN LATERAL (
        SELECT channel_value
        FROM party_contact_channels c
        WHERE c.party_id = p.party_id AND c.channel = 'EMAIL'
        ORDER BY c.is_primary DESC, c.created_at ASC, c.contact_channel_id ASC
        LIMIT 1
    ) e ON TRUE
    LEFT JOIN LATERAL (
        SELECT channel_value
        FROM party_contact_channels c
        WHERE c.party_id = p.party_id AND c.channel = 'PHONE'
        ORDER BY c.is_primary DESC, c.created_at ASC, c.contact_channel_id ASC
        LIMIT 1
    ) ph ON TRUE
    WHERE p.entity_id = $1::uuid
    UNION ALL
    SELECT c.kind, c.id, c.name, c.email, c.phone, c.notes, c.is_active,
           NULL::uuid AS party_id, NULL::text AS row_version
    FROM contacts c
    WHERE NOT EXISTS (
        SELECT 1 FROM legacy_contact_map m WHERE m.legacy_contact_id = c.id)
) t
WHERE ($2::varchar IS NULL OR kind = $2::varchar)
  AND ($3::varchar IS NULL
       OR (kind, name, id::text) > ($3::varchar, $4::varchar, $5::varchar))
ORDER BY kind ASC, name ASC, id ASC
LIMIT $6
"#;

async fn r_commercial_list_contacts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            if !r
                .ctx
                .has_capability(crate::finance::authorization::capability::PARTY_READ)
            {
                return Err(ApiErr::new(
                    "FORBIDDEN",
                    "capability:party:read",
                    "request the missing capability",
                ));
            }
            let kind = r.q_string("kind")?;
            if let Some(k) = &kind {
                if !matches!(k.as_str(), "CUSTOMER" | "VENDOR") {
                    return Err(ApiErr::invalid_field("kind", "unknown_kind"));
                }
            }
            let limit = r.limit(200)?;
            let after = r.cursor()?.map(|c| contact_cursor_parse(&c)).transpose()?;
            let (cursor_kind, cursor_name, cursor_id) = match &after {
                Some((k, n, i)) => (
                    Some(k.clone()),
                    Some(n.clone()),
                    Some(i.clone()),
                ),
                None => (None, None, None),
            };
            let rows = tx
                .query_all(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DbBackend::Postgres,
                    LIST_CONTACTS_SQL,
                    vec![
                        r.entity().to_string().into(),
                        kind.clone().into(),
                        cursor_kind.into(),
                        cursor_name.into(),
                        cursor_id.into(),
                        (limit + 1).into(),
                    ],
                ))
                .await
                .map_err(|e| {
                    ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                })?;
            let has_more = rows.len() as i64 > limit;
            let mut items: Vec<Value> = Vec::with_capacity(rows.len());
            for row in rows.iter().take(limit as usize) {
                let kind_v: String = row.try_get("", "kind").map_err(|e| {
                    ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                })?;
                let id_v: String = row.try_get("", "id").map_err(|e| {
                    ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                })?;
                let name_v: String = row.try_get("", "name").map_err(|e| {
                    ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                })?;
                let rv: Option<String> = row.try_get("", "row_version").map_err(|e| {
                    ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                })?;
                items.push(serde_json::json!({
                    "id": id_v,
                    "kind": kind_v,
                    "name": name_v,
                    "email": row.try_get::<Option<String>>("", "email").map_err(|e| {
                        ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                    })?,
                    "phone": row.try_get::<Option<String>>("", "phone").map_err(|e| {
                        ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                    })?,
                    "notes": row.try_get::<Option<String>>("", "notes").map_err(|e| {
                        ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                    })?,
                    "is_active": row.try_get::<bool>("", "is_active").map_err(|e| {
                        ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                    })?,
                    "party_id": row.try_get::<Option<String>>("", "party_id").map_err(|e| {
                        ApiErr::from(crate::errors::PersistenceError::Storage(e.to_string()))
                    })?,
                    "row_version": rv.and_then(|s| s.parse::<i64>().ok()),
                }));
            }
            let next = if has_more {
                items.last().map(|last| {
                    format!(
                        "{}~{}~{}",
                        last["kind"].as_str().unwrap_or_default(),
                        contact_cursor_escape(last["name"].as_str().unwrap_or_default()),
                        last["id"].as_str().unwrap_or_default()
                    )
                })
            } else {
                None
            };
            Ok(wire::paged(items, next))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/commercial/list_contacts",
            get(r_commercial_list_contacts),
        )
        .route(
            "/api/v2/finance/commands/commercial.account_role.map",
            post(c_commercial_account_role_map),
        )
        .route(
            "/api/v2/finance/commands/commercial.beneficiary.register",
            post(c_commercial_beneficiary_register),
        )
        .route(
            "/api/v2/finance/commands/commercial.beneficiary.revise",
            post(c_commercial_beneficiary_revise),
        )
        .route(
            "/api/v2/finance/commands/commercial.catalog.upsert",
            post(c_commercial_catalog_upsert),
        )
        .route(
            "/api/v2/finance/commands/commercial.contact.map",
            post(c_commercial_contact_map),
        )
        .route(
            "/api/v2/finance/commands/commercial.contacts.import",
            post(c_commercial_contacts_import),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.cancel_replace",
            post(c_commercial_document_cancel_replace),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.correct",
            post(c_commercial_document_correct),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.discard",
            post(c_commercial_document_discard),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.draft",
            post(c_commercial_document_draft),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.fulfill",
            post(c_commercial_document_fulfill),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.issue",
            post(c_commercial_document_issue),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.update",
            post(c_commercial_document_update),
        )
        .route(
            "/api/v2/finance/commands/commercial.document.void",
            post(c_commercial_document_void),
        )
        .route(
            "/api/v2/finance/commands/commercial.document_series.upsert",
            post(c_commercial_document_series_upsert),
        )
        .route(
            "/api/v2/finance/commands/commercial.party.create",
            post(c_commercial_party_create),
        )
        .route(
            "/api/v2/finance/commands/commercial.party.update",
            post(c_commercial_party_update),
        )
        .route(
            "/api/v2/finance/commands/commercial.terms.upsert",
            post(c_commercial_terms_upsert),
        )
        .route(
            "/api/v2/finance/reads/commercial/load_journal_mirror",
            get(r_commercial_load_journal_mirror),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_series",
            get(r_commercial_get_series),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_header",
            get(r_commercial_get_header),
        )
        .route(
            "/api/v2/finance/reads/commercial/list_lines",
            get(r_commercial_list_lines),
        )
        .route(
            "/api/v2/finance/reads/commercial/load_tax_code",
            get(r_commercial_load_tax_code),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_by_key",
            get(r_commercial_get_by_key),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_by_label",
            get(r_commercial_get_by_label),
        )
        .route(
            "/api/v2/finance/reads/commercial/current_revision",
            get(r_commercial_current_revision),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_item",
            get(r_commercial_get_item),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_item_by_id",
            get(r_commercial_get_item_by_id),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_uom",
            get(r_commercial_get_uom),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_price",
            get(r_commercial_get_price),
        )
        .route(
            "/api/v2/finance/reads/commercial/get_by_external_ref",
            get(r_commercial_get_by_external_ref),
        )
}
