//! The rules that need no database. Storage, the routes, the relay and the
//! purge are proved in `tests-container/tests/ai_records.rs`.

use std::collections::BTreeMap;

use proptest::prelude::*;
use rust_decimal::Decimal;

use super::http::access;
use super::moderation::{accept, over, parse_threshold, read_scores, Checks, Direction};
use super::*;

fn key() -> SecretBox {
    SecretBox::from_base64(&keys::random_key()).unwrap()
}

fn place(kind: bool, owner: u128) -> Place {
    if kind {
        Place::Workspace(Uuid::from_u128(owner))
    } else {
        Place::Account(Uuid::from_u128(owner))
    }
}

/// JSON of the kind a request holds, with files among the text.
fn request() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        "[ -~]{0,40}".prop_map(Value::String),
        any::<i32>().prop_map(|n| json!(n)),
        "[A-Za-z0-9]{8,60}".prop_map(|data| json!({ "type": "base64", "value": data })),
        "[A-Za-z0-9]{8,60}".prop_map(|data| json!(format!("data:image/png;base64,{data}"))),
    ];
    leaf.prop_recursive(4, 40, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(Value::Array),
            prop::collection::btree_map("[a-z]{1,6}", inner, 0..5)
                .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

/// Every string of `value` that is not a file, and every file's contents.
fn texts(value: &Value, plain: &mut Vec<String>, files: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if map.get("type") == Some(&json!("base64")) {
                if let Some(Value::String(data)) = map.get("value") {
                    files.push(data.clone());
                    return;
                }
            }
            map.values().for_each(|v| texts(v, plain, files));
        }
        Value::Array(items) => items.iter().for_each(|v| texts(v, plain, files)),
        Value::String(text) => match text.strip_prefix("data:image/png;base64,") {
            Some(data) => files.push(data.to_string()),
            None => plain.push(text.clone()),
        },
        _ => {}
    }
}

