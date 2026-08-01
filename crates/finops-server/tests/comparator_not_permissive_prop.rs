use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::LazyLock;

use chrono::DateTime;
use finops_server::corpus::{EntryNormalization, GoldenCorpus, compare_entry, compare_responses};
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use url::Url;

const SIGV4_RESPONSE_URL: &str = "https://bucket.s3.example.test/key/file.pdf?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=ACCESS%2F20250101%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20250101T000000Z&X-Amz-Expires=900&X-Amz-SignedHeaders=host&X-Amz-Signature=signature";

static CORPUS: LazyLock<GoldenCorpus> = LazyLock::new(|| {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/api/corpus/golden-corpus.json");
    GoldenCorpus::load(path).expect("captured corpus must be valid")
});

static MUTATION_TARGETS: LazyLock<Vec<MutationTarget>> = LazyLock::new(|| {
    let mut targets = Vec::new();
    for (entry_index, entry) in CORPUS.entries.iter().enumerate() {
        collect_mutation_targets(
            entry_index,
            &entry.response,
            "",
            &entry.normalization,
            &mut targets,
        );
    }
    targets
});

#[derive(Clone, Debug)]
struct MutationTarget {
    entry_index: usize,
    pointer: String,
    kind: MutationKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MutationKind {
    ExactValue,
    PresignedUrl,
}

fn collect_mutation_targets(
    entry_index: usize,
    value: &Value,
    pointer: &str,
    normalization: &EntryNormalization,
    targets: &mut Vec<MutationTarget>,
) {
    if normalization.generated_uuid_paths.contains(pointer) {
        return;
    }

    match value {
        Value::Object(object) => {
            for (key, child) in object {
                collect_mutation_targets(
                    entry_index,
                    child,
                    &push_pointer(pointer, key),
                    normalization,
                    targets,
                );
            }
        }
        Value::Array(array) => {
            for (index, child) in array.iter().enumerate() {
                collect_mutation_targets(
                    entry_index,
                    child,
                    &push_pointer(pointer, &index.to_string()),
                    normalization,
                    targets,
                );
            }
        }
        Value::String(text) if DateTime::parse_from_rfc3339(text).is_ok() => {}
        Value::String(text) if is_presigned_url(text) => targets.push(MutationTarget {
            entry_index,
            pointer: pointer.to_owned(),
            kind: MutationKind::PresignedUrl,
        }),
        _ => targets.push(MutationTarget {
            entry_index,
            pointer: pointer.to_owned(),
            kind: MutationKind::ExactValue,
        }),
    }
}

fn push_pointer(pointer: &str, component: &str) -> String {
    let escaped = component.replace('~', "~0").replace('/', "~1");
    format!("{pointer}/{escaped}")
}

fn is_presigned_url(text: &str) -> bool {
    let Ok(url) = Url::parse(text) else {
        return false;
    };
    let names: BTreeSet<String> = url
        .query_pairs()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    ["sp", "st", "se", "sig"]
        .iter()
        .all(|name| names.contains(*name))
        || names.contains("x-amz-signature")
}

fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|value| Value::Number(value.into())),
        "[ -~]{0,64}".prop_map(Value::String),
    ];

    leaf.prop_recursive(3, 32, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            proptest::collection::btree_map("[a-z][a-z0-9_]{0,7}", inner, 0..4)
                .prop_map(|object| Value::Object(object.into_iter().collect::<Map<_, _>>())),
        ]
    })
}

fn replacement_different_from(expected: &Value, generated: &Value) -> Value {
    if expected != generated {
        return generated.clone();
    }

    match expected {
        Value::Null => Value::Bool(true),
        Value::Bool(value) => Value::Bool(!value),
        Value::Number(_) => Value::String("p12-mutated-number".to_owned()),
        Value::String(_) => Value::Number(0.into()),
        Value::Array(_) | Value::Object(_) => Value::Null,
    }
}

