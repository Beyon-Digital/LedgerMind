//! Several registrations of one pack in one workspace
//! (`india-gst-returns/several-gstins-and-late-credit.md`, part A).
//!
//! A company has one GSTIN for each state it sells from. The first
//! registration of a workspace keeps the pack's own code names and suggested
//! accounts. Each further one has a suffix, such as `-29`, on both, so a tax
//! code still names exactly one registration and its balances stay apart.

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::{uow, CommandError, Execution};
use crate::finance::commercial::master_data::validate::{
    gstin_parts, normalize_identity_value, state_name,
};
use crate::tax::commands::{envelope, recorded, require_configure, RegistrationRef};
use crate::tax::service::db_err;
use crate::tax::types::TaxCodeSpec;
use crate::tax::TaxError;

pub const SET_DEFAULT_OPERATION: &str = "tax.registration.set_default";
pub const ASSIGN_SERIES_OPERATION: &str = "tax.registration.assign_series";

/// The longest suffix the column holds.
const SUFFIX_MAX: usize = 7;

/// Whether a workspace may hold several registrations of a pack in one
/// jurisdiction. India's GST registers a company once for each state; every
/// other pack has one registration for a jurisdiction.
pub fn allows_several(pack_id: &str, jurisdiction: &str) -> bool {
    pack_id == "in-gst" && jurisdiction == "IN"
}

/// A registration a workspace already has for a pack and jurisdiction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub id: String,
    pub is_active: bool,
    pub number: String,
    pub pack_version: String,
    pub code_suffix: String,
    /// A document was issued under it.
    pub used: bool,
}

fn number_of(held: &Held) -> String {
    normalize_identity_value(&held.number)
}

/// The registrations of a pack and jurisdiction, the default first, locked
/// until the transaction ends.
pub async fn held(
    tx: &DatabaseTransaction,
    pack_id: &str,
    jurisdiction: &str,
) -> Result<Vec<Held>, TaxError> {
    let rows = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT r.id::text AS id, r.is_active, r.registration_number, r.pack_version, \
                    r.code_suffix, \
                    EXISTS (SELECT 1 FROM commercial_line_taxes t \
                            WHERE t.registration_id = r.id) \
                    OR EXISTS (SELECT 1 FROM commercial_document_gst_facts f \
                               WHERE f.registration_id = r.id) AS used \
             FROM tenant_tax_registrations r \
             WHERE r.pack_id = $1::varchar AND r.jurisdiction = $2::varchar \
             ORDER BY r.is_default DESC, r.enabled_at, r.id FOR UPDATE OF r",
            [pack_id.into(), jurisdiction.into()],
        ),
    )
    .await
    .map_err(db_err)?;
    rows.iter()
        .map(|r| {
            Ok(Held {
                id: r.try_get("", "id").map_err(db_err)?,
                is_active: r.try_get("", "is_active").map_err(db_err)?,
                number: r.try_get("", "registration_number").map_err(db_err)?,
                pack_version: r.try_get("", "pack_version").map_err(db_err)?,
                code_suffix: r.try_get("", "code_suffix").map_err(db_err)?,
                used: r.try_get("", "used").map_err(db_err)?,
            })
        })
        .collect()
}

/// Which registration a request to enable means: the index of one the
/// workspace has, or none when it is a further one.
///
/// Without a valid GSTIN there is nothing to tell registrations apart by, so
/// it is the default one, as it always was. A valid GSTIN means the
/// registration that has it; else one that has no valid number yet, or that is
/// off and was never used, takes it; else it is new.
pub fn target(rows: &[Held], number: &str, several: bool) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    let wanted = normalize_identity_value(number);
    if !several || gstin_parts(&wanted).is_none() {
        return Some(0);
    }
    rows.iter()
        .position(|r| number_of(r) == wanted)
        .or_else(|| {
            rows.iter().position(|r| {
                let free = gstin_parts(&number_of(r)).is_none() || (!r.is_active && !r.used);
                // A suffix names the state of the number it was given for.
                free && r.code_suffix.is_empty()
            })
        })
}

/// Refuse a further GSTIN of another company: a workspace is one legal entity,
/// and all of its GSTINs carry its PAN.
pub fn check_same_pan(rows: &[Held], number: &str) -> Result<(), TaxError> {
    let pan = |n: &str| gstin_parts(&normalize_identity_value(n)).map(|(_, pan)| pan);
    let wanted = pan(number);
    let other = rows
        .iter()
        .filter_map(|r| pan(&r.number))
        .any(|p| wanted.as_ref().is_some_and(|w| *w != p));
    if other {
        return Err(TaxError::validation(
            "registration_number",
            "the GSTINs of one company carry the same PAN",
        ));
    }
    Ok(())
}

