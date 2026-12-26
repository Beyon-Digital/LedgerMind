//! Sealed bank details for suites that register payees: a payee may only show the
//! account sealed behind it, so each needs a real vault row.

#![allow(dead_code)]

use core_lib::admin::crypto::SecretBox;
use core_lib::finance::vault::{self, BankDetailsInput};
use uuid::Uuid;

/// 32 zero bytes: a test key.
const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// The vault reference this suite uses for `name`.
pub fn reference(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u128, |hash, byte| {
        (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_01b3_0000_0000_01b3)
    });
    format!("{}{hash:032x}", vault::REF_PREFIX)
}

/// One sealed account for each `(name, last four digits)`, as SQL for the
/// workspace's schema. Also sets the vault key; every suite sets the same one.
pub fn setup(entity: Uuid, accounts: &[(&str, &str)]) -> String {
    std::env::set_var(vault::VAULT_KEY_ENV, KEY);
    let key = SecretBox::from_base64(KEY).expect("a test key");
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let mut sql = String::new();
    for (name, tail) in accounts {
        let secret_ref = reference(name);
        let input = BankDetailsInput {
            account_number: format!("50100000{tail}"),
            routing_code: None,
            account_holder: None,
        };
        let (sealed, display) = vault::seal(&key, entity, &secret_ref, &input).expect("seals");
        sql.push_str(&format!(
            "INSERT INTO bank_detail_secrets \
             (secret_ref, entity_id, ciphertext, nonce, account_display, created_by) \
             VALUES ('{secret_ref}', '{entity}', '\\x{}', '\\x{}', '{display}', '{entity}');",
            hex(&sealed.ciphertext),
            hex(&sealed.nonce),
        ));
    }
    sql
}
