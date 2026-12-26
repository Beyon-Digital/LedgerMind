//! The rules that need no database. Storage, routes, the worker's steps and the
//! trigger are proved in `tests/enterprise_controls_db.rs`.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use proptest::prelude::*;
use proptest::sample::subsequence;

use super::zip::{crc32, csv_line, Zip};
use super::{api_keys, choose_capabilities, duties, exports, webhooks};
use crate::finance::authorization::roles::{
    capabilities_for, scopes_allow, scopes_for, Source, ALL_CAPABILITIES, EXTRA_SCOPES,
    NEVER_FOR_KEYS, OWNER_ONLY,
};
use crate::finance::commands::authority;
use crate::finance::copilot::act_gate::{excluded_reason, is_floor_operation};
use crate::firms::{custom_within, CLIENT_ROLES};
use crate::workspaces::members::default_scopes;
use crate::workspaces::OWNER_SCOPES;

fn text(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn some_capabilities() -> impl Strategy<Value = Vec<String>> {
    subsequence(ALL_CAPABILITIES.to_vec(), 0..=ALL_CAPABILITIES.len()).prop_map(|c| text(&c))
}

fn some_scopes() -> impl Strategy<Value = Vec<String>> {
    subsequence(OWNER_SCOPES.to_vec(), 0..=OWNER_SCOPES.len()).prop_map(|s| text(&s))
}

/// Every operation the platform knows.
fn operations() -> Vec<&'static str> {
    authority::operations().collect()
}

/// Read an archive back by its central directory.
fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let end = bytes.len() - 22;
    assert_eq!(u32_at(end), 0x0605_4B50);
    let (count, size) = (u16_at(end + 10), u32_at(end + 12) as usize);
    let mut at = u32_at(end + 16) as usize;
    assert_eq!(at + size, end);
    let mut files = Vec::new();
    for _ in 0..count {
        assert_eq!(u32_at(at), 0x0201_4B50);
        let (crc, length, name) = (u32_at(at + 16), u32_at(at + 24) as usize, u16_at(at + 28));
        let local = u32_at(at + 42) as usize;
        let title = &bytes[at + 46..at + 46 + name];
        at += 46 + name;
        assert_eq!(u32_at(local), 0x0403_4B50);
        assert_eq!(&bytes[local + 30..local + 30 + name], title);
        let start = local + 30 + name + u16_at(local + 28);
        let content = bytes[start..start + length].to_vec();
        assert_eq!(crc32(&content), crc);
        files.push((String::from_utf8(title.to_vec()).unwrap(), content));
    }
    assert_eq!(at, end);
    files
}

/// Read one CSV record back.
fn parse_line(line: &str) -> Vec<Option<String>> {
    let line = line.strip_suffix("\r\n").unwrap();
    let mut chars = line.chars().peekable();
    let mut fields = Vec::new();
    loop {
        let mut field = String::new();
        let quoted = chars.peek() == Some(&'"');
        if quoted {
            chars.next();
            while let Some(c) = chars.next() {
                if c != '"' {
                    field.push(c);
                } else if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    break;
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| *c != ',') {
                field.push(c);
            }
        }
        fields.push((quoted || !field.is_empty()).then_some(field));
        if chars.next().is_none() {
            return fields;
        }
    }
}

