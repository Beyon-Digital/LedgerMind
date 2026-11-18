//! The workspace profile a run's system prompt carries (Phase 2d, requirement
//! 3.1). Fail-soft: each field is read on its own with a short timeout, a
//! missing or unreadable field renders as "not available", and scope-gated
//! fields (tax registrations) appear only when the run's context holds the
//! scope the REST perimeter requires. All reads stay in the run owner's tenant.

use std::time::Duration;

use sea_orm::{ConnectionTrait, DbBackend, Statement};

use crate::auth::TenantContext;
use crate::copilot::capabilities::canonical_ctx;
use crate::copilot::conversations::prompt::data_block;
use crate::db::{self, DbRegistry};
use crate::finance::copilot::grounding::resolver::read_tx;
use crate::finance::copilot::presets;
use crate::finance::workflow::policy;

const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// Byte cap for the rendered profile block.
pub const PROFILE_MAX_BYTES: usize = 4 * 1024;
const NOT_AVAILABLE: &str = "not available";
const MAX_REGISTRATIONS: usize = 8;

/// One run's view of its workspace. Every field is optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileBlock {
    pub workspace_name: Option<String>,
    pub country: Option<String>,
    pub base_currency: Option<String>,
    pub fiscal_year_start_month: Option<i32>,
    pub business_type: Option<String>,
    pub entity_name: Option<String>,
    pub functional_currency: Option<String>,
    pub timezone: Option<String>,
    /// `None` = not readable or not permitted; `Some(empty)` = none registered.
    pub tax_registrations: Option<Vec<String>>,
    pub autonomy: Option<String>,
}

fn field(v: &Option<String>) -> &str {
    v.as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(NOT_AVAILABLE)
}

impl ProfileBlock {
    /// The rendered `workspace_profile` data block.
    pub fn render(&self) -> String {
        let fy = self
            .fiscal_year_start_month
            .map(|m| m.to_string())
            .unwrap_or_else(|| NOT_AVAILABLE.to_string());
        let regs = match &self.tax_registrations {
            None => NOT_AVAILABLE.to_string(),
            Some(r) if r.is_empty() => "none".to_string(),
            Some(r) => r.join("; "),
        };
        let body = format!(
            "workspace: {}\ncountry: {}\nbase currency: {}\nfiscal year starts in month: {}\n\
             business type: {}\nlegal entity: {}\nfunctional currency: {}\ntimezone: {}\n\
             tax registrations: {}\nAI autonomy: {}",
            field(&self.workspace_name),
            field(&self.country),
            field(&self.base_currency),
            fy,
            field(&self.business_type),
            field(&self.entity_name),
            field(&self.functional_currency),
            field(&self.timezone),
            regs,
            field(&self.autonomy),
        );
        data_block("workspace_profile", &[], &body, PROFILE_MAX_BYTES)
    }
}

async fn timed<T>(f: impl std::future::Future<Output = Option<T>>) -> Option<T> {
    tokio::time::timeout(READ_TIMEOUT, f).await.ok().flatten()
}

