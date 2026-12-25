//! Which of a workspace's GSTINs a document belongs to
//! (`india-gst-returns/several-gstins-and-late-credit.md`, A.3 and A.4).
//!
//! The seller's own GSTIN decides how a document is taxed, so it is settled
//! before any line is. With one GST registration there is nothing to choose
//! and nothing here reads or changes anything.

use std::collections::{BTreeSet, HashMap};

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::tax::registrations::{Resolver, TaxRegistration};
use crate::tax::several::allows_several;

use super::draft_tax::TaxDoc;
use super::error::DocumentError;
use super::rows;
use super::rowutil as ru;
use super::types::*;

/// What chose a document's registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The document it corrects or replaces.
    Original,
    /// It was stated on the draft.
    Stated,
    /// The tax codes that were typed belong to it.
    Codes,
    /// The number series is for it.
    Series,
    /// The document was already settled under it.
    Settled,
    Default,
}

impl Source {
    pub fn as_str(&self) -> &'static str {
        match self {
            Source::Original => "original",
            Source::Stated => "stated",
            Source::Codes => "codes",
            Source::Series => "series",
            Source::Settled => "settled",
            Source::Default => "default",
        }
    }
}

/// Everything about a document that can name a registration, by its id.
#[derive(Debug, Clone, Default)]
pub struct Named {
    pub original: Option<String>,
    pub stated: Option<String>,
    /// The registrations that own the codes that were typed.
    pub codes: BTreeSet<String>,
    pub series: Option<String>,
    pub settled: Option<String>,
    /// The document is only checked or shown, not drafted: what it was settled
    /// under stands.
    pub keep: bool,
}

/// Choose among the active registrations `peers`, the default first.
pub fn choose(peers: &[&str], named: &Named) -> Result<(String, Source), &'static str> {
    let is_peer = |id: &String| peers.contains(&id.as_str());
    if let Some(id) = &named.original {
        if !is_peer(id) {
            return Err("tax_registration_not_active");
        }
        if named.stated.as_ref().is_some_and(|s| s != id) {
            return Err("tax_registration_of_original");
        }
        return Ok((id.clone(), Source::Original));
    }
    let settled = named.settled.clone().filter(is_peer);
    if let (true, Some(id)) = (named.keep, &settled) {
        return Ok((id.clone(), Source::Settled));
    }
    if let Some(id) = &named.stated {
        return match is_peer(id) {
            true => Ok((id.clone(), Source::Stated)),
            false => Err("tax_registration_not_active"),
        };
    }
    let mut owners = named.codes.iter().filter(|id| is_peer(id));
    if let (Some(id), None) = (owners.next(), owners.next()) {
        return Ok((id.clone(), Source::Codes));
    }
    if let Some(id) = named.series.clone().filter(is_peer) {
        return Ok((id, Source::Series));
    }
    if let Some(id) = settled {
        return Ok((id, Source::Settled));
    }
    peers
        .first()
        .map(|id| (id.to_string(), Source::Default))
        .ok_or("tax_registration_not_active")
}

/// The resolver of one document, and what choosing its registration took away.
pub struct Chosen {
    pub resolver: Resolver,
    /// The registration that was chosen, when there was a choice.
    pub choice: Option<(TaxRegistration, Source)>,
    /// Every registration there was to choose from.
    pub options: Vec<TaxRegistration>,
    /// The active codes of the other registrations, with the pack's own name
    /// of each.
    others: HashMap<String, String>,
}

impl Chosen {
    /// Refuse a typed code of another registration: its tax would be posted
    /// and reported under the wrong GSTIN.
    pub fn refuse_other(&self, ordinal: i32, code: &str) -> Result<(), DocumentError> {
        if self.others.contains_key(code) {
            return Err(DocumentError::forbidden(format!(
                "tax_code_of_another_registration:{ordinal}:{code}"
            )));
        }
        Ok(())
    }

    /// The same code of this document's registration, when `code` is another
    /// registration's and this one has it.
    pub fn own_code(&self, code: &str) -> Option<String> {
        let (registration, _) = self.choice.as_ref()?;
        let own = format!("{}{}", self.others.get(code)?, registration.code_suffix);
        self.resolver
            .active_codes()
            .contains_key(&own)
            .then_some(own)
    }