fn mode() -> impl Strategy<Value = Option<Mode>> {
    prop::option::of(prop::sample::select(vec![
        Mode::Required,
        Mode::WhenPossible,
        Mode::Off,
    ]))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Property 16: a record opens only with its own workspace's key, its own id
    /// and its own side, and gives back exactly what was stored.
    /// Validates: Requirements 14.1, 14.4
    #[test]
    fn property_16_a_record_opens_only_as_itself(
        text in "\\PC{0,200}",
        kind in any::<bool>(),
        other_kind in any::<bool>(),
        owners in (0_u128..3, 0_u128..3),
        ids in (0_u128..3, 0_u128..3),
        answer in any::<bool>(),
        other_answer in any::<bool>(),
        other_key in any::<bool>(),
    ) {
        let side = |answer: bool| if answer { Side::Answer } else { Side::Request };
        let bound = aad(place(kind, owners.0), Uuid::from_u128(ids.0), side(answer));
        let tried = aad(place(other_kind, owners.1), Uuid::from_u128(ids.1), side(other_answer));
        let same = kind == other_kind
            && owners.0 == owners.1
            && ids.0 == ids.1
            && answer == other_answer;
        prop_assert_eq!(bound == tried, same);

        let mine = key();
        let sealed = mine.seal(&bound, &text).unwrap();
        let opened = if other_key {
            key().open(&tried, &sealed.ciphertext, &sealed.nonce)
        } else {
            mine.open(&tried, &sealed.ciphertext, &sealed.nonce)
        };
        prop_assert_eq!(opened.is_ok(), same && !other_key);
        if let Ok(opened) = opened {
            prop_assert_eq!(opened.expose(), text.as_str());
        }
    }

    /// Property 17: recording is skipped only when an operator chose so or no
    /// key was ever set up; with a broken key, or `required` and no key, calls
    /// are refused.
    /// Validates: Requirements 14.5, 14.6
    #[test]
    fn property_17_no_call_goes_unrecorded_by_accident(
        chosen in mode(),
        state in prop::sample::select(vec![KeyState::Ready, KeyState::Missing, KeyState::Broken]),
    ) {
        let decided = policy(chosen, state);
        if decided == Policy::Skip {
            prop_assert!(
                chosen == Some(Mode::Off)
                    || (state == KeyState::Missing && chosen != Some(Mode::Required))
            );
        }
        if state == KeyState::Broken && chosen != Some(Mode::Off) {
            prop_assert_eq!(decided, Policy::Refuse);
        }
        if state == KeyState::Missing && chosen == Some(Mode::Required) {
            prop_assert_eq!(decided, Policy::Refuse);
        }
        // Left alone with a working key, every call is recorded or refused.
        if state == KeyState::Ready && matches!(chosen, None | Some(Mode::Required)) {
            prop_assert_eq!(decided, Policy::Must);
        }
    }

    /// Property 18: after files are taken out, no file content remains and every
    /// other text is unchanged.
    /// Validates: Requirements 14.1, 14.3
    #[test]
    fn property_18_files_leave_and_text_stays(request in request()) {
        let (mut plain, mut files) = (Vec::new(), Vec::new());
        texts(&request, &mut plain, &mut files);
        let mut recorded = request.clone();
        without_files(&mut recorded);

        let (mut kept, mut left) = (Vec::new(), Vec::new());
        texts(&recorded, &mut kept, &mut left);
        prop_assert!(left.is_empty());
        for text in &plain {
            prop_assert!(kept.contains(text), "lost {:?}", text);
        }
        let marks = recorded.to_string().matches("sha256_of_encoded").count();
        prop_assert_eq!(marks, files.len());
        // Doing it twice changes nothing more.
        let mut again = recorded.clone();
        without_files(&mut again);
        prop_assert_eq!(again, recorded);
    }

    /// Property 19: the period used is never below the platform's minimum, and
    /// is the workspace's own when that is allowed.
    /// Validates: Requirements 15.1, 15.2
    #[test]
    fn property_19_retention(
        kept in prop::option::of(-5_i64..40_000),
        least in prop::option::of(-5_i64..40_000),
        own in prop::option::of(1_i64..40_000),
    ) {
        let mut stored = serde_json::Map::new();
        if let Some(days) = kept {
            stored.insert("retention_days".into(), json!(days));
        }
        if let Some(days) = least {
            stored.insert("min_retention_days".into(), json!(days));
        }
        let choice = choice_from(Some(&Value::Object(stored)));
        let days = retention_days(&choice, own);
        prop_assert!(days >= choice.min_retention_days && days <= MAX_RETENTION_DAYS);
        match own {
            None => prop_assert_eq!(days, choice.retention_days),
            Some(own) if (choice.min_retention_days..=MAX_RETENTION_DAYS).contains(&own) => {
                prop_assert_eq!(days, own);
            }
            Some(_) => {}
        }
    }

    /// Property 20: a person sees another person's record exactly when their
    /// role is owner or external auditor.
    /// Validates: Requirements 16.1
    #[test]
    fn property_20_who_sees_everyone(
        role in prop_oneof![
            prop::sample::select(vec![
                "COMPANY_OWNER", "FINANCE_MANAGER", "DATA_ENTRY", "EXTERNAL_AUDITOR",
                "CA_PARTNER", "SYSTEM_ADMIN", "", "company_owner",
            ]).prop_map(str::to_string),
            "[A-Z_]{0,20}",
        ],
    ) {
        let access = access(&role);
        prop_assert_eq!(access.everyone, role == "COMPANY_OWNER" || role == "EXTERNAL_AUDITOR");
        prop_assert_eq!(access.owner, role == "COMPANY_OWNER");
    }

    /// Property 21: a check flags exactly the categories that have a threshold
    /// and a score at or above it.
    /// Validates: Requirements 17.2
    #[test]
    fn property_21_what_counts(
        scores in prop::collection::btree_map("[a-e]", 0_i64..=1_000, 0..5),
        limits in prop::collection::btree_map("[a-e]", 0_i64..=1_000, 0..5),
    ) {
        let decimals = |map: &BTreeMap<String, i64>| -> BTreeMap<String, Decimal> {
            map.iter().map(|(name, n)| (name.clone(), Decimal::new(*n, 3))).collect()
        };
        let flagged = over(&decimals(&scores), &decimals(&limits));
        let mut names: Vec<&str> = flagged.iter().map(|(name, _)| name.as_str()).collect();
        names.sort_unstable();
        let expected: Vec<&str> = scores
            .iter()
            .filter(|(name, score)| limits.get(*name).is_some_and(|limit| score >= &limit))
            .map(|(name, _)| name.as_str())
            .collect();
        prop_assert_eq!(names, expected);
        prop_assert!(flagged.windows(2).all(|pair| pair[0].1 >= pair[1].1));
    }
}

