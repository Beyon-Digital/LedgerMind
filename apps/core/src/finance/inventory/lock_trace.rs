//! A test-scoped record of the row locks a command takes.
//!
//! The lock order of a command that touches several documents and stock rows
//! is what keeps two such commands from deadlocking: the document being
//! processed first (its header, then its lines by `seq`), then the shared
//! entity profile, then every stock balance in sorted key order, then
//! reservations by id, and only then the posting bridge, whose journals take
//! the ledger's own locks. The lockers call [`note`] as they take a row; the
//! notes are recorded only inside [`capture`], a task-local scope a test opens
//! around one command, and are a no-op everywhere else.
//!
//! [`check_order`] is the rule, written once and applied to a captured trace.
//! A row the transaction already holds is locked again without waiting, so
//! only the first acquisition of each row counts: the per-line balance locks
//! inside a movement, which re-take rows the command locked up front, are
//! ignored by the check.

use std::cell::RefCell;
use std::future::Future;

use uuid::Uuid;

tokio::task_local! {
    static TRACE: RefCell<Vec<LockEvent>>;
}

/// One lock a command took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockEvent {
    /// The header of the document being processed (a sales order, a purchase
    /// order or a receipt).
    Header { table: &'static str, id: Uuid },
    /// One line of that document, locked in `seq` order.
    Line {
        table: &'static str,
        id: Uuid,
        seq: i32,
    },
    /// The entity profile, the aggregate every posting command shares.
    Profile { entity_id: Uuid },
    /// A stock balance.
    Balance {
        item_id: Uuid,
        warehouse_id: Uuid,
        location_id: Uuid,
    },
    /// A reservation.
    Reservation { id: Uuid },
    /// The posting bridge, entered to commit one journal.
    Journal,
}

impl LockEvent {
    /// The tier of the lock order the event belongs to.
    fn tier(&self) -> u8 {
        match self {
            Self::Header { .. } | Self::Line { .. } => 0,
            Self::Profile { .. } => 1,
            Self::Balance { .. } => 2,
            Self::Reservation { .. } => 3,
            Self::Journal => 4,
        }
    }
}

/// Record that the running command took a lock. Does nothing outside
/// [`capture`].
pub fn note(event: LockEvent) {
    let _ = TRACE.try_with(|trace| trace.borrow_mut().push(event));
}

/// Run `fut` and return its output with every lock it noted, in order. The
/// future must be awaited on this task (not spawned), because the record is
/// task-local.
pub async fn capture<F: Future>(fut: F) -> (F::Output, Vec<LockEvent>) {
    TRACE
        .scope(RefCell::new(Vec::new()), async {
            let out = fut.await;
            let events = TRACE.with(|trace| trace.borrow().clone());
            (out, events)
        })
        .await
}

/// Check a captured trace against the lock order. Every first acquisition must
/// be in a tier no earlier than the latest one so far; within the document
/// tier lines come in `seq` order, balances in ascending
/// (item, warehouse, location) order and reservations in ascending id order.
/// Locking a row again is allowed at any point.
pub fn check_order(events: &[LockEvent]) -> Result<(), String> {
    let mut seen: Vec<&LockEvent> = Vec::new();
    let mut latest: Option<&LockEvent> = None;
    let mut last_line: Option<(&'static str, i32)> = None;
    let mut last_balance: Option<(Uuid, Uuid, Uuid)> = None;
    let mut last_reservation: Option<Uuid> = None;
    for event in events {
        if !matches!(event, LockEvent::Journal) && seen.contains(&event) {
            continue;
        }
        if let Some(prior) = latest {
            if event.tier() < prior.tier() {
                return Err(format!("{event:?} was locked after {prior:?}"));
            }
        }
        match event {
            LockEvent::Line { table, seq, .. } => {
                if let Some((t, s)) = last_line {
                    if t == *table && *seq <= s {
                        return Err(format!("{event:?} was locked after line {s} of {t}"));
                    }
                }
                last_line = Some((table, *seq));
            }
            LockEvent::Balance {
                item_id,
                warehouse_id,
                location_id,
            } => {
                let key = (*item_id, *warehouse_id, *location_id);
                if last_balance.is_some_and(|prior| key <= prior) {
                    return Err(format!("{event:?} was locked out of key order"));
                }
                last_balance = Some(key);
            }
            LockEvent::Reservation { id } => {
                if last_reservation.is_some_and(|prior| *id <= prior) {
                    return Err(format!("{event:?} was locked out of id order"));
                }
                last_reservation = Some(*id);
            }
            // A document's lines count from 1 again under each header.
            LockEvent::Header { .. } => last_line = None,
            LockEvent::Profile { .. } | LockEvent::Journal => {}
        }
        seen.push(event);
        latest = Some(event);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn header() -> LockEvent {
        LockEvent::Header {
            table: "sales_orders",
            id: id(1),
        }
    }

    fn line(seq: i32) -> LockEvent {
        LockEvent::Line {
            table: "sales_order_lines",
            id: id(100 + u128::try_from(seq).unwrap()),
            seq,
        }
    }

    fn profile() -> LockEvent {
        LockEvent::Profile { entity_id: id(7) }
    }

    fn balance(item: u128) -> LockEvent {
        LockEvent::Balance {
            item_id: id(item),
            warehouse_id: id(50),
            location_id: id(60),
        }
    }

    #[test]
    fn notes_outside_a_capture_are_dropped() {
        note(profile());
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let ((), events) = rt.block_on(capture(async {
            note(profile());
            note(LockEvent::Journal);
        }));
        assert_eq!(events, vec![profile(), LockEvent::Journal]);
    }

    #[test]
    fn the_documented_order_passes_and_relocks_are_ignored() {
        let trace = vec![
            header(),
            line(1),
            line(2),
            profile(),
            balance(1),
            balance(2),
            LockEvent::Reservation { id: id(9) },
            LockEvent::Journal,
            balance(2),
            balance(1),
            LockEvent::Journal,
        ];
        assert_eq!(check_order(&trace), Ok(()));
    }

    #[test]
    fn a_lock_after_a_later_tier_is_refused() {
        for trace in [
            vec![profile(), header()],
            vec![header(), balance(1), profile()],
            vec![header(), LockEvent::Journal, balance(1)],
            vec![balance(1), LockEvent::Reservation { id: id(1) }, profile()],
        ] {
            assert!(check_order(&trace).is_err(), "{trace:?}");
        }
    }

    #[test]
    fn lines_count_from_one_again_under_each_header() {
        let second = LockEvent::Header {
            table: "sales_orders",
            id: id(2),
        };
        assert_eq!(
            check_order(&[header(), line(1), line(2), second.clone(), line(1)]),
            Ok(())
        );
        assert!(check_order(&[header(), line(1), second, line(3), line(2)]).is_err());
    }

    #[test]
    fn keys_ids_and_lines_must_ascend() {
        assert!(check_order(&[header(), line(2), line(1)]).is_err());
        assert!(check_order(&[header(), profile(), balance(2), balance(1)]).is_err());
        assert!(check_order(&[
            LockEvent::Reservation { id: id(5) },
            LockEvent::Reservation { id: id(4) },
        ])
        .is_err());
    }
}
