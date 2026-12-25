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

/// Text a person can send, some of which only looks like a file.
fn words() -> impl Strategy<Value = String> {
    prop_oneof![
        "[ -~]{0,40}",
        "[a-z ]{1,20}".prop_map(|t| format!("data:text/plain;base64,{t}")),
        "[A-Za-z0-9]{8,40}".prop_map(|t| format!("data:image/png;base64,{t}")),
    ]
}

/// JSON, the texts in it, and the files in it.
type Sent = (Value, Vec<String>, Vec<String>);

fn sent(json: Value, texts: Vec<String>, files: Vec<String>) -> Sent {
    (json, texts, files)
}

/// Pieces under each other in one list.
fn joined(all: Vec<Sent>) -> Sent {
    let (mut list, mut texts, mut files) = (Vec::new(), Vec::new(), Vec::new());
    for (json, text, file) in all {
        list.push(json);
        texts.extend(text);
        files.extend(file);
    }
    sent(Value::Array(list), texts, files)
}

/// One part of a message.
fn part() -> impl Strategy<Value = Sent> {
    let data = || "[A-Za-z0-9]{8,60}";
    let phrase = || "[a-z]{1,8} [a-z ]{1,20}";
    let kinds = vec!["image", "audio", "video", "document", ""];
    prop_oneof![
        words().prop_map(|t| sent(json!({ "type": "text", "text": t }), vec![t], vec![])),
        // Something else in the place of a file is not one.
        phrase().prop_map(|t| {
            let url = format!("data:image/png;base64,{t}");
            let part = json!({ "type": "image_url", "image_url": { "url": url } });
            sent(part, vec![url], vec![])
        }),
        phrase().prop_map(|t| {
            let part = json!({ "type": "document", "data": { "type": "base64", "value": t } });
            sent(part, vec![t], vec![])
        }),
        // Text shaped like the client's own files, in a tool's arguments.
        data().prop_map(|t| {
            let value = json!({ "type": "base64", "value": t });
            sent(
                json!({ "function": { "arguments": value } }),
                vec![t],
                vec![],
            )
        }),
        (data(), prop::sample::select(kinds)).prop_map(|(file, kind)| {
            let mut part = json!({ "data": { "type": "base64", "value": file } });
            if !kind.is_empty() {
                part["type"] = json!(kind);
            }
            sent(part, vec![], vec![file])
        }),
        data().prop_map(|file| {
            let url = format!("data:image/png;base64,{file}");
            let part = json!({ "type": "image_url", "image_url": { "url": url } });
            sent(part, vec![], vec![file])
        }),
        data().prop_map(|file| {
            let data = format!("data:application/pdf;base64,{file}");
            let part = json!({ "type": "file", "file": { "filename": "a b", "file_data": data } });
            sent(part, vec!["a b".to_string()], vec![file])
        }),
        data().prop_map(|file| {
            let part = json!({ "type": "input_audio", "input_audio": { "data": file } });
            sent(part, vec![], vec![file])
        }),
        (words(), data()).prop_map(|(t, file)| {
            let image = json!({ "type": "image", "data": { "type": "base64", "value": file } });
            let part = json!({ "type": "toolresult", "id": "1",
                               "content": [{ "type": "text", "text": t }, image] });
            sent(part, vec![t], vec![file])
        }),
    ]
}

/// A request with its texts and its files.
fn request() -> impl Strategy<Value = Sent> {
    let content = prop_oneof![
        words().prop_map(|t| sent(json!(t), vec![t], vec![])),
        prop::collection::vec(part(), 0..4).prop_map(joined),
    ];
    let role = prop::sample::select(vec!["system", "user", "assistant", "tool", "developer"]);
    let message = (role, content).prop_map(|(role, (content, texts, files))| {
        sent(json!({ "role": role, "content": content }), texts, files)
    });
    prop::collection::vec(message, 0..5).prop_map(|all| {
        let (messages, texts, files) = joined(all);
        sent(json!({ "messages": messages }), texts, files)
    })
}

/// Every string in `value`.
fn strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => map.values().for_each(|v| strings(v, out)),
        Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
        Value::String(text) => out.push(text.clone()),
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
    /// other text is unchanged, text that only looks like a file included.
    /// Validates: Requirements 14.1, 14.3
    #[test]
    fn property_18_files_leave_and_text_stays((request, texts, files) in request()) {
        let mut recorded = request;
        without_files(&mut recorded);

        let mut kept = Vec::new();
        strings(&recorded, &mut kept);
        for text in &texts {
            prop_assert!(kept.contains(text), "lost {:?}", text);
        }
        for file in files.iter().filter(|file| !texts.iter().any(|t| t.contains(*file))) {
            prop_assert!(!kept.iter().any(|k| k.contains(file)), "kept {:?}", file);
        }
        let marks = recorded.to_string().matches("\"sha256_of_encoded\":").count();
        prop_assert_eq!(marks, files.len());
        // Doing it twice changes nothing more.
        let mut again = recorded.clone();
        without_files(&mut again);
        prop_assert_eq!(again, recorded);
    }

    /// Property 22: a check of a relayed request reads every text of every
    /// message, whatever role the message claims.
    /// Validates: Requirements 17.5
    #[test]
    fn property_22_a_relayed_request_is_checked_whole((request, texts, _files) in request()) {
        let mut recorded = request;
        without_files(&mut recorded);
        let read = checked_text(Place::Account(Uuid::nil()), &recorded);
        for text in &texts {
            prop_assert!(read.contains(text.as_str()), "not read: {:?}", text);
        }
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

/// A message that begins like a file is what the person said, not one of the
/// messages before it.
#[test]
fn text_that_looks_like_a_file_is_recorded_and_checked() {
    let said = "data:text/plain;base64,and then some words";
    let mut request = json!({ "messages": [
        {"role": "user", "content": "before"},
        {"role": "user", "content": [{"type": "text", "text": said}]},
    ]});
    let sent = request.clone();
    without_files(&mut request);
    assert_eq!(request, sent);
    assert_eq!(checked_text(Place::Workspace(Uuid::nil()), &request), said);
}

#[test]
fn a_relayed_answer_loses_its_files_only() {
    let mut answer = json!({ "choices": [{ "message": {
        "content": "data:image/png;base64,AAAA",
        "images": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}],
    }}]});
    without_files(&mut answer);
    let message = &answer["choices"][0]["message"];
    assert_eq!(message["content"], "data:image/png;base64,AAAA");
    assert_eq!(
        message["images"][0]["image_url"]["url"]["type"],
        "data:image/png"
    );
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