/// Where a vendor's money goes is a person's to say, whatever a key holds.
#[test]
fn no_key_says_where_money_goes() {
    for operation in [
        "banking.account.store_details",
        "commercial.bank_detail.store",
        "commercial.beneficiary.register",
        "commercial.beneficiary.revise",
    ] {
        assert!(authority::policy_for(operation).is_some(), "{operation}");
        assert_eq!(
            api_keys::refused(operation),
            Some("person_required"),
            "{operation}"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Property 1: a custom role gives exactly the chosen capabilities whose
    /// scopes are held, never one that is the owner's alone; and an owner can
    /// choose only what they hold.
    /// Validates: Requirements 1.2, 1.3
    #[test]
    fn property_1_a_custom_role_is_what_was_chosen(
        chosen in some_capabilities(),
        scopes in some_scopes(),
        held in some_capabilities(),
    ) {
        let given: BTreeSet<String> =
            Source::Custom(Some(chosen.clone())).capabilities(&scopes).into_iter().collect();
        let expected: BTreeSet<String> = chosen
            .iter()
            .filter(|c| !OWNER_ONLY.contains(&c.as_str()) && scopes_allow(c, &scopes))
            .cloned()
            .collect();
        prop_assert_eq!(given, expected);
        prop_assert!(Source::Custom(None).capabilities(&scopes).is_empty());

        let allowed = !chosen.is_empty()
            && chosen.iter().all(|c| held.contains(c) && !OWNER_ONLY.contains(&c.as_str()));
        match choose_capabilities(&chosen, &held, OWNER_ONLY) {
            Ok(list) => {
                prop_assert!(allowed);
                prop_assert_eq!(list, chosen);
            }
            Err(_) => prop_assert!(!allowed),
        }
    }

    /// Property 2: the scopes derived from a set of capabilities are enough for
    /// each of them, and `workspace:write` appears only when one needs it.
    /// Validates: Requirements 1.1
    #[test]
    fn property_2_derived_scopes_are_enough_and_no_more(chosen in some_capabilities()) {
        let scopes = scopes_for(&chosen);
        prop_assert!(chosen.iter().all(|c| scopes_allow(c, &scopes)));
        prop_assert!(scopes.iter().all(|s| OWNER_SCOPES.contains(&s.as_str())));
        let without: Vec<String> =
            scopes.iter().filter(|s| *s != "workspace:write").cloned().collect();
        let needed = chosen.iter().any(|c| !scopes_allow(c, &without));
        prop_assert_eq!(scopes.contains(&"workspace:write".to_string()), needed);
    }

    /// Property 3: a custom role is within a firm's ceiling exactly when its
    /// capabilities, and the scopes it adds, are among the ceiling role's.
    /// Validates: Requirements 1.7
    #[test]
    fn property_3_the_ceiling_is_containment(
        chosen in some_capabilities(),
        extra in subsequence(EXTRA_SCOPES.to_vec(), 0..=EXTRA_SCOPES.len()),
        highest in prop::sample::select(CLIENT_ROLES.to_vec()),
    ) {
        let scopes = default_scopes(highest);
        let ceiling = capabilities_for(highest, &scopes);
        let extra = text(&extra);
        prop_assert_eq!(
            custom_within(&chosen, &extra, highest),
            chosen.iter().all(|c| ceiling.contains(c)) && extra.iter().all(|s| scopes.contains(s))
        );
        prop_assert!(!custom_within(&chosen, &extra, "COMPANY_OWNER"));
    }

    /// Property 5: the duty report names exactly the rules whose capabilities
    /// are all held.
    /// Validates: Requirements 2.1
    #[test]
    fn property_5_duty_conflicts(held in some_capabilities()) {
        let found: Vec<&str> = duties::conflicts(&held).iter().map(|rule| rule.code).collect();
        for rule in duties::RULES {
            let both = rule.capabilities.iter().all(|c| held.contains(&c.to_string()));
            prop_assert_eq!(found.contains(&rule.code), both, "{}", rule.code);
        }
    }

    /// Property 6: no key can be given a capability that needs a person, and
    /// every floor, excluded or deciding operation is refused to a key.
    /// Validates: Requirements 4.2, 4.3, 4.4
    #[test]
    fn property_6_keys_never_stand_in_for_a_person(
        chosen in some_capabilities(),
        operation in prop::sample::select(operations()),
    ) {
        let given = Source::ApiKey(chosen.clone()).capabilities(&text(OWNER_SCOPES));
        prop_assert!(given.iter().all(|c| !NEVER_FOR_KEYS.contains(&c.as_str())));
        let everything = text(ALL_CAPABILITIES);
        if chosen.iter().any(|c| NEVER_FOR_KEYS.contains(&c.as_str())) {
            prop_assert!(choose_capabilities(&chosen, &everything, NEVER_FOR_KEYS).is_err());
        }
        let person = is_floor_operation(operation)
            || excluded_reason(operation).is_some()
            || operation.ends_with(".decide")
            || authority::PAYEE_OPERATIONS.contains(&operation)
            || operation.ends_with(".approve");
        if person {
            prop_assert_eq!(api_keys::refused(operation), Some("person_required"));
        }
        if api_keys::refused(operation).is_none() {
            prop_assert!(!authority::policy_for(operation).unwrap().capabilities.is_empty());
        }
    }

    /// Property 10: a key never gets more than its rate in any minute, and the
    /// wait it is told is enough and no longer than a minute.
    /// Validates: Requirements 4.7
    #[test]
    fn property_10_a_keys_rate(
        gaps in prop::collection::vec(0_u64..30_000, 1..80),
        rate in 1_usize..8,
    ) {
        let minute = Duration::from_secs(60);
        let start = Instant::now();
        let (mut at, mut window) = (Duration::ZERO, api_keys::Window::default());
        let mut admitted: Vec<Duration> = Vec::new();
        for gap in gaps {
            at += Duration::from_millis(gap);
            if let Err(wait) = window.admit(start + at, rate) {
                prop_assert!(wait > Duration::ZERO && wait <= minute);
                at += wait;
                prop_assert!(window.admit(start + at, rate).is_ok(), "the wait was enough");
            }
            admitted.push(at);
        }
        for (n, first) in admitted.iter().enumerate() {
            let within = admitted[n..].iter().filter(|a| **a - *first < minute).count();
            prop_assert!(within <= rate);
        }
    }

    /// Property 7: an archive gives back every file with its bytes, and a CSV
    /// record parses back to the same values once one leading `'` is taken off,
    /// missing apart from empty; no field of it would run as a formula, and an
    /// amount is written as it is.
    /// Validates: Requirements 3.2, 3.7
    #[test]
    fn property_7_files_read_back(
        files in prop::collection::btree_map(
            "[a-zA-Z0-9é_/.-]{1,40}", prop::collection::vec(any::<u8>(), 0..300), 0..12),
        fields in prop::collection::vec(prop::option::of(prop_oneof![
            "[ -~é\r\n\",]{0,20}",
            "[=+@'\t\r-][ -~]{0,12}",
            "-?[0-9]{1,12}\\.[0-9]{4}",
        ]), 1..8),
    ) {
        let mut zip = Zip::default();
        for (name, bytes) in &files {
            zip.add(name, bytes).unwrap();
        }
        let read = unzip(&zip.finish().unwrap());
        let expected: Vec<(String, Vec<u8>)> = files.into_iter().collect();
        prop_assert_eq!(read, expected);

        let line = csv_line(fields.iter().map(Option::as_deref));
        let written = parse_line(&line);
        for (cell, stored) in written.iter().zip(&fields) {
            let (Some(cell), Some(stored)) = (cell, stored) else { continue };
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            let unsigned = stored.strip_prefix('-').unwrap_or(stored);
            let (whole, rest) = unsigned.split_once('.').unwrap_or((unsigned, "0"));
            let amount = digits(whole) && digits(rest);
            prop_assert!(amount || !cell.starts_with(['=', '+', '-', '@', '\t', '\r']));
            prop_assert!(!amount || cell == stored);
        }
        let read: Vec<Option<String>> = written
            .into_iter()
            .map(|cell| cell.map(|c| c.strip_prefix('\'').map(str::to_string).unwrap_or(c)))
            .collect();
        prop_assert_eq!(read, fields);
    }

    /// Property 8: a signature holds for its own time, body and secret only.
    /// Validates: Requirements 5.3
    #[test]
    fn property_8_a_signature_is_of_one_message(
        secrets in ("[a-z]{1,8}", "[a-z]{1,8}"),
        times in (0_i64..5, 0_i64..5),
        bodies in ("[a-z.]{0,6}", "[a-z.]{0,6}"),
    ) {
        let one = webhooks::signature(&secrets.0, times.0, &bodies.0);
        let two = webhooks::signature(&secrets.1, times.1, &bodies.1);
        let same = secrets.0 == secrets.1 && times.0 == times.1 && bodies.0 == bodies.1;
        prop_assert_eq!(one == two, same);
    }

    /// Property 9: waits never shrink, and the eighth failure is the last.
    /// Validates: Requirements 5.4
    #[test]
    fn property_9_waits_grow_and_end(failures in 1_i32..40) {
        match webhooks::wait_after(failures) {
            Some(wait) => {
                prop_assert!(failures < 8);
                if let Some(next) = webhooks::wait_after(failures + 1) {
                    prop_assert!(next > wait);
                }
            }
            None => prop_assert!(failures >= 8),
        }
    }
}

#[test]
fn a_known_signature_and_checksum() {
    // printf '1700000000.{"id":"1"}' | openssl dgst -sha256 -hmac whsec_test
    assert_eq!(
        webhooks::signature("whsec_test", 1_700_000_000, r#"{"id":"1"}"#),
        "t=1700000000,v1=11bf4466ea17c3df3fd743af0b435368e16b7a05eb8eced85e8c4670767bdec5"
    );
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn an_unusable_rate_is_the_default() {
    for raw in [
        None,
        Some(""),
        Some("0"),
        Some("-1"),
        Some("6001"),
        Some("fast"),
    ] {
        assert_eq!(api_keys::rate_from(raw), 120, "{raw:?}");
    }
    assert_eq!(api_keys::rate_from(Some(" 30 ")), 30);
}

#[test]
fn every_event_is_caused_by_commands_that_exist() {
    let mut names = BTreeSet::new();
    let mut causes = BTreeSet::new();
    for event in webhooks::EVENTS {
        assert!(names.insert(event.name), "{} twice", event.name);
        for operation in event.operations {
            assert!(authority::policy_for(operation).is_some(), "{operation}");
            assert!(causes.insert(*operation), "{operation} causes two events");
        }
    }
}

#[test]
fn secrets_stay_out_of_an_export() {
    let column = |t: &str, c: &str, d: &str| (t.to_string(), c.to_string(), d.to_string());
    let (tables, hidden) = exports::plan(&[
        column("bank_detail_secrets", "ciphertext", "bytea"),
        column("parties", "id", "uuid"),
        column("parties", "name", "text"),
        column("provider_connections", "id", "uuid"),
        column(
            "provider_connections",
            "webhook_secret",
            "character varying",
        ),
        column("sealed_only", "blob", "bytea"),
    ]);
    assert_eq!(
        tables,
        [
            ("parties".to_string(), text(&["id", "name"])),
            ("provider_connections".to_string(), text(&["id"])),
        ]
    );
    assert_eq!(
        hidden,
        ["provider_connections.webhook_secret", "sealed_only.blob"]
    );
}
