//! Links to one document or statement (requirements 14.1 to 14.6).
//!
//! `token = base64url(tenant || link || HMAC-SHA256(secret, tenant || link))`.
//! The tenant routes the request without a global table, a forged token is
//! refused before the database is asked, and the token can be made again from
//! the link's id, so a working link is never written down: not in the row (its
//! hash is), not in a receipt, not in a stored email.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hmac::{Hmac, Mac};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use sha2::Sha256;
use uuid::Uuid;

use super::{changed, envelope, id, load, presentation, require, row, rows, stmt, text};
use crate::admin::providers::validate_endpoint;
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::media::backend::sha256_hex;

pub const OP_CREATE: &str = "commercial.document_link.create";
pub const OP_REVOKE: &str = "commercial.document_link.revoke";
const KIND: &str = "document_link";
const EFFECT: &str = "DOCUMENT_LINK";

/// Signs links. At least 32 characters, the same on the API and the worker.
pub const SECRET_ENV: &str = "DOCUMENT_LINK_SECRET";
/// Where customers open links: the web app's own address.
pub const ORIGIN_ENV: &str = "PUBLIC_APP_URL";

pub const DEFAULT_DAYS: i64 = 90;
pub const MAX_DAYS: i64 = 365;
const TOKEN_BYTES: usize = 64;
const DOMAIN: &[u8] = b"document-link/v1";

/// How this deployment makes links.
#[derive(Clone)]
pub struct Signer {
    secret: Vec<u8>,
    origin: String,
}

impl Signer {
    pub fn new(secret: &str, origin: &str) -> Result<Self, &'static str> {
        if secret.trim().len() < 32 {
            return Err("document_links_not_configured");
        }
        let origin = validate_endpoint(origin).map_err(|_| "public_url_not_configured")?;
        Ok(Self {
            secret: secret.trim().as_bytes().to_vec(),
            origin: origin.trim_end_matches('/').to_string(),
        })
    }

    pub fn from_env() -> Result<Self, &'static str> {
        let env = |name| std::env::var(name).unwrap_or_default();
        Self::new(&env(SECRET_ENV), &env(ORIGIN_ENV))
    }

    /// [`Signer::from_env`] as a refusal a command can return.
    pub fn required() -> Result<Self, CommandError> {
        Self::from_env().map_err(CommandError::feature_unavailable)
    }

    fn mac(&self, body: &[u8]) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.secret).expect("any key length");
        mac.update(DOMAIN);
        mac.update(body);
        mac
    }

    pub fn token(&self, tenant_id: &Uuid, link_id: &Uuid) -> String {
        let mut raw = Vec::with_capacity(TOKEN_BYTES);
        raw.extend(tenant_id.as_bytes());
        raw.extend(link_id.as_bytes());
        raw.extend(self.mac(&raw).finalize().into_bytes());
        URL_SAFE_NO_PAD.encode(raw)
    }

    /// The tenant and link a token was made for; `None` for anything else.
    pub fn open(&self, token: &str) -> Option<(Uuid, Uuid)> {
        let raw = URL_SAFE_NO_PAD.decode(token).ok()?;
        if raw.len() != TOKEN_BYTES {
            return None;
        }
        self.mac(&raw[..32]).verify_slice(&raw[32..]).ok()?;
        Some((
            Uuid::from_slice(&raw[..16]).ok()?,
            Uuid::from_slice(&raw[16..32]).ok()?,
        ))
    }

    pub fn url(&self, tenant_id: &Uuid, link_id: &Uuid) -> String {
        format!("{}/d/{}", self.origin, self.token(tenant_id, link_id))
    }
}

/// What a link opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Document(Uuid),
    Statement(Uuid),
}

