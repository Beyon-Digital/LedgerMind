//! Tenant bank-detail vault (usable-core decision 1: "store in LedgerMind").
//!
//! A beneficiary row never holds an account number: it holds a masked display
//! and an opaque `secret_ref`. This module owns what sits behind the reference.
//!
//! Design rules:
//! * The raw account number NEVER enters the v2 command pipeline. Command
//!   envelopes, receipts, effects and audit rows persist their payload or its
//!   digest, so the number travels only through the dedicated vault route, is
//!   sealed (AES-256-GCM, key from `FINANCE_SECRETS_KEY`) and is stored as
//!   ciphertext in the tenant schema.
//! * The ciphertext is bound to `(entity_id, secret_ref)` as associated data, so
//!   a row copied to another entity or reference fails authentication.
//! * Nothing here logs plaintext. There is deliberately no route that reveals a
//!   stored number; [`opened`] exists for the payment-file writer
//!   (`finance::payment_runs`) and for preparing a payment, which keeps only the
//!   name the file will state.
//! * The masked display on a payee is always the one sealed with the number: see
//!   [`problem_of`], asked when a payee is saved and each time money moves.
//! * The capability report marks the store operation unavailable, with a reason
//!   (`vault_not_configured` or `vault_key_invalid`), unless the key is usable;
//!   with no usable key, storing fails closed with `FEATURE_UNAVAILABLE`.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::admin::crypto::{Sealed, SecretBox, SecretString, SecretsError};

/// Environment variable holding the 32-byte base64 vault key.
pub const VAULT_KEY_ENV: &str = "FINANCE_SECRETS_KEY";
/// Prefix of every vault reference, so a reference is recognisable and a
/// foreign or hand-typed `secret_ref` can be told apart.
pub const REF_PREFIX: &str = "bds_";

/// What the caller supplies. `routing_code` is the bank/branch identifier for
/// the account's country (IFSC, sort code, SWIFT/BIC, ABA); it is optional
/// because some payment rails need only the account number.
#[derive(Clone, Deserialize)]
pub struct BankDetailsInput {
    pub account_number: String,
    #[serde(default)]
    pub routing_code: Option<String>,
    #[serde(default)]
    pub account_holder: Option<String>,
}

impl std::fmt::Debug for BankDetailsInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BankDetailsInput([redacted])")
    }
}

/// The plaintext that is sealed (serialised as JSON).
#[derive(Serialize, Deserialize)]
pub struct StoredDetails {
    pub account_number: String,
    pub routing_code: Option<String>,
    pub account_holder: Option<String>,
}

impl std::fmt::Debug for StoredDetails {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StoredDetails([redacted])")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    /// The submitted details are malformed; `field` names the input.
    Invalid {
        field: &'static str,
        reason: &'static str,
    },
    /// No vault key is configured (or it is unusable).
    NotConfigured,
    /// Sealing or opening failed (wrong key, tampered row, wrong entity).
    Crypto,
}

impl From<SecretsError> for VaultError {
    fn from(e: SecretsError) -> Self {
        match e {
            SecretsError::NotConfigured | SecretsError::BadKey(_) => VaultError::NotConfigured,
            SecretsError::Seal | SecretsError::Open => VaultError::Crypto,
        }
    }
}

/// Load the vault key. `Ok(None)` means "not configured", which the route
/// reports as unavailable rather than failing startup.
pub fn secret_box_from_env() -> Result<Option<SecretBox>, VaultError> {
    match std::env::var(VAULT_KEY_ENV) {
        Ok(raw) if !raw.trim().is_empty() => Ok(Some(SecretBox::from_base64(&raw)?)),
        _ => Ok(None),
    }
}

/// Whether the vault can seal bank details right now, told apart so a person
/// can be shown the real reason: no key at all, or a key that cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultReadiness {
    Ready,
    NotConfigured,
    KeyInvalid,
}