    /// What a screen shows about the choice. `None` when there was none.
    pub fn to_json(&self) -> Option<Value> {
        let view = |r: &TaxRegistration| {
            json!({
                "registration_id": r.id,
                "registration_number": r.registration_number,
                "is_default": r.is_default,
            })
        };
        let (registration, source) = self.choice.as_ref()?;
        let mut chosen = view(registration);
        chosen["source"] = json!(source.as_str());
        Some(json!({
            "chosen": chosen,
            "options": self.options.iter().map(view).collect::<Vec<_>>(),
        }))
    }
}

/// The India GST registrations a document could belong to.
fn peers(resolver: &Resolver) -> Vec<TaxRegistration> {
    resolver
        .determining()
        .into_iter()
        .filter(|r| allows_several(&r.pack_id, &r.jurisdiction))
        .cloned()
        .collect()
}

/// The India GST registration an issued document was issued under.
async fn of_document(
    tx: &DatabaseTransaction,
    header_id: &Uuid,
) -> Result<Option<String>, DocumentError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT COALESCE( \
                 (SELECT f.registration_id FROM commercial_document_gst_facts f \
                  WHERE f.header_id = $1::uuid), \
                 (SELECT t.registration_id FROM commercial_line_taxes t \
                  JOIN tenant_tax_registrations r ON r.id = t.registration_id \
                  WHERE t.header_id = $1::uuid AND r.pack_id = 'in-gst' LIMIT 1) \
             )::text AS registration_id",
            vec![header_id.to_string().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    match row {
        Some(row) => ru::opt_str(&row, "registration_id"),
        None => Ok(None),
    }
}

/// The registration the lines of a document were settled under, from the
/// record each keeps.
pub fn of_lines(lines: &[DocumentLine]) -> Option<String> {
    lines.iter().find_map(|l| {
        l.tax_determination
            .as_ref()?
            .get("registration_id")?
            .as_str()
            .map(str::to_string)
    })
}

/// The codes on saved lines, when no line says which registration it was
/// settled under: an attested line keeps only its code.
pub fn codes_of<'l>(lines: &'l [DocumentLine], settled: &Option<String>) -> Vec<&'l str> {
    if settled.is_some() {
        return Vec::new();
    }
    lines.iter().filter_map(|l| l.tax_code.as_deref()).collect()
}

/// Choose the registration of a document and leave the others out of its
/// resolver. `codes` are the ones that were typed on its lines; `settled` and
/// `keep` as in [`Named`].
pub async fn choose_for(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    resolver: Resolver,
    doc: &TaxDoc<'_>,
    codes: &[&str],
    settled: Option<String>,
    keep: bool,
) -> Result<Chosen, DocumentError> {
    let options = peers(&resolver);
    let stated = doc.tax.registration.clone();
    if options.len() < 2 {
        if stated.is_some_and(|s| options.iter().all(|r| r.id != s)) {
            return Err(DocumentError::forbidden("tax_registration_not_active"));
        }
        return Ok(Chosen {
            resolver,
            choice: None,
            options,
            others: HashMap::new(),
        });
    }
    let owner = |code: &str| {
        resolver
            .active_codes()
            .get(code)
            .and_then(|o| o.registration_id.clone())
    };
    let original = match &doc.original_header_id {
        Some(original) => of_document(tx, original).await?,
        None => None,
    };
    let series = match &doc.series_id {
        Some(id) => rows::get_series(tx, entity_id, id)
            .await?
            .and_then(|s| s.tax_registration_id)
            .map(|id| id.to_string()),
        None => None,
    };
    let named = Named {
        original,
        stated,
        codes: codes.iter().filter_map(|c| owner(c)).collect(),
        series,
        settled,
        keep,
    };
    let mut ordered: Vec<&TaxRegistration> = options.iter().collect();
    // Stable, so the ones that are not the default stay as they were enabled.
    ordered.sort_by_key(|r| !r.is_default);
    let ids: Vec<&str> = ordered.iter().map(|r| r.id.as_str()).collect();
    let (id, source) = choose(&ids, &named).map_err(DocumentError::forbidden)?;
    let mut others = HashMap::new();
    for (code, owner) in resolver.active_codes() {
        let other = options
            .iter()
            .find(|r| r.id != id && owner.registration_id.as_ref() == Some(&r.id));
        if let Some(r) = other {
            let base = code.strip_suffix(r.code_suffix.as_str()).unwrap_or(code);
            others.insert(code.clone(), base.to_string());
        }
    }
    let choice = options
        .iter()
        .find(|r| r.id == id)
        .cloned()
        .map(|r| (r, source));
    Ok(Chosen {
        resolver: resolver.only(&id),
        choice,
        options,
        others,
    })
}