/// Add a link for `target` in the caller's transaction.
pub async fn insert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    signer: &Signer,
    target: Target,
    days: i64,
) -> Result<Uuid, CommandError> {
    let entity_id = inv.envelope.entity_id;
    let (header, statement, party) = match target {
        Target::Document(header) => {
            let found = presentation::require_issued(tx, &entity_id, &header).await?;
            if found["status"] != json!("ISSUED") {
                return Err(CommandError::forbidden("document_void"));
            }
            presentation::ensure(tx, &entity_id, &header, &inv.command_id).await?;
            (Some(header), None, found["party_id"].clone())
        }
        Target::Statement(statement) => {
            let found = load::statement_payload(tx, &entity_id, &statement).await?;
            (None, Some(statement), found["party_id"].clone())
        }
    };
    let party = party
        .as_str()
        .ok_or_else(|| CommandError::forbidden("recipient_missing"))?;
    let link_id = Uuid::new_v4();
    let token = signer.token(&inv.context.tenant_id(), &link_id);
    tx.execute(stmt(
        "INSERT INTO document_links (link_id, entity_id, party_id, header_id, statement_id, \
         token_sha256, expires_at, created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, \
                 NOW() + make_interval(days => $7), $8::uuid, $9, $10::uuid)",
        vec![
            id(&link_id),
            id(&entity_id),
            party.into(),
            header.map(|h| h.to_string()).into(),
            statement.map(|s| s.to_string()).into(),
            sha256_hex(token.as_bytes()).into(),
            (days as i32).into(),
            id(&inv.command_id),
            inv.context.principal().kind_str().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await?;
    Ok(link_id)
}

/// `commercial.document_link.create`. The receipt names the link, never its
/// address; `commercial/list_document_links` returns that.
pub async fn create(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    target: Target,
    days: i64,
) -> Result<Execution, CommandError> {
    require(ctx, cap::INVOICE_ISSUE)?;
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(CommandError::forbidden("link_days_out_of_range"));
    }
    let signer = Signer::required()?;
    let (key, value) = match target {
        Target::Document(header) => ("header_id", header),
        Target::Statement(statement) => ("statement_id", statement),
    };
    let payload = json!({ key: value.to_string(), "expires_in_days": days });
    let env = envelope(ctx, OP_CREATE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let link_id = insert(tx, &inv, &signer, target, days).await?;
            let (ids, effects) = changed(KIND, EFFECT, link_id);
            Ok(uow::succeeded(
                json!({ "link_id": link_id.to_string() }),
                ids,
                effects,
            ))
        })
    })
    .await
}

/// `commercial.document_link.revoke`. Revoking twice is the same as once.
pub async fn revoke(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    link_id: Uuid,
) -> Result<Execution, CommandError> {
    require(ctx, cap::INVOICE_ISSUE)?;
    let env = envelope(
        ctx,
        OP_REVOKE,
        idempotency_key,
        json!({ "link_id": link_id.to_string() }),
        Some((KIND, link_id.to_string())),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let found = row(
                tx,
                "SELECT revoked_at FROM document_links \
                 WHERE entity_id = $1::uuid AND link_id = $2::uuid FOR UPDATE",
                vec![id(&entity_id), id(&link_id)],
            )
            .await?
            .ok_or_else(|| CommandError::not_found(KIND, link_id))?;
            if found["revoked_at"].is_null() {
                tx.execute(stmt(
                    "UPDATE document_links SET revoked_at = NOW(), revoked_command_id = $2::uuid \
                     WHERE link_id = $1::uuid",
                    vec![id(&link_id), id(&inv.command_id)],
                ))
                .await?;
            }
            let (ids, effects) = changed(KIND, EFFECT, link_id);
            Ok(uow::succeeded(
                json!({ "link_id": link_id.to_string() }),
                ids,
                effects,
            ))
        })
    })
    .await
}

/// A target's links for staff, newest first, with the address of each one that
/// still opens and how often it was opened.
pub async fn list(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    target: Target,
) -> Result<Vec<Value>, DbErr> {
    let (column, value) = match target {
        Target::Document(header) => ("header_id", header),
        Target::Statement(statement) => ("statement_id", statement),
    };
    let mut found = rows(
        tx,
        &format!(
            "SELECT l.link_id, l.created_at, l.created_by_kind, l.created_by_id, l.expires_at, \
                    l.revoked_at, CASE WHEN l.revoked_at IS NOT NULL THEN 'REVOKED' \
                    WHEN l.expires_at <= NOW() THEN 'EXPIRED' ELSE 'LIVE' END AS state, \
                    (SELECT COUNT(*) FROM document_link_views v WHERE v.link_id = l.link_id) \
                        AS views, \
                    (SELECT MAX(v.viewed_at) FROM document_link_views v \
                      WHERE v.link_id = l.link_id) AS last_viewed_at \
             FROM document_links l WHERE l.entity_id = $1::uuid AND l.{column} = $2::uuid \
             ORDER BY l.created_at DESC, l.link_id LIMIT 200"
        ),
        vec![id(&ctx.entity_id()), id(&value)],
    )
    .await?;
    let signer = Signer::from_env().ok();
    for link in &mut found {
        let link_id = text(link, "link_id").and_then(|l| Uuid::parse_str(l).ok());
        let live = link["state"] == json!("LIVE");
        link["url"] = json!(match (&signer, link_id) {
            (Some(signer), Some(link_id)) if live => Some(signer.url(&ctx.tenant_id(), &link_id)),
            _ => None,
        });
    }
    Ok(found)
}

