//! The HSN/SAC reference dictionary (`india-tax-depth` requirements 2.1 to
//! 2.3): what a code means, whether an item may carry it, and search.
//!
//! The data is bundled with the binary, the same for every workspace and never
//! written at runtime. HSN codes classify goods: two digits of chapter, then a
//! four-digit heading, then six or eight digits. SAC codes classify services
//! and all begin with 99.
//!
//! The bundled heading list is not the whole tariff yet
//! (`headings_complete: false`), so a goods code is accepted when its chapter
//! exists and a heading the dictionary does not describe is not refused. A
//! dictionary with the full list turns the strict check on by itself.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::finance::commercial::master_data::types::CatalogItemKind;

/// The chapter that holds every service code.
const SERVICE_CHAPTER: &str = "99";
/// The most results one search returns.
pub const SEARCH_LIMIT: usize = 50;

pub const INVALID_CODE: &str = "invalid_hsn_sac";
pub const HEADING_UNKNOWN: &str = "hsn_heading_unknown";
pub const SAC_UNKNOWN: &str = "sac_unknown";
pub const SAC_ON_GOODS: &str = "sac_on_goods";
pub const HSN_ON_SERVICE: &str = "hsn_on_service";

/// One described code.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub code: String,
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dictionary {
    pub version: String,
    /// Where the numbers come from.
    pub source: String,
    /// Whether `headings` is the whole list, so an absent heading is an error.
    pub headings_complete: bool,
    pub chapters: Vec<Entry>,
    pub headings: Vec<Entry>,
    /// Four-digit SAC groups.
    pub services: Vec<Entry>,
}

/// The bundled dictionary.
pub fn dictionary() -> &'static Dictionary {
    static DICTIONARY: OnceLock<Dictionary> = OnceLock::new();
    DICTIONARY.get_or_init(|| {
        serde_json::from_str(include_str!("hsn/dictionary.json"))
            .expect("the bundled HSN/SAC dictionary is valid")
    })
}

fn find<'d>(entries: &'d [Entry], code: &str) -> Option<&'d Entry> {
    entries.iter().find(|e| e.code == code)
}

/// Whether text is a code's shape: 4, 6 or 8 digits.
pub fn is_code_shape(code: &str) -> bool {
    matches!(code.len(), 4 | 6 | 8) && code.bytes().all(|b| b.is_ascii_digit())
}

/// Whether a code (of any length) classifies a service.
pub fn is_service_code(code: &str) -> bool {
    code.starts_with(SERVICE_CHAPTER)
}

impl Dictionary {
    /// Whether an item of `kind` may carry `code` (requirement 2.2), or the
    /// reason it may not.
    pub fn validate_code(&self, kind: CatalogItemKind, code: &str) -> Result<(), &'static str> {
        if !is_code_shape(code) {
            return Err(INVALID_CODE);
        }
        let heading = &code[..4];
        match (kind, is_service_code(code)) {
            (CatalogItemKind::Good, true) => Err(SAC_ON_GOODS),
            (CatalogItemKind::Service, false) => Err(HSN_ON_SERVICE),
            (CatalogItemKind::Service, true) => {
                find(&self.services, heading).map(|_| ()).ok_or(SAC_UNKNOWN)
            }
            (CatalogItemKind::Good, false) => {
                let known = find(&self.chapters, &code[..2]).is_some()
                    && (!self.headings_complete || find(&self.headings, heading).is_some());
                known.then_some(()).ok_or(HEADING_UNKNOWN)
            }
        }
    }

    /// What a code is, from the most precise entry the dictionary has: the
    /// heading or service group, else the chapter.
    pub fn describe(&self, code: &str) -> Option<&str> {
        let heading = code.get(..4)?;
        let chapter = code.get(..2)?;
        let entry = if is_service_code(code) {
            find(&self.services, heading)
        } else {
            find(&self.headings, heading).or_else(|| find(&self.chapters, chapter))
        };
        entry.map(|e| e.description.as_str())
    }

    /// The headings and service groups that match a search: digits match the
    /// start of the code (or, for a longer code, its heading), words must all
    /// appear in the description. Chapters are listed for goods that no heading
    /// describes, so a person can always find where a product belongs. At most
    /// `limit` rows, in code order.
    pub fn search(&self, query: &str, kind: Option<CatalogItemKind>, limit: usize) -> Vec<&Entry> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let digits = query.bytes().all(|b| b.is_ascii_digit());
        let words: Vec<&str> = query.split_whitespace().collect();
        let matches = |e: &&Entry| {
            if digits {
                e.code.starts_with(&query) || query.starts_with(&e.code)
            } else {
                let text = e.description.to_lowercase();
                words.iter().all(|w| text.contains(w))
            }
        };
        let goods = self.chapters.iter().chain(&self.headings);
        let mut found: Vec<&Entry> = match kind {
            Some(CatalogItemKind::Good) => goods.filter(matches).collect(),
            Some(CatalogItemKind::Service) => self.services.iter().filter(matches).collect(),
            None => goods.chain(&self.services).filter(matches).collect(),
        };
        found.sort_by(|a, b| a.code.cmp(&b.code));
        found.truncate(limit.min(SEARCH_LIMIT));
        found
    }
}