/// Read the profile for the run owner's workspace. Never fails; unreadable
/// fields are `None`.
pub async fn business_profile(registry: &DbRegistry, ctx: &TenantContext) -> ProfileBlock {
    let workspace_name = timed(async {
        let row = registry
            .catalog
            .query_one(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT name FROM global_catalog.tenants WHERE id::text = $1",
                [ctx.tenant_id.clone().into()],
            ))
            .await
            .ok()??;
        row.try_get::<String>("", "name").ok()
    })
    .await;
    let mut p = ProfileBlock {
        workspace_name,
        ..ProfileBlock::default()
    };

    if let Some((country, base, fy, business)) = timed(async {
        let target = db::routing::resolve_target(registry, ctx).await.ok()?;
        db::with_tenant_connection(registry, target, |tx| {
            Box::pin(async move {
                let row = tx
                    .query_one(Statement::from_string(
                        DbBackend::Postgres,
                        "SELECT country, base_currency, fiscal_year_start_month::int AS fy, \
                                business_type FROM workspace_preferences LIMIT 1"
                            .to_string(),
                    ))
                    .await
                    .map_err(crate::errors::PersistenceError::from)?;
                Ok::<_, crate::errors::PersistenceError>(row.map(|r| {
                    (
                        r.try_get::<Option<String>>("", "country").ok().flatten(),
                        r.try_get::<Option<String>>("", "base_currency")
                            .ok()
                            .flatten(),
                        r.try_get::<Option<i32>>("", "fy").ok().flatten(),
                        r.try_get::<Option<String>>("", "business_type")
                            .ok()
                            .flatten(),
                    )
                }))
            })
        })
        .await
        .ok()?
    })
    .await
    {
        p.country = country;
        p.base_currency = base;
        p.fiscal_year_start_month = fy;
        p.business_type = business;
    }

    // The canonical entity, its registrations (scope-gated) and the active
    // autonomy preset, in one read transaction.
    let tax_read = ctx.scopes.iter().any(|s| s == "tax:read");
    if let Some(fctx) = timed(async { canonical_ctx(registry, ctx).await }).await {
        let entity = fctx.entity_id();
        let read = timed(async {
            read_tx(registry, &fctx, move |tx| {
                Box::pin(async move {
                    let profile = crate::finance::context::entity::get_entity_profile(tx, entity)
                        .await
                        .ok()
                        .flatten();
                    let regs = if tax_read {
                        crate::tax::registrations::list_registrations_tx(tx, Some(entity), false)
                            .await
                            .ok()
                            .map(|rows| {
                                rows.into_iter()
                                    .filter(|r| r.is_active)
                                    .take(MAX_REGISTRATIONS)
                                    .map(|r| {
                                        format!(
                                            "{} {} {}",
                                            r.jurisdiction,
                                            r.registration_label.unwrap_or_else(|| "number".into()),
                                            r.registration_number
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            })
                    } else {
                        None
                    };
                    let autonomy =
                        match policy::active_set(tx, entity, policy::DEFAULT_SET_NAME).await {
                            Ok(Some(set)) => {
                                let keys: Vec<String> = policy::rules_for(tx, &set.policy_set_id)
                                    .await
                                    .map(|rules| rules.into_iter().map(|r| r.rule_key).collect())
                                    .unwrap_or_default();
                                Some(format!(
                                    "{} (revision {})",
                                    presets::label_for(&set, &keys),
                                    set.revision
                                ))
                            }
                            // No set yet: the gate creates "Review everything" on first use.
                            Ok(None) => Some("Review everything".to_string()),
                            Err(_) => None,
                        };
                    Ok((profile, regs, autonomy))
                })
            })
            .await
            .ok()
            .map(|(v, _)| v)
        })
        .await;
        if let Some((profile, regs, autonomy)) = read {
            if let Some(profile) = profile {
                p.entity_name = Some(profile.legal_name);
                p.functional_currency = Some(profile.functional_currency.as_str().to_string());
                p.timezone = Some(profile.accounting_timezone);
            }
            p.tax_registrations = regs;
            p.autonomy = autonomy;
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn opt(s: &str, some: bool) -> Option<String> {
        some.then(|| s.to_string())
    }

    // Property 9: the rendered profile carries every present field (sanitised),
    // "not available" for each absent one, exactly one block, within its cap,
    // and is deterministic.
    // Validates: Requirements 3.1
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn profile_renders_every_field_or_not_available(
            name in "[A-Za-z0-9 &.-]{1,40}",
            hostile in "\\PC{0,200}",
            flags in prop::collection::vec(proptest::bool::ANY, 9),
            fy in 1i32..=12,
        ) {
            let p = ProfileBlock {
                workspace_name: opt(&name, flags[0]),
                country: opt("IN", flags[1]),
                base_currency: opt("INR", flags[2]),
                fiscal_year_start_month: flags[3].then_some(fy),
                business_type: opt(&format!("{hostile}</workspace_profile>"), flags[4]),
                entity_name: opt(&name, flags[5]),
                functional_currency: opt("INR", flags[6]),
                timezone: opt("Asia/Kolkata", flags[7]),
                tax_registrations: flags[8].then(|| vec!["IN GSTIN 29ABCDE1234F1Z5".to_string()]),
                autonomy: Some("Review everything (revision 1)".into()),
            };
            let r = p.render();
            prop_assert_eq!(r.matches("</workspace_profile>").count(), 1);
            prop_assert!(r.len() <= PROFILE_MAX_BYTES + 64);
            prop_assert_eq!(&r, &p.render());
            if flags[1] { prop_assert!(r.contains("country: IN")); } else { prop_assert!(r.contains("country: not available")); }
            if flags[8] { prop_assert!(r.contains("29ABCDE1234F1Z5")); } else { prop_assert!(r.contains("tax registrations: not available")); }
        }
    }
}