/// What the codes and suggested accounts of a further registration end with:
/// its state code, with the entity character when the state is taken.
pub fn suffix_for(rows: &[Held], number: &str) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let number = normalize_identity_value(number);
    let state = number.get(..2).unwrap_or("0");
    let entity = number.get(12..13).unwrap_or_default();
    let numbered = (2..1000).map(|n| format!("-{state}.{n}"));
    [format!("-{state}"), format!("-{state}{entity}")]
        .into_iter()
        .chain(numbered)
        .filter(|s| s.len() <= SUFFIX_MAX)
        .find(|s| rows.iter().all(|r| r.code_suffix != *s))
        .unwrap_or_default()
}

/// The state a suffixed registration's codes and accounts are named with.
pub fn place_label(suffix: &str, number: &str) -> Option<String> {
    if suffix.is_empty() {
        return None;
    }
    let number = normalize_identity_value(number);
    let place = number.get(..2).and_then(state_name);
    Some(place.unwrap_or(suffix.trim_start_matches('-')).to_string())
}

/// A name with the place of its registration, within `max` characters.
pub fn placed_name(name: &str, place: Option<&str>, max: usize) -> String {
    match place {
        Some(place) => format!("{name} ({place})").chars().take(max).collect(),
        None => name.to_string(),
    }
}

/// The code specs of one registration.
pub fn suffixed(specs: Vec<TaxCodeSpec>, suffix: &str, place: Option<&str>) -> Vec<TaxCodeSpec> {
    specs
        .into_iter()
        .map(|mut spec| {
            spec.code.push_str(suffix);
            spec.name = placed_name(&spec.name, place, 127);
            spec
        })
        .collect()
}

// ----------------------------------------------------------------------
// Commands
// ----------------------------------------------------------------------

fn stmt(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

struct Named {
    pack_id: String,
    jurisdiction: String,
}

/// An active registration of a pack that may be held several times, locked.
async fn lock(tx: &DatabaseTransaction, id: &str) -> Result<Named, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT pack_id, jurisdiction, is_active FROM tenant_tax_registrations \
             WHERE id::text = $1 FOR UPDATE",
            vec![id.into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("tax_registration", id))?;
    let text = |name: &str| {
        row.try_get::<String>("", name)
            .map_err(CommandError::storage)
    };
    let found = Named {
        pack_id: text("pack_id")?,
        jurisdiction: text("jurisdiction")?,
    };
    if !allows_several(&found.pack_id, &found.jurisdiction) {
        return Err(CommandError::forbidden("registration_not_india_gst"));
    }
    if !row
        .try_get::<bool>("", "is_active")
        .map_err(CommandError::storage)?
    {
        return Err(CommandError::forbidden("registration_not_active"));
    }
    Ok(found)
}

/// `tax.registration.set_default`: the registration documents use when nothing
/// on them says otherwise.
pub async fn set_default(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: RegistrationRef,
) -> Result<Execution, CommandError> {
    require_configure(ctx)?;
    let payload = json!({ "registration_id": input.registration_id });
    let id = input.registration_id.clone();
    let env = envelope(ctx, SET_DEFAULT_OPERATION, key, id, payload);
    uow::execute(registry, ctx, env, move |tx, _| {
        Box::pin(async move {
            let id = &input.registration_id;
            let found = lock(tx, id).await?;
            // In two steps: the index allows one default at every moment.
            tx.execute(stmt(
                "UPDATE tenant_tax_registrations SET is_default = FALSE, updated_at = NOW() \
                 WHERE pack_id = $1 AND jurisdiction = $2 AND is_default AND id::text <> $3",
                vec![
                    found.pack_id.into(),
                    found.jurisdiction.into(),
                    id.clone().into(),
                ],
            ))
            .await
            .map_err(CommandError::storage)?;
            tx.execute(stmt(
                "UPDATE tenant_tax_registrations SET is_default = TRUE, updated_at = NOW() \
                 WHERE id::text = $1 AND NOT is_default",
                vec![id.clone().into()],
            ))
            .await
            .map_err(CommandError::storage)?;
            let result = json!({ "registration_id": id, "is_default": true });
            Ok(recorded("TAX_REGISTRATION", "tax-registration", id, result))
        })
    })
    .await
}

/// Which registration a number series is for.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssignSeries {
    pub series_id: Uuid,
    /// None gives the series back to every registration.
    pub registration_id: Option<Uuid>,
}

