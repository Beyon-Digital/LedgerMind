//! Pure rules of the model catalogue. Database behaviour (the trigger, the
//! routes, audit) is in `tests-container/tests/admin_ai_models.rs`.

use super::*;
use proptest::prelude::*;

fn listed(id: &str) -> discovery::Model {
    discovery::Model {
        id: id.to_string(),
        label: id.to_string(),
        owned_by: None,
        created: None,
    }
}

fn known(id: &str, from_discovery: bool, published: bool, retired: bool, default: bool) -> Known {
    Known {
        model_id: id.to_string(),
        from_discovery,
        published,
        retired,
        is_default: default,
    }
}

#[test]
fn a_model_gone_from_a_full_list_is_retired_and_a_new_one_added() {
    let existing = [
        known("kept", true, true, false, true),
        known("gone", true, true, false, false),
        known("typed", false, true, false, false),
    ];
    let plan = plan_refresh(&existing, &[listed("kept"), listed("new")], false, true);
    assert_eq!(plan.retire, ["gone"]);
    assert_eq!(plan.add, [listed("new")]);
    assert_eq!(plan.seen, [listed("kept")]);
    assert!(plan.held.is_empty(), "a hand-added model is not touched");
}

#[test]
fn a_cut_or_empty_list_retires_nothing() {
    let existing = [known("gone", true, false, false, false)];
    let plan = plan_refresh(&existing, &[listed("x")], true, true);
    assert_eq!(
        (plan.retire.len(), plan.retire_skipped),
        (0, Some("truncated"))
    );
    let plan = plan_refresh(&existing, &[], false, true);
    assert_eq!((plan.retire.len(), plan.retire_skipped), (0, Some("empty")));
}

#[test]
fn an_overlong_id_is_skipped_not_stored() {
    let plan = plan_refresh(&[], &[listed(&"x".repeat(128)), listed("ok")], false, true);
    assert_eq!((plan.add.len(), plan.skipped), (1, 1));
}

#[test]
fn a_run_is_told_why_its_model_is_not_offered() {
    assert_eq!(
        classify_not_offered(Some((false, false))),
        NotOffered::Hidden
    );
    assert_eq!(
        classify_not_offered(Some((false, true))),
        NotOffered::Retired
    );
    assert_eq!(classify_not_offered(None), NotOffered::Unknown);
    assert_eq!(NotOffered::Hidden.code(), "MODEL_NOT_PUBLISHED");
    assert_eq!(NotOffered::Retired.code(), "MODEL_RETIRED");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Property 5: a refresh plan keeps every model, adds exactly the unseen
    /// ids as unpublished, retires only unretired discovery models missing from
    /// a complete non-empty list, never the default or the last published
    /// model, and names no price row.
    /// Validates: Requirements 1.2, 1.3, 1.4, 1.5, 1.6, 2.10
    #[test]
    fn property_5_a_refresh_only_adds_marks_and_retires(
        rows in prop::collection::btree_map(0_u8..12, (any::<bool>(), any::<bool>(), any::<bool>()), 0..12),
        list in prop::collection::vec(0_u8..16, 0..16),
        default in 0_u8..12,
        truncated in any::<bool>(),
        needs_model in any::<bool>(),
    ) {
        let name = |n: u8| format!("m{n:02}");
        let existing: Vec<Known> = rows
            .iter()
            .map(|(n, (from_discovery, published, retired))| {
                // A retired model is never published (a table constraint).
                let published = *published && !retired;
                known(&name(*n), *from_discovery, published, *retired, published && *n == default)
            })
            .collect();
        let list: Vec<discovery::Model> = list.into_iter().map(|n| listed(&name(n))).collect();
        let plan = plan_refresh(&existing, &list, truncated, needs_model);

        let in_list = |id: &str| list.iter().any(|m| m.id == id);
        let find = |id: &str| existing.iter().find(|k| k.model_id == id);

        // Exactly the unseen ids, once each.
        let mut unseen: Vec<&str> = list
            .iter()
            .map(|m| m.id.as_str())
            .filter(|id| find(id).is_none())
            .collect();
        unseen.sort_unstable();
        unseen.dedup();
        let mut added: Vec<&str> = plan.add.iter().map(|m| m.id.as_str()).collect();
        added.sort_unstable();
        prop_assert_eq!(added, unseen);

        // Every listed known model is seen, and un-retired when it was retired.
        for model in &existing {
            let seen = plan.seen.iter().any(|m| m.id == model.model_id);
            prop_assert_eq!(seen, in_list(&model.model_id));
            let restored = plan.restore.contains(&model.model_id);
            prop_assert_eq!(restored, seen && model.retired);
        }

        // Only what may be retired is.
        for id in &plan.retire {
            let model = find(id).expect("a retired model is one of the existing rows");
            prop_assert!(model.from_discovery && !model.retired && !model.is_default);
            prop_assert!(!in_list(id));
        }
        if truncated || list.is_empty() {
            prop_assert!(plan.retire.is_empty() && plan.retire_skipped.is_some());
        } else {
            // Every candidate is either retired or reported as held.
            for model in existing.iter().filter(|k| k.from_discovery && !k.retired) {
                if !in_list(&model.model_id) {
                    let retired = plan.retire.contains(&model.model_id);
                    let held = plan.held.iter().any(|h| h.model_id == model.model_id);
                    prop_assert!(retired != held);
                }
            }
        }
        let published = existing.iter().filter(|k| k.published).count();
        let left = existing
            .iter()
            .filter(|k| k.published && !plan.retire.contains(&k.model_id))
            .count();
        if needs_model && published > 0 {
            prop_assert!(left > 0, "a provider keeps a published model");
        }
    }
}