impl VaultReadiness {
    /// The capability-report reason, `None` when ready.
    pub fn reason(self) -> Option<&'static str> {
        match self {
            VaultReadiness::Ready => None,
            VaultReadiness::NotConfigured => Some("vault_not_configured"),
            VaultReadiness::KeyInvalid => Some("vault_key_invalid"),
        }
    }
}

/// Readiness from a raw key value: absent or blank is not configured, a value
/// that is not a 32-byte base64 key is invalid, anything else is ready.
pub fn readiness_from(raw: Option<&str>) -> VaultReadiness {
    match raw.map(str::trim).filter(|r| !r.is_empty()) {
        None => VaultReadiness::NotConfigured,
        Some(raw) => match SecretBox::from_base64(raw) {
            Ok(_) => VaultReadiness::Ready,
            Err(_) => VaultReadiness::KeyInvalid,
        },
    }
}

/// The operations that cannot work without a usable vault key: the capability
/// report says so before a person tries.
pub fn needs_key(operation: &str) -> bool {
    use crate::finance::payment_runs::{OP_DOWNLOAD, OP_EXPORT, OP_STORE_DETAILS};
    [STORE_OPERATION, OP_STORE_DETAILS, OP_EXPORT, OP_DOWNLOAD].contains(&operation)
}

/// Readiness from the process environment.
pub fn readiness() -> VaultReadiness {
    readiness_from(std::env::var(VAULT_KEY_ENV).ok().as_deref())
}

/// A new opaque reference.
pub fn new_secret_ref() -> String {
    format!("{REF_PREFIX}{}", Uuid::new_v4().simple())
}

/// True when `value` has the shape of a reference this module issues.
pub fn is_vault_ref(value: &str) -> bool {
    value.len() == REF_PREFIX.len() + 32
        && value.starts_with(REF_PREFIX)
        && value[REF_PREFIX.len()..]
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Associated data binding a ciphertext to its entity and reference.
pub fn aad(entity_id: Uuid, secret_ref: &str) -> Vec<u8> {
    format!("ledgermind/bank-detail/v1\0{entity_id}\0{secret_ref}").into_bytes()
}

/// Normalise an account number: strip spaces and hyphens, upper-case letters.
/// Accepts a national account number (5 to 20 digits) or an IBAN-shaped value
/// (two letters, two digits, then 11 to 30 letters or digits, 15 to 34 total).
/// It checks shape only; whether the account exists is the bank's concern.
pub fn normalize_account(raw: &str) -> Result<String, VaultError> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let bad = |reason| VaultError::Invalid {
        field: "account_number",
        reason,
    };
    if cleaned.is_empty() {
        return Err(bad("required"));
    }
    if !cleaned.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(bad("letters_and_digits_only"));
    }
    let all_digits = cleaned.chars().all(|c| c.is_ascii_digit());
    if all_digits {
        return if (5..=20).contains(&cleaned.len()) {
            Ok(cleaned)
        } else {
            Err(bad("digits_5_to_20"))
        };
    }
    let b = cleaned.as_bytes();
    let iban_shape = (15..=34).contains(&cleaned.len())
        && b[0].is_ascii_alphabetic()
        && b[1].is_ascii_alphabetic()
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit();
    if iban_shape {
        Ok(cleaned)
    } else {
        Err(bad("not_an_account_number"))
    }
}

/// Normalise an optional routing code (IFSC, sort code, SWIFT, ABA).
pub fn normalize_routing(raw: Option<&str>) -> Result<Option<String>, VaultError> {
    let Some(raw) = raw else { return Ok(None) };
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.is_empty() {
        return Ok(None);
    }
    if cleaned.len() > 16 || !cleaned.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(VaultError::Invalid {
            field: "routing_code",
            reason: "letters_and_digits_up_to_16",
        });
    }
    Ok(Some(cleaned))
}