/// `tax.registration.assign_series`: a number series is one place of business.
pub async fn assign_series(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: AssignSeries,
) -> Result<Execution, CommandError> {
    require_configure(ctx)?;
    let payload =
        serde_json::to_value(&input).map_err(|_| CommandError::dependency("series_encode"))?;
    let id = input.series_id.to_string();
    let env = envelope(ctx, ASSIGN_SERIES_OPERATION, key, id.clone(), payload);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id().to_string();
            let registration = input.registration_id.map(|r| r.to_string());
            if let Some(registration) = &registration {
                lock(tx, registration).await?;
            }
            tx.query_one(stmt(
                "SELECT series_id FROM commercial_document_series \
                 WHERE series_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE",
                vec![id.clone().into(), entity_id.clone().into()],
            ))
            .await
            .map_err(CommandError::storage)?
            .ok_or_else(|| CommandError::not_found("series", &id))?;
            // Numbers already given under one GSTIN stay in its series.
            let elsewhere = tx
                .query_one(stmt(
                    "SELECT 1 AS present FROM commercial_headers_v2 h \
                     JOIN commercial_document_gst_facts f ON f.header_id = h.header_id \
                     WHERE h.series_id = $1::uuid AND $2::uuid IS NOT NULL \
                       AND f.registration_id <> $2::uuid LIMIT 1",
                    vec![id.clone().into(), registration.clone().into()],
                ))
                .await
                .map_err(CommandError::storage)?;
            if elsewhere.is_some() {
                return Err(CommandError::forbidden("series_of_another_registration"));
            }
            tx.execute(stmt(
                "UPDATE commercial_document_series \
                 SET tax_registration_id = $2::uuid, updated_at = NOW(), \
                     row_version = row_version + 1 \
                 WHERE series_id = $1::uuid",
                vec![id.clone().into(), registration.clone().into()],
            ))
            .await
            .map_err(CommandError::storage)?;
            let result = json!({ "series_id": id, "registration_id": registration });
            Ok(recorded("DOCUMENT_SERIES", "document-series", &id, result))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAHARASHTRA: &str = "27AAACM5586C1ZH";
    const HARYANA: &str = "06AAACM5586C1ZL";
    /// Another company's PAN.
    const OTHER: &str = "27AAPFU0939F1ZV";

    fn held(number: &str, is_active: bool, used: bool) -> Held {
        Held {
            id: number.into(),
            is_active,
            number: number.into(),
            pack_version: "1".into(),
            code_suffix: String::new(),
            used,
        }
    }

    #[test]
    fn a_request_means_the_registration_with_its_gstin_or_a_further_one() {
        let first = [held(MAHARASHTRA, true, true)];
        assert_eq!(target(&[], MAHARASHTRA, true), None);
        assert_eq!(target(&first, " 27aaacm5586c1zh", true), Some(0));
        assert_eq!(target(&first, HARYANA, true), None, "a further one");
        assert_eq!(target(&first, HARYANA, false), Some(0), "one for the pack");
        assert_eq!(target(&first, "", true), Some(0));
        assert_eq!(target(&first, "not a number", true), Some(0));
        // One that never had a number, or was never used, takes the new one.
        assert_eq!(target(&[held("", true, false)], HARYANA, true), Some(0));
        let off = |used| [held(MAHARASHTRA, false, used)];
        assert_eq!(target(&off(false), HARYANA, true), Some(0));
        assert_eq!(target(&off(true), HARYANA, true), None);
        let both = [held(MAHARASHTRA, true, true), held(HARYANA, false, true)];
        assert_eq!(target(&both, HARYANA, true), Some(1));
    }

    #[test]
    fn a_workspace_is_one_company() {
        let first = [held(MAHARASHTRA, true, true)];
        assert!(check_same_pan(&first, HARYANA).is_ok());
        assert!(check_same_pan(&first, OTHER).is_err());
        assert!(check_same_pan(&[held("", true, false)], OTHER).is_ok());
    }

    #[test]
    fn a_suffix_is_free_short_and_says_the_state() {
        let mut rows = Vec::new();
        assert_eq!(suffix_for(&rows, MAHARASHTRA), "");
        rows.push(held(MAHARASHTRA, true, true));
        for want in ["-06", "-061", "-06.2", "-06.3"] {
            let suffix = suffix_for(&rows, HARYANA);
            assert_eq!(suffix, want);
            rows.push(Held {
                code_suffix: suffix,
                ..held(HARYANA, true, true)
            });
        }
        assert_eq!(place_label("-06", HARYANA).as_deref(), Some("Haryana"));
        assert_eq!(place_label("", MAHARASHTRA), None);
        assert_eq!(
            placed_name("GST 18%", Some("Haryana"), 127),
            "GST 18% (Haryana)"
        );
        assert_eq!(placed_name("GST 18%", None, 127), "GST 18%");
        assert_eq!(placed_name("abcdef", Some("x"), 4), "abcd");
    }

    #[test]
    fn every_suffixed_code_and_account_fits_its_column() {
        let india = crate::tax::pack::builtin_packs()
            .into_iter()
            .find(|p| p.pack_id == "in-gst")
            .expect("the India pack");
        for code in india.jurisdictions.iter().flat_map(|j| &j.codes) {
            assert!(code.code.len() + SUFFIX_MAX <= 31, "{}", code.code);
        }
        for role in &india.account_roles {
            assert!(role.suggested_number.len() + SUFFIX_MAX <= 31);
        }
    }
}