/// The registration to state on a document drafted from `header`, so it stays
/// with the same GSTIN. `None` when the workspace has one, as nothing then has
/// to be said.
pub async fn carried(
    tx: &DatabaseTransaction,
    header: &DocumentHeader,
    lines: &[DocumentLine],
) -> Result<Option<String>, DocumentError> {
    let stated = super::draft_tax::HeaderTax::from_detail(&header.detail).registration;
    let Some(id) = stated.or_else(|| of_lines(lines)) else {
        return Ok(None);
    };
    let row = tx
        .query_one(ru::stmt(
            "SELECT COUNT(*) > 1 AS several, COALESCE(BOOL_OR(id::text = $1), FALSE) AS active \
             FROM tenant_tax_registrations \
             WHERE is_active AND pack_id = 'in-gst' AND jurisdiction = 'IN'",
            vec![id.clone().into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    let flag = |name: &str| -> Result<bool, DocumentError> {
        match &row {
            Some(row) => row.try_get("", name).map_err(DocumentError::storage),
            None => Ok(false),
        }
    };
    Ok((flag("several")? && flag("active")?).then_some(id))
}

/// The India GST registration that owns any of these codes.
async fn of_codes(
    tx: &DatabaseTransaction,
    codes: &[&str],
) -> Result<Option<String>, DocumentError> {
    if codes.is_empty() {
        return Ok(None);
    }
    let codes: Vec<String> = codes.iter().map(|c| c.to_string()).collect();
    let row = tx
        .query_one(ru::stmt(
            "SELECT registration_id::text AS registration_id FROM tax_codes \
             WHERE code = ANY($1::text[]) AND pack_id = 'in-gst' \
               AND registration_id IS NOT NULL ORDER BY code LIMIT 1",
            vec![codes.into()],
        ))
        .await
        .map_err(DocumentError::storage)?;
    match row {
        Some(row) => ru::opt_str(&row, "registration_id"),
        None => Ok(None),
    }
}

/// The registration a draft that is issuing belongs to: the one its lines were
/// settled under, else its original's, else the one that owns its codes.
pub async fn issuing(
    tx: &DatabaseTransaction,
    header: &DocumentHeader,
    lines: &[DocumentLine],
) -> Result<Option<Uuid>, DocumentError> {
    let found = match (of_lines(lines), &header.original_header_id) {
        (Some(id), _) => Some(id),
        (None, Some(original)) => of_document(tx, original).await?,
        (None, None) => of_codes(tx, &codes_of(lines, &None)).await?,
    };
    Ok(found.and_then(|id| id.parse().ok()))
}

/// Refuse a number series that is another GSTIN's: one that was given to it,
/// or, once a workspace sells under several, one that already numbered its
/// sales. Each registration keeps consecutive numbers of its own.
pub async fn check_series(
    tx: &DatabaseTransaction,
    kind: DocumentKind,
    series: &DocumentSeries,
    registration: Option<Uuid>,
) -> Result<(), DocumentError> {
    let Some(registration) = registration else {
        return Ok(());
    };
    let refused = || Err(DocumentError::forbidden("series_of_another_registration"));
    if series
        .tax_registration_id
        .is_some_and(|r| r != registration)
    {
        return refused();
    }
    if !kind.posts() || kind.side() != DocumentSide::Receivable {
        return Ok(());
    }
    let elsewhere = tx
        .query_one(ru::stmt(
            "SELECT 1 AS present \
             WHERE (SELECT COUNT(*) FROM tenant_tax_registrations \
                    WHERE is_active AND pack_id = 'in-gst' AND jurisdiction = 'IN') > 1 \
               AND EXISTS (SELECT 1 FROM commercial_headers_v2 h \
                           JOIN commercial_document_gst_facts f ON f.header_id = h.header_id \
                           WHERE h.series_id = $1::uuid AND f.registration_id <> $2::uuid)",
            vec![
                series.series_id.to_string().into(),
                registration.to_string().into(),
            ],
        ))
        .await
        .map_err(DocumentError::storage)?;
    if elsewhere.is_some() {
        return refused();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const PEERS: [&str; 3] = ["a", "b", "c"];

    fn some(id: &str) -> Option<String> {
        Some(id.to_string())
    }

    #[test]
    fn each_thing_that_names_a_registration_comes_before_the_next() {
        let mut named = Named {
            settled: some("b"),
            ..Named::default()
        };
        let chosen = |n: &Named| choose(&PEERS, n);
        assert_eq!(chosen(&Named::default()), Ok(("a".into(), Source::Default)));
        assert_eq!(chosen(&named), Ok(("b".into(), Source::Settled)));
        named.series = some("c");
        assert_eq!(chosen(&named), Ok(("c".into(), Source::Series)));
        named.codes = BTreeSet::from(["a".to_string()]);
        assert_eq!(chosen(&named), Ok(("a".into(), Source::Codes)));
        // Codes of two registrations name neither.
        named.codes.insert("b".into());
        assert_eq!(chosen(&named), Ok(("c".into(), Source::Series)));
        named.stated = some("b");
        assert_eq!(chosen(&named), Ok(("b".into(), Source::Stated)));
        named.stated = some("gone");
        assert_eq!(chosen(&named), Err("tax_registration_not_active"));
        named.original = some("c");
        assert_eq!(chosen(&named), Err("tax_registration_of_original"));
        named.stated = None;
        assert_eq!(chosen(&named), Ok(("c".into(), Source::Original)));
        named.original = some("gone");
        assert_eq!(chosen(&named), Err("tax_registration_not_active"));
        // A document that is only checked stays where it was settled.
        let checked = Named {
            settled: some("b"),
            series: some("c"),
            keep: true,
            ..Named::default()
        };
        assert_eq!(chosen(&checked), Ok(("b".into(), Source::Settled)));
    }

    fn id() -> impl Strategy<Value = Option<String>> {
        prop::option::of(prop::sample::select(vec!["a", "b", "c", "gone"]))
            .prop_map(|id| id.map(str::to_string))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 24: A document has one registration. Whatever a draft
        /// says, the choice is an active registration or a refusal, it is the
        /// same however often it is asked, a correction is always its
        /// original's, and a stated one is never replaced.
        /// Validates: several-gstins-and-late-credit.md A.3.
        #[test]
        fn p24_a_document_has_one_registration(
            original in id(),
            stated in id(),
            codes in prop::collection::btree_set(
                prop::sample::select(vec!["a", "b", "c", "gone"]).prop_map(str::to_string),
                0..3,
            ),
            series in id(),
            settled in id(),
            keep in any::<bool>(),
        ) {
            let named = Named { original, stated, codes, series, settled, keep };
            let found = choose(&PEERS, &named);
            prop_assert_eq!(&found, &choose(&PEERS, &named));
            if let Ok((id, source)) = &found {
                prop_assert!(PEERS.contains(&id.as_str()));
                if let Some(original) = &named.original {
                    prop_assert_eq!(id, original);
                }
                if let (Some(stated), false) = (&named.stated, *source == Source::Settled) {
                    prop_assert_eq!(id, stated);
                }
            }
            // Only a name that is not active, or two that disagree, refuse.
            let gone = |id: &Option<String>| id.as_deref() == Some("gone");
            let disagree = named.original.is_some()
                && named.stated.is_some()
                && named.original != named.stated;
            if found.is_err() {
                prop_assert!(gone(&named.original) || gone(&named.stated) || disagree);
            }
        }
    }
}