#[test]
fn a_data_key_survives_only_its_own_seal() {
    let master = key();
    let owner = Uuid::from_u128(7);
    let sealed = keys::seal_new(&master, "WORKSPACE", owner).unwrap();
    let open = |master: &SecretBox, kind: &str, owner| {
        keys::open_sealed(master, kind, owner, &sealed.ciphertext, &sealed.nonce).is_ok()
    };
    assert!(open(&master, "WORKSPACE", owner));
    assert!(!open(&master, "ACCOUNT", owner));
    assert!(!open(&master, "WORKSPACE", Uuid::from_u128(8)));
    assert!(!open(&key(), "WORKSPACE", owner));
}

#[test]
fn the_last_words_are_the_persons_own() {
    let messages = json!([
        {"role": "user", "content": [{"type": "text", "text": "first"}]},
        {"role": "assistant", "content": [{"text": "an answer"}]},
        {"role": "user", "content": [{"type": "text", "text": "second"}]},
        {"role": "user", "content": [{"type": "toolresult", "id": "1", "text": "a report"}]},
    ]);
    assert_eq!(last_words(&messages), "second");
    // The relay's shape: content as a plain string.
    let messages =
        json!([{"role": "system", "content": "rules"}, {"role": "user", "content": "hi"}]);
    assert_eq!(last_words(&messages), "hi");
    assert_eq!(last_words(&Value::Null), "");
}

#[test]
fn a_callers_first_refusal_is_the_one_told() {
    let caller = Caller::new(Uuid::nil(), None, "chat");
    let shared = caller.clone();
    assert_eq!(caller.refused(), None);
    shared.refuse(Refusal::PersonBlocked);
    shared.refuse(Refusal::NotRecorded);
    assert_eq!(caller.refused(), Some(Refusal::PersonBlocked));
}

#[test]
fn scores_are_read_whole_or_not_at_all() {
    let answer = json!({"results": [
        {"category_scores": {"violence": 0.91, "hate": 1.2345678901234567e-15}},
        {"category_scores": {"violence": 0.2, "hate": 0.4}},
    ]});
    let scores = read_scores(&answer, 2).unwrap();
    assert_eq!(scores["violence"], Decimal::new(91, 2));
    assert_eq!(scores["hate"], Decimal::new(4, 1));
    // A piece nobody scored is not a clean piece.
    assert!(read_scores(&answer, 3).is_none());
    assert!(read_scores(&json!({"error": "no"}), 1).is_none());
}

#[test]
fn check_settings_are_taken_whole_and_strictly() {
    let limits = |value: &str| BTreeMap::from([("violence".to_string(), value.to_string())]);
    let checks = accept("flag", "block", &limits("0.50"), None).unwrap();
    assert_eq!(
        (checks.prompt, checks.answer),
        (Direction::Flag, Direction::Block)
    );
    assert_eq!(Checks::from_value(Some(&checks.json())), checks);
    assert_eq!(checks.json()["thresholds"]["violence"], "0.5");
    for (prompt, value) in [
        ("on", "0.5"),
        ("flag", "1.1"),
        ("flag", "-0.1"),
        ("flag", ""),
    ] {
        assert!(
            accept(prompt, "off", &limits(value), None).is_err(),
            "{prompt} {value}"
        );
    }
    // Turned on with nothing to compare against, it would never find anything.
    assert!(accept("block", "off", &BTreeMap::new(), None).is_err());
    assert!(accept("off", "off", &BTreeMap::new(), None).is_ok());
    assert_eq!(Checks::from_value(None).prompt, Direction::Off);
    assert_eq!(parse_threshold("1e-1"), None);
}
