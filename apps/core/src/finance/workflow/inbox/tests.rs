use super::*;
use chrono::TimeZone;
use proptest::prelude::*;

fn at(micros: i64) -> DateTime<Utc> {
    // Around 2026-11-20, a few hundred days either side, to the microsecond.
    Utc.timestamp_micros(1_795_000_000_000_000 + micros)
        .single()
        .expect("a valid instant")
}

/// One step of a generated history: what the client sent, and the server's
/// clock when it arrived. `sent` is before, at or after `now`.
#[derive(Debug, Clone)]
struct Step {
    sent: i64,
    now: i64,
}

fn step() -> impl Strategy<Value = Step> {
    const DAY: i64 = 86_400_000_000;
    (-5 * DAY..5 * DAY, -2 * DAY..2 * DAY).prop_flat_map(|(now, offset)| {
        // `sent` relative to `now`: far past, near, equal, near future, far future.
        prop_oneof![
            Just(now + offset),
            Just(now),
            Just(now - 1),
            Just(now + 1),
            Just(now + 400 * DAY),
            Just(now - 400 * DAY),
        ]
        .prop_map(move |sent| Step { sent, now })
    })
}

// Property 27: Seen cursor. For generated sequences of `seen_through` values
// (past, future, equal) and server times, the stored value is
// `max(previous, min(sent, now))` at every step, never decreases and never
// exceeds the server time; the unseen count equals the Needs-you items created
// after it.
// Validates: Requirements 8.1, 8.2
proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn p27_the_seen_cursor_is_monotonic_and_never_past_the_server_clock(
        steps in prop::collection::vec(step(), 1..12),
        items in prop::collection::vec(-6i64 * 86_400_000_000..6i64 * 86_400_000_000, 0..16),
    ) {
        let mut stored: Option<DateTime<Utc>> = None;
        let mut high_water_now: Option<DateTime<Utc>> = None;
        for Step { sent, now } in steps {
            let (sent, now) = (at(sent), at(now));
            let next = advance(stored, sent, now);

            // The rule itself: max(previous, min(sent, now)).
            let expected = stored.map_or(sent.min(now), |p| p.max(sent.min(now)));
            prop_assert_eq!(next, expected);

            // Never decreases.
            if let Some(previous) = stored {
                prop_assert!(next >= previous, "moved back from {previous} to {next}");
            }
            // Never past the server's time at this step, unless an earlier step
            // already stored a later value (the server clock may itself step back).
            high_water_now = Some(high_water_now.map_or(now, |h| h.max(now)));
            prop_assert!(next <= high_water_now.expect("set above"));
            if stored.is_none_or(|p| p <= now) {
                prop_assert!(next <= now, "{next} is past the server time {now}");
            }
            // Idempotent: the same call again changes nothing.
            prop_assert_eq!(advance(Some(next), sent, now), next);

            stored = Some(next);
        }

        // The unseen count is exactly the items created after the cursor.
        let created: Vec<DateTime<Utc>> = items.iter().map(|m| at(*m)).collect();
        let by_hand = created.iter().filter(|c| stored.is_none_or(|s| **c > s)).count();
        prop_assert_eq!(unseen(&created, stored), by_hand);
        // No cursor: everything is new; a cursor at or after the newest: nothing is.
        prop_assert_eq!(unseen(&created, None), created.len());
        if let Some(newest) = created.iter().max() {
            prop_assert_eq!(unseen(&created, Some(*newest)), 0);
        }
    }
}

#[test]
fn a_cursor_never_moves_back_and_a_future_time_stops_at_now() {
    let now = at(1_000);
    assert_eq!(advance(None, at(500), now), at(500));
    assert_eq!(advance(None, at(5_000), now), now);
    assert_eq!(advance(Some(at(800)), at(500), now), at(800));
    assert_eq!(advance(Some(at(800)), at(900), now), at(900));
    assert_eq!(advance(Some(at(800)), at(900_000), now), now);
}

#[test]
fn the_pure_rule_agrees_with_timestamptz_resolution() {
    let sent = Utc
        .timestamp_nanos(1_795_000_000_123_456_789)
        .with_timezone(&Utc);
    let now = Utc
        .timestamp_nanos(1_795_000_000_123_456_999)
        .with_timezone(&Utc);
    // Both round to the same microsecond, so the stored cursor is that one.
    assert_eq!(advance(None, sent, now), advance(None, now, now));
    assert_eq!(unseen(&[sent], Some(now)), 0);
}

#[test]
fn nothing_arrived_after_a_cursor_at_the_newest_item() {
    let created = [at(1), at(2), at(3)];
    assert_eq!(unseen(&created, None), 3);
    assert_eq!(unseen(&created, Some(at(2))), 1);
    assert_eq!(unseen(&created, Some(at(3))), 0);
    assert_eq!(unseen(&[], None), 0);
}

#[test]
fn the_stored_value_is_clamped_in_sql_and_never_updates_backwards() {
    let source = include_str!("../inbox.rs");
    assert!(source.contains("LEAST($4::timestamptz, now())"));
    assert!(source.contains("WHERE LEAST(EXCLUDED.seen_through, now()) > nc.seen_through"));
}