/// [`Dictionary::validate_code`] against the bundled dictionary.
pub fn validate_code(kind: CatalogItemKind, code: &str) -> Result<(), &'static str> {
    dictionary().validate_code(kind, code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_bundled_dictionary_is_sorted_unique_and_described() {
        let d = dictionary();
        for (name, list, digits) in [
            ("chapters", &d.chapters, 2),
            ("headings", &d.headings, 4),
            ("services", &d.services, 4),
        ] {
            assert!(
                list.windows(2).all(|w| w[0].code < w[1].code),
                "{name} must be sorted with no duplicates"
            );
            for e in list {
                assert_eq!(e.code.len(), digits, "{name} {}", e.code);
                assert!(e.code.bytes().all(|b| b.is_ascii_digit()));
                assert!(!e.description.trim().is_empty());
            }
        }
        assert!(d.headings.iter().all(|h| !is_service_code(&h.code)));
        assert!(d.services.iter().all(|s| is_service_code(&s.code)));
        assert!(!d.version.is_empty() && !d.source.is_empty());
    }

    #[test]
    fn each_refusal_has_its_own_reason() {
        use CatalogItemKind::{Good, Service};
        for (kind, code, want) in [
            (Good, "8471", Ok(())),
            (Good, "84713010", Ok(())),
            (Good, "0901", Ok(())),
            (Service, "998314", Ok(())),
            (Service, "9965", Ok(())),
            (Good, "7701", Err(HEADING_UNKNOWN)),
            (Good, "0001", Err(HEADING_UNKNOWN)),
            (Good, "998314", Err(SAC_ON_GOODS)),
            (Service, "8471", Err(HSN_ON_SERVICE)),
            (Service, "9970", Err(SAC_UNKNOWN)),
            (Good, "847", Err(INVALID_CODE)),
            (Good, "84713", Err(INVALID_CODE)),
            (Good, "84 1", Err(INVALID_CODE)),
            (Good, "", Err(INVALID_CODE)),
        ] {
            assert_eq!(validate_code(kind, code), want, "{kind:?} {code}");
        }
    }

    #[test]
    fn a_complete_heading_list_is_strict() {
        let mut d = dictionary().clone();
        assert_eq!(d.validate_code(CatalogItemKind::Good, "8499"), Ok(()));
        d.headings_complete = true;
        assert_eq!(
            d.validate_code(CatalogItemKind::Good, "8499"),
            Err(HEADING_UNKNOWN)
        );
        assert_eq!(d.validate_code(CatalogItemKind::Good, "847130"), Ok(()));
    }

    #[test]
    fn search_finds_by_code_and_by_words() {
        let d = dictionary();
        let codes = |q: &str, kind| -> Vec<&str> {
            d.search(q, kind, SEARCH_LIMIT)
                .iter()
                .map(|e| e.code.as_str())
                .collect()
        };
        assert_eq!(codes("8471", None), ["84", "8471"]);
        assert_eq!(codes("84713010", None), ["84", "8471"]);
        assert_eq!(codes("goods transport", None), ["9965"]);
        assert!(codes("services", Some(CatalogItemKind::Good)).is_empty());
        assert!(codes("  ", None).is_empty());
        assert_eq!(d.search("services", None, 3).len(), 3);
        assert_eq!(d.describe("847130"), d.describe("8471"));
        assert_eq!(d.describe("8499"), d.describe("8400"));
        assert_eq!(d.describe("7701"), None);
    }

    // Property 4: HSN/SAC validation. A code is accepted iff it has 4, 6 or 8
    // digits, its chapter (its heading, when the list is complete) or SAC group
    // is in the dictionary, and its kind matches the item.
    // Validates: Requirements 2.2
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// Property 4: HSN/SAC validation. Validates: Requirements 2.2.
        #[test]
        fn p4_a_code_is_accepted_iff_known_and_of_the_items_kind(
            code in prop_oneof![
                "[0-9]{0,9}",
                "99[0-9]{2}([0-9]{2}){0,2}",
                "[0-9]{2}[0-9a-z]{2,6}",
            ],
            service in any::<bool>(),
            complete in any::<bool>(),
        ) {
            let mut d = dictionary().clone();
            d.headings_complete = complete;
            let kind = if service { CatalogItemKind::Service } else { CatalogItemKind::Good };
            let shaped = [4, 6, 8].contains(&code.len())
                && code.chars().all(|c| c.is_ascii_digit());
            let listed = |list: &[Entry], n: usize| {
                list.iter().any(|e| code.get(..n) == Some(e.code.as_str()))
            };
            let want = shaped
                && if service {
                    listed(&d.services, 4)
                } else {
                    !code.starts_with("99")
                        && listed(&d.chapters, 2)
                        && (!complete || listed(&d.headings, 4))
                };
            prop_assert_eq!(d.validate_code(kind, &code).is_ok(), want);
            // Asking again changes nothing, and an accepted code is described.
            prop_assert_eq!(d.validate_code(kind, &code), d.validate_code(kind, &code));
            if want {
                prop_assert!(d.describe(&code).is_some());
            }
        }
    }
}
