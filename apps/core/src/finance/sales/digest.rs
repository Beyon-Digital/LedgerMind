//! Deterministic identities for the sales lane: the reviewed
//! `SHA-256(namespace\0key)[:16]` scheme, so a replay names the same rows and
//! no write consults fresh randomness.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let d = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&d[..16]);
    Uuid::from_bytes(bytes)
}

/// `sales_orders.sales_order_id`: one per create command.
pub fn order_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/sales/order/v1",
        &format!("{command_id}"),
    )
}

/// `sales_order_lines.sales_line_id`: per (order, line seq). A draft that is
/// edited replaces its lines under the same identities.
pub fn line_identity(order_id: &Uuid, seq: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/sales/order-line/v1",
        &format!("{order_id}:{seq}"),
    )
}

/// `sales_order_events.event_id`: per command and slot.
pub fn event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/sales/order-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// The order number a counter value renders as: `SO-000001`.
pub fn order_number(counter: i64) -> String {
    format!("SO-{counter:06}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_are_stable_and_distinct() {
        let command = Uuid::from_u128(42);
        assert_eq!(order_identity(&command), order_identity(&command));
        assert_ne!(
            order_identity(&command),
            order_identity(&Uuid::from_u128(43))
        );
        let order = order_identity(&command);
        assert_ne!(line_identity(&order, 1), line_identity(&order, 2));
        assert_ne!(
            event_identity(&command, "created"),
            event_identity(&command, "confirmed")
        );
    }

    #[test]
    fn order_numbers_are_zero_padded_and_grow_past_the_pad() {
        assert_eq!(order_number(1), "SO-000001");
        assert_eq!(order_number(123_456), "SO-123456");
        assert_eq!(order_number(1_234_567), "SO-1234567");
    }
}
