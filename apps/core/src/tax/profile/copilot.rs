//! Read-only Copilot access to the same entity profile and draft calculator
//! served by v2. No tax configuration or financial mutation tool is added.

use sea_orm::ConnectionTrait;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::TenantContext;
use crate::copilot::conversations::types::ToolEffect;
use crate::copilot::tools::{ToolError, ToolSpec};
use crate::db::{self, DbRegistry};
use crate::finance::authorization::{open_routing_target, verify_execution_binding};
use crate::finance::commands::CommandError;

use super::types::{invalid, EntityKind};
use super::{catalog, service};

pub const TOOLS: &[&str] = &[
    "get_tax_profile",
    "list_profile_tax_engines",
    "preview_profile_tax",
];

pub fn is_tool(name: &str) -> bool {
    TOOLS.contains(&name)
}

fn spec(
    name: &'static str,
    description: &'static str,
    properties: Value,
    required: &[&str],
) -> ToolSpec {
    ToolSpec {
        name,
        description,
        required_scope: "tax:read",
        effect: ToolEffect::ReadOnly,
        parameters: json!({
            "type":"object", "properties":properties,
            "required":required, "additionalProperties":false,
        }),
    }
}

pub fn specs() -> Vec<ToolSpec> {
    vec![
        spec(
            "get_tax_profile",
            "Read this before helping with taxes: the entity's saved country, taxpayer kind, selected period, pinned plugin rules and draft/review state. Access roles are separate. No saved profile means setup is needed; never infer income-tax or filing support.",
            json!({"version":{"type":"integer", "minimum":1, "description":"Optional historical profile revision"}}),
            &[],
        ),
        spec(
            "list_profile_tax_engines",
            "List compatible tax rule templates for an explicit country, taxpayer kind and date. Explain UNSUPPORTED and REVIEW_REQUIRED states; availability is not a legal eligibility decision.",
            json!({
                "country":{"type":"string", "description":"Two-letter country code"},
                "entity_kind":{"type":"string", "enum":["PERSONAL","SOLE_PROPRIETOR","COMPANY","PARTNERSHIP","NONPROFIT"]},
                "as_of":{"type":"string", "description":"YYYY-MM-DD"},
            }),
            &["country", "entity_kind", "as_of"],
        ),
        spec(
            "preview_profile_tax",
            "Compute an exact draft from a saved profile revision and code. Read get_tax_profile first and cite its revision/digest. The result requires review; it neither posts a journal nor files a return. Ask the user or their accountant to choose an applicable code when facts are incomplete.",
            json!({
                "profile_version":{"type":"integer", "minimum":1},
                "code":{"type":"string"},
                "amount":{"type":"string", "description":"Exact decimal string"},
                "document_date":{"type":"string", "description":"YYYY-MM-DD"},
                "mode":{"type":"string", "enum":["EXCLUSIVE","INCLUSIVE"]},
            }),
            &["profile_version", "code", "amount", "document_date"],
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileArgs {
    version: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogArgs {
    country: String,
    entity_kind: EntityKind,
    as_of: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewArgs {
    profile_version: i32,
    code: String,
    amount: String,
    document_date: String,
    mode: Option<String>,
}

fn decode<T: DeserializeOwned>(args: Value) -> Result<T, CommandError> {
    serde_json::from_value(args).map_err(|_| invalid("arguments", "invalid tax profile tool input"))
}

pub async fn invoke(
    registry: &DbRegistry,
    ctx: &TenantContext,
    name: &str,
    args: &Value,
) -> Result<Value, ToolError> {
    if !is_tool(name) {
        return Err(ToolError::Unknown(name.into()));
    }
    let fctx = crate::copilot::capabilities::canonical_ctx(registry, ctx)
        .await
        .ok_or_else(|| ToolError::Service("canonical tax profile context is unavailable".into()))?;
    service::require_read(&fctx).map_err(|e| ToolError::Service(e.to_string()))?;
    let target = open_routing_target(registry, fctx.route())
        .await
        .map_err(|e| ToolError::Service(e.to_string()))?;
    let name = name.to_string();
    let args = args.clone();
    let result: Result<Value, CommandError> = db::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY").await?;
            verify_execution_binding(tx, &fctx).await?;
            match name.as_str() {
                "get_tax_profile" => {
                    let req: ProfileArgs = decode(args)?;
                    let profile = service::get_profile(tx, &fctx, req.version).await?;
                    let citation = profile.as_ref().map(|p| format!("tax-profile:{}@{}", p.entity_id, p.version));
                    Ok(json!({
                        "profile":profile, "citation":citation,
                        "income_tax_available":false, "filing_available":false,
                    }))
                }
                "list_profile_tax_engines" => {
                    let req: CatalogArgs = decode(args)?;
                    serde_json::to_value(catalog::catalog(&req.country, req.entity_kind, &req.as_of)?)
                        .map_err(|_| CommandError::dependency("tax_catalog_serialization"))
                }
                "preview_profile_tax" => {
                    let req: PreviewArgs = decode(args)?;
                    let preview = service::preview(tx, &fctx, req.profile_version, &req.code, &req.amount, &req.document_date, req.mode.as_deref()).await?;
                    Ok(json!({
                        "citation":format!("tax-profile:{}@{}", preview.entity_id, preview.profile_version),
                        "preview":preview,
                    }))
                }
                _ => Err(invalid("tool", "unknown tax tool")),
            }
        })
    }).await;
    result.map_err(|e| ToolError::Service(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_tools_are_read_only_and_reject_injected_scope_or_actions() {
        for spec in specs() {
            assert_eq!(spec.effect, ToolEffect::ReadOnly);
            assert_eq!(spec.required_scope, "tax:read");
            assert_eq!(spec.parameters["additionalProperties"], false);
        }
        assert!(decode::<ProfileArgs>(json!({"tenant_id":"other"})).is_err());
        assert!(decode::<PreviewArgs>(json!({
            "profile_version":1,"code":"EXAMPLE","amount":"100","document_date":"2026-01-01","post":true
        })).is_err());
        assert!(!is_tool("save_tax_profile"));
    }
}