/// The masked display stored on the beneficiary row. It always contains `*`
/// (the beneficiary command rejects a display without one) and shows at most
/// the last four characters, and none when the number is shorter than eight.
pub fn mask(account: &str) -> String {
    let chars: Vec<char> = account.chars().collect();
    if chars.len() < 8 {
        return "****".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("****{tail}")
}

/// Validate, normalise and seal the details for `(entity_id, secret_ref)`.
pub fn seal(
    key: &SecretBox,
    entity_id: Uuid,
    secret_ref: &str,
    input: &BankDetailsInput,
) -> Result<(Sealed, String), VaultError> {
    let account = normalize_account(&input.account_number)?;
    let routing = normalize_routing(input.routing_code.as_deref())?;
    let holder = input
        .account_holder
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_string);
    if holder.as_deref().is_some_and(|h| h.chars().count() > 120) {
        return Err(VaultError::Invalid {
            field: "account_holder",
            reason: "too_long",
        });
    }
    let display = mask(&account);
    let plaintext = serde_json::to_string(&StoredDetails {
        account_number: account,
        routing_code: routing,
        account_holder: holder,
    })
    .map_err(|_| VaultError::Crypto)?;
    let sealed = key.seal(&aad(entity_id, secret_ref), &plaintext)?;
    Ok((sealed, display))
}

/// Open stored details; use [`opened`], which reads the row.
pub fn open(
    key: &SecretBox,
    entity_id: Uuid,
    secret_ref: &str,
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<(SecretString, StoredDetails), VaultError> {
    let plaintext = key.open(&aad(entity_id, secret_ref), ciphertext, nonce)?;
    let details: StoredDetails =
        serde_json::from_str(plaintext.expose()).map_err(|_| VaultError::Crypto)?;
    Ok((plaintext, details))
}

// ---------------------------------------------------------------------------
// what a payee row may say about its sealed details
// ---------------------------------------------------------------------------

/// The payee points at nothing sealed in this workspace.
pub const NOT_IN_VAULT: &str = "payee_details_not_in_vault";
/// The payee shows another account than the one sealed behind it.
pub const ACCOUNT_MISMATCH: &str = "payee_account_mismatch";
/// The payment was prepared before the payee's name was shown to approvers.
pub const NAME_NOT_SHOWN: &str = "payee_name_not_shown";
/// The file would state another name than the approver was shown.
pub const NAME_CHANGED: &str = "payee_name_changed";

/// The masked account sealed behind `secret_ref` in this workspace.
pub async fn sealed_display(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Uuid,
    secret_ref: &str,
) -> Result<Option<String>, sea_orm::DbErr> {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    tx.query_one(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT account_display FROM bank_detail_secrets \
         WHERE secret_ref = $1 AND entity_id = $2::uuid AND retired_at IS NULL",
        [secret_ref.into(), entity_id.to_string().into()],
    ))
    .await?
    .map(|row| row.try_get("", "account_display"))
    .transpose()
}

/// Why a payee showing `account_display` may not be paid through `secret_ref`;
/// `None` when it shows the sealed account.
pub async fn problem_of(
    tx: &sea_orm::DatabaseTransaction,
    entity_id: Uuid,
    secret_ref: &str,
    account_display: &str,
) -> Result<Option<&'static str>, sea_orm::DbErr> {
    Ok(match sealed_display(tx, entity_id, secret_ref).await? {
        None => Some(NOT_IN_VAULT),
        Some(sealed) if sealed != account_display => Some(ACCOUNT_MISMATCH),
        Some(_) => None,
    })
}

/// The vault key, or the refusal a command answers without one.
pub fn required_key() -> Result<SecretBox, crate::finance::commands::CommandError> {
    use crate::finance::commands::CommandError;
    match secret_box_from_env() {
        Ok(Some(key)) => Ok(key),
        Ok(None) | Err(VaultError::NotConfigured) => {
            Err(CommandError::feature_unavailable("bank_detail_vault"))
        }
        Err(_) => Err(CommandError::dependency("bank_detail_vault_key_invalid")),
    }
}