/// The live link behind an opened token: not revoked, not expired, its hash as
/// stored, and its document not void.
pub async fn live(
    tx: &DatabaseTransaction,
    link_id: &Uuid,
    token: &str,
) -> Result<Option<Value>, DbErr> {
    row(
        tx,
        "SELECT l.link_id, l.entity_id, l.party_id, l.header_id, l.statement_id, l.expires_at \
         FROM document_links l LEFT JOIN commercial_headers_v2 h ON h.header_id = l.header_id \
         WHERE l.link_id = $1::uuid AND l.token_sha256 = $2 AND l.revoked_at IS NULL \
           AND l.expires_at > NOW() AND (l.header_id IS NULL OR h.status = 'ISSUED')",
        vec![id(link_id), sha256_hex(token.as_bytes()).into()],
    )
    .await
}

/// Record that a link was opened, once a minute at most for each kind.
pub async fn record_view(
    tx: &DatabaseTransaction,
    link: &Value,
    kind: &'static str,
) -> Result<(), DbErr> {
    tx.execute(stmt(
        "INSERT INTO document_link_views (link_id, entity_id, kind) \
         SELECT $1::uuid, $2::uuid, $3 WHERE NOT EXISTS (SELECT 1 FROM document_link_views \
         WHERE link_id = $1::uuid AND kind = $3 AND viewed_at > NOW() - INTERVAL '1 minute')",
        vec![
            text(link, "link_id").unwrap_or_default().into(),
            text(link, "entity_id").unwrap_or_default().into(),
            kind.into(),
        ],
    ))
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn signer(seed: u128) -> Signer {
        Signer::new(&format!("{seed:032x}"), "https://books.example/").unwrap()
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

        /// Property 27: tokens. Validates: Requirements 14.1, 14.3.
        #[test]
        fn property_27_a_token_opens_only_what_it_was_made_for(
            tenant in any::<u128>(), link in any::<u128>(), seed in any::<u128>(),
            at in 0usize..TOKEN_BYTES, flip in 1u8..=255, cut in 0usize..86,
        ) {
            let (tenant, link) = (Uuid::from_u128(tenant), Uuid::from_u128(link));
            let ours = signer(seed);
            let token = ours.token(&tenant, &link);
            prop_assert_eq!(ours.open(&token), Some((tenant, link)));
            prop_assert_eq!(&token, &ours.token(&tenant, &link));
            prop_assert_eq!(signer(seed.wrapping_add(1)).open(&token), None);
            let mut raw = URL_SAFE_NO_PAD.decode(&token).unwrap();
            raw[at] ^= flip;
            prop_assert_eq!(ours.open(&URL_SAFE_NO_PAD.encode(raw)), None);
            prop_assert_eq!(ours.open(&token[..cut]), None);
            prop_assert_eq!(ours.open(&format!("{token}A")), None);
        }
    }

    #[test]
    fn links_need_a_real_secret_and_a_safe_address() {
        let long = "x".repeat(32);
        assert_eq!(
            Signer::new("short", "https://a.example").err(),
            Some("document_links_not_configured")
        );
        for origin in ["", "http://a.example", "ftp://a.example"] {
            assert_eq!(
                Signer::new(&long, origin).err(),
                Some("public_url_not_configured")
            );
        }
        let url = signer(7).url(&Uuid::nil(), &Uuid::nil());
        assert!(url.starts_with("https://books.example/d/"));
        assert_eq!(url.len(), "https://books.example/d/".len() + 86);
    }
}