fn presigned_url_exact_mutations(original: &str) -> Vec<String> {
    let parsed = Url::parse(original).expect("captured presigned URL must parse");
    let query: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    let sigv4 = query
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("x-amz-signature"));
    let normalized: BTreeSet<&str> = if sigv4 {
        [
            "x-amz-credential",
            "x-amz-date",
            "x-amz-signature",
            "x-amz-security-token",
        ]
        .into_iter()
        .collect()
    } else {
        ["st", "se", "sig"].into_iter().collect()
    };

    let mut mutations = Vec::new();

    let mut changed_host = parsed.clone();
    changed_host
        .set_host(Some("p12-mutated.example.test"))
        .expect("HTTPS URL accepts a replacement host");
    mutations.push(changed_host.into());

    let mut changed_container_or_key = parsed.clone();
    changed_container_or_key.set_path(&format!("/p12-mutated{}", parsed.path()));
    mutations.push(changed_container_or_key.into());

    let mut changed_object_key = parsed.clone();
    changed_object_key.set_path(&format!("{}-p12-mutated", parsed.path()));
    mutations.push(changed_object_key.into());

    for (index, (name, _)) in query.iter().enumerate() {
        let lower_name = name.to_ascii_lowercase();
        if normalized.contains(lower_name.as_str()) {
            continue;
        }
        let mut changed_query = query.clone();
        changed_query[index].1 = "p12-mutated".to_owned();
        mutations.push(with_query(&parsed, &changed_query));
    }

    if sigv4
        && let Some((index, (_, credential))) = query
            .iter()
            .enumerate()
            .find(|(_, (name, _))| name.eq_ignore_ascii_case("x-amz-credential"))
    {
        let mut components: Vec<&str> = credential.split('/').collect();
        if components.len() == 5 {
            components[0] = "P12MUTATEDACCESSKEY";
            let mut changed_query = query.clone();
            changed_query[index].1 = components.join("/");
            mutations.push(with_query(&parsed, &changed_query));
        }
    }

    let mut with_extra_exact_parameter = query;
    with_extra_exact_parameter.push(("p12-extra".to_owned(), "present".to_owned()));
    mutations.push(with_query(&parsed, &with_extra_exact_parameter));

    mutations.sort();
    mutations.dedup();
    mutations
}

fn with_query(base: &Url, query: &[(String, String)]) -> String {
    let mut changed = base.clone();
    changed.query_pairs_mut().clear().extend_pairs(
        query
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    changed.into()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        max_shrink_iters: 4096,
        .. ProptestConfig::default()
    })]

    /// Feature: unified-rust-backend, Property P12: comparator is not permissive.
    ///
    /// **Validates: Requirements 11.4, 11.11**
    #[test]
    fn comparator_reports_every_non_normalized_single_field_mutation(
        generated_replacement in arbitrary_json(),
    ) {
        prop_assert!(!MUTATION_TARGETS.is_empty(), "the captured corpus has no mutable fields");

        for target in MUTATION_TARGETS.iter() {
            let entry = &CORPUS.entries[target.entry_index];
            let expected = entry
                .response
                .pointer(&target.pointer)
                .expect("collected JSON pointer must resolve");

            match target.kind {
                MutationKind::ExactValue => {
                    let replacement = replacement_different_from(expected, &generated_replacement);
                    let mut actual = entry.response.clone();
                    *actual
                        .pointer_mut(&target.pointer)
                        .expect("collected JSON pointer must remain mutable") = replacement.clone();

                    let report = compare_entry(entry, &actual);
                    prop_assert!(
                        !report.is_equal(),
                        "comparator masked mutation in entry {:?} at {}: {:?} -> {:?}",
                        entry.id,
                        target.pointer,
                        expected,
                        replacement,
                    );
                }
                MutationKind::PresignedUrl => {
                    let original = expected
                        .as_str()
                        .expect("presigned URL mutation target must be a string");
                    for replacement in presigned_url_exact_mutations(original) {
                        let mut actual = entry.response.clone();
                        *actual
                            .pointer_mut(&target.pointer)
                            .expect("collected JSON pointer must remain mutable") =
                            Value::String(replacement.clone());

                        let report = compare_entry(entry, &actual);
                        prop_assert!(
                            !report.is_equal(),
                            "comparator masked exact presigned-URL mutation in entry {:?} at {}: {}",
                            entry.id,
                            target.pointer,
                            replacement,
                        );
                    }
                }
            }
        }

        // The captured StubStore entry has Azure shape. Exercise the same
        // anti-permissiveness property for every exact SigV4 component while
        // leaving its credential-bearing date/signature fields normalized.
        let sigv4_expected = json!({"url": SIGV4_RESPONSE_URL});
        for replacement in presigned_url_exact_mutations(SIGV4_RESPONSE_URL) {
            let sigv4_actual = json!({"url": replacement});
            let report = compare_responses(
                &sigv4_expected,
                &sigv4_actual,
                &EntryNormalization::default(),
            );
            prop_assert!(
                !report.is_equal(),
                "comparator masked exact SigV4 URL mutation: {sigv4_actual}",
            );
        }
    }
}