/// Read and open sealed details. What it returns must not leave the caller,
/// except the number in a payment file and the name in a payment's preview.
pub async fn opened(
    tx: &sea_orm::DatabaseTransaction,
    key: &SecretBox,
    entity_id: Uuid,
    secret_ref: &str,
) -> Result<StoredDetails, crate::finance::commands::CommandError> {
    use crate::finance::commands::CommandError;
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT ciphertext, nonce FROM bank_detail_secrets \
             WHERE secret_ref = $1 AND entity_id = $2::uuid",
            [secret_ref.into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::dependency("bank_detail_missing"))?;
    let bytes = |column: &str| -> Result<Vec<u8>, CommandError> {
        row.try_get("", column).map_err(CommandError::storage)
    };
    open(
        key,
        entity_id,
        secret_ref,
        &bytes("ciphertext")?,
        &bytes("nonce")?,
    )
    .map(|(_, details)| details)
    .map_err(|_| CommandError::dependency("bank_detail_vault_crypto"))
}

/// The name a payment file states: the holder sealed with the account, else the
/// vendor's own name.
pub fn name_in_file(details: &StoredDetails, vendor_name: &str) -> String {
    details
        .account_holder
        .clone()
        .unwrap_or_else(|| vendor_name.to_string())
}

/// Whether two names differ by more than case, spaces and punctuation.
pub fn names_differ(a: &str, b: &str) -> bool {
    let plain = |name: &str| -> String {
        name.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    plain(a) != plain(b)
}

// ---------------------------------------------------------------------------
// storage — `commercial.bank_detail.store`
// ---------------------------------------------------------------------------

/// The command that stores sealed details and returns `{secret_ref,
/// account_display}`. Capability `party:write`.
pub const STORE_OPERATION: &str = "commercial.bank_detail.store";

/// Fingerprint of the normalised details, safe to keep in the command payload.
/// It makes a retry with the SAME idempotency key but DIFFERENT details a
/// conflict instead of silently returning the first reference.
pub(crate) fn details_fingerprint(
    key: &SecretBox,
    input: &BankDetailsInput,
) -> Result<String, VaultError> {
    let account = normalize_account(&input.account_number)?;
    let routing = normalize_routing(input.routing_code.as_deref())?.unwrap_or_default();
    Ok(key.fingerprint(b"bank-details", format!("{account}\0{routing}").as_bytes()))
}

/// Store sealed bank details for the caller's entity.
///
/// The envelope payload carries only the fingerprint, so the account number is
/// never written to the command receipt, effects or audit trail; a replay
/// returns the recorded `{secret_ref, account_display}` without re-running the
/// seal. The number lives in this function's closure and in the sealed row.
pub async fn store(
    registry: &crate::db::DbRegistry,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    idempotency_key: &str,
    input: BankDetailsInput,
) -> Result<crate::finance::commands::Execution, crate::finance::commands::CommandError> {
    use crate::finance::commands::envelope::CommandEnvelope;
    use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
    use crate::finance::commands::{uow, CommandError};

    if !ctx.has_capability(crate::finance::authorization::capability::PARTY_WRITE) {
        return Err(CommandError::forbidden("capability:party:write"));
    }
    let key = required_key()?;
    let fingerprint = details_fingerprint(&key, &input).map_err(invalid)?;
    let env = CommandEnvelope {
        command_type: STORE_OPERATION.into(),
        contract_version: 1,
        idempotency_key: idempotency_key.into(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload: serde_json::json!({ "details_fingerprint": fingerprint }),
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let key = match secret_box_from_env() {
                Ok(Some(key)) => key,
                _ => return Err(CommandError::dependency("bank_detail_vault_key_invalid")),
            };
            let secret_ref = new_secret_ref();
            let display = insert_sealed(tx, &inv, &key, &secret_ref, &input).await?;
            Ok(uow::succeeded(
                serde_json::json!({ "secret_ref": secret_ref, "account_display": display }),
                vec![BusinessId {
                    kind: "bank_detail_secret".into(),
                    id: secret_ref.clone(),
                }],
                vec![NewEffect {
                    effect_kind: "BANK_DETAIL_SECRET".into(),
                    effect_key: format!("bank-detail:{secret_ref}"),
                    target_book_id: None,
                    target: Some(secret_ref.clone()),
                    request_digest: None,
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(secret_ref),
                }],
            ))
        })
    })
    .await
}

/// Seal details under a new reference inside a command's transaction, and
/// return the masked display.
pub(crate) async fn insert_sealed(
    tx: &sea_orm::DatabaseTransaction,
    inv: &crate::finance::commands::uow::Invocation,
    key: &SecretBox,
    secret_ref: &str,
    input: &BankDetailsInput,
) -> Result<String, crate::finance::commands::CommandError> {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let entity_id = inv.context.entity_id();
    let (sealed, display) = seal(key, entity_id, secret_ref, input).map_err(invalid)?;
    tx.execute(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "INSERT INTO bank_detail_secrets \
         (secret_ref, entity_id, ciphertext, nonce, account_display, created_by) \
         VALUES ($1, $2::uuid, $3, $4, $5, $6::uuid)",
        [
            secret_ref.into(),
            entity_id.to_string().into(),
            sealed.ciphertext.into(),
            sealed.nonce.into(),
            display.clone().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await?;
    Ok(display)
}

pub(crate) fn invalid(e: VaultError) -> crate::finance::commands::CommandError {
    use crate::finance::commands::CommandError;
    match e {
        VaultError::Invalid { field, reason } => {
            CommandError::forbidden(format!("{field}:{reason}"))
        }
        VaultError::NotConfigured => CommandError::feature_unavailable("bank_detail_vault"),
        VaultError::Crypto => CommandError::dependency("bank_detail_vault_crypto"),
    }
}

#[cfg(test)]
mod readiness_tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    #[test]
    fn readiness_is_told_apart_without_touching_the_environment() {
        assert_eq!(readiness_from(None), VaultReadiness::NotConfigured);
        assert_eq!(readiness_from(Some("")), VaultReadiness::NotConfigured);
        assert_eq!(readiness_from(Some("   ")), VaultReadiness::NotConfigured);
        assert_eq!(
            readiness_from(Some("not base64!!")),
            VaultReadiness::KeyInvalid
        );
        assert_eq!(
            readiness_from(Some(&STANDARD.encode([1u8; 16]))),
            VaultReadiness::KeyInvalid
        );
        assert_eq!(
            readiness_from(Some(&STANDARD.encode([9u8; 32]))),
            VaultReadiness::Ready
        );
        assert_eq!(VaultReadiness::Ready.reason(), None);
        assert_eq!(
            VaultReadiness::NotConfigured.reason(),
            Some("vault_not_configured")
        );
        assert_eq!(
            VaultReadiness::KeyInvalid.reason(),
            Some("vault_key_invalid")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    fn key() -> SecretBox {
        SecretBox::from_base64(&STANDARD.encode([9u8; 32])).expect("32-byte key")
    }

    fn input(account: &str) -> BankDetailsInput {
        BankDetailsInput {
            account_number: account.into(),
            routing_code: Some("hdfc 0001234".into()),
            account_holder: Some("  Acme Supplies  ".into()),
        }
    }

    #[test]
    fn the_file_states_the_holder_and_only_a_real_difference_is_one() {
        let mut details = StoredDetails {
            account_number: "1234567890".into(),
            routing_code: None,
            account_holder: Some("Someone Else".into()),
        };
        assert_eq!(name_in_file(&details, "Acme"), "Someone Else");
        assert!(names_differ("Someone Else", "Acme"));
        details.account_holder = None;
        assert_eq!(name_in_file(&details, "Acme"), "Acme");
        assert!(!names_differ("ACME Supplies Ltd.", "Acme  Supplies, Ltd"));
        assert!(names_differ("Acme Supplies", "Acme Supply"));
    }

    #[test]
    fn normalises_national_numbers_and_ibans() {
        assert_eq!(normalize_account("1234 5678-90").unwrap(), "1234567890");
        assert_eq!(
            normalize_account("gb29 nwbk 6016 1331 9268 19").unwrap(),
            "GB29NWBK60161331926819"
        );
    }

    #[test]
    fn rejects_malformed_numbers() {
        for bad in [
            "",
            "   ",
            "1234",
            "123456789012345678901",
            "12 34 ab",
            "AB-CD",
            "12#4567",
        ] {
            assert!(
                normalize_account(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn mask_always_contains_a_star_and_hides_all_but_four() {
        assert_eq!(mask("1234567890"), "****7890");
        assert_eq!(mask("1234567"), "****");
        assert!(mask("GB29NWBK60161331926819").contains('*'));
        assert!(!mask("1234567890").contains("123456"));
    }

    #[test]
    fn routing_is_optional_and_bounded() {
        assert_eq!(normalize_routing(None).unwrap(), None);
        assert_eq!(normalize_routing(Some("  ")).unwrap(), None);
        assert_eq!(
            normalize_routing(Some("hdfc 0001234")).unwrap().as_deref(),
            Some("HDFC0001234")
        );
        assert!(normalize_routing(Some("12345678901234567")).is_err());
        assert!(normalize_routing(Some("ab#cd")).is_err());
    }

    #[test]
    fn references_have_a_checkable_shape() {
        let r = new_secret_ref();
        assert!(is_vault_ref(&r));
        assert!(!is_vault_ref("bds_short"));
        assert!(!is_vault_ref("xyz_00000000000000000000000000000000"));
        assert!(!is_vault_ref(&r.to_uppercase()));
    }

    #[test]
    fn seals_and_opens_round_trip_without_leaking_the_number() {
        let entity = Uuid::new_v4();
        let secret_ref = new_secret_ref();
        let (sealed, display) = seal(&key(), entity, &secret_ref, &input("1234567890")).unwrap();
        assert_eq!(display, "****7890");
        assert!(!String::from_utf8_lossy(&sealed.ciphertext).contains("1234567890"));
        let (_, details) = open(
            &key(),
            entity,
            &secret_ref,
            &sealed.ciphertext,
            &sealed.nonce,
        )
        .unwrap();
        assert_eq!(details.account_number, "1234567890");
        assert_eq!(details.routing_code.as_deref(), Some("HDFC0001234"));
        assert_eq!(details.account_holder.as_deref(), Some("Acme Supplies"));
    }

    #[test]
    fn a_ciphertext_is_bound_to_its_entity_and_reference() {
        let entity = Uuid::new_v4();
        let secret_ref = new_secret_ref();
        let (sealed, _) = seal(&key(), entity, &secret_ref, &input("1234567890")).unwrap();
        assert_eq!(
            open(
                &key(),
                Uuid::new_v4(),
                &secret_ref,
                &sealed.ciphertext,
                &sealed.nonce
            )
            .unwrap_err(),
            VaultError::Crypto
        );
        assert_eq!(
            open(
                &key(),
                entity,
                &new_secret_ref(),
                &sealed.ciphertext,
                &sealed.nonce
            )
            .unwrap_err(),
            VaultError::Crypto
        );
    }

    #[test]
    fn debug_output_never_shows_the_account_number() {
        let shown = format!("{:?}", input("1234567890"));
        assert!(!shown.contains("1234567890"));
    }

    #[test]
    fn invalid_input_is_rejected_before_sealing() {
        let long_holder = BankDetailsInput {
            account_number: "1234567890".into(),
            routing_code: None,
            account_holder: Some("x".repeat(121)),
        };
        assert!(seal(&key(), Uuid::new_v4(), &new_secret_ref(), &long_holder).is_err());
        assert!(seal(&key(), Uuid::new_v4(), &new_secret_ref(), &input("12")).is_err());
    }
}
