//! Document vault: the [`ObjectStore`] port, its adapters, and their selection.
//!
//! This module owns two things that must not drift: the single window every
//! presigned read is granted ([`PRESIGN_TTL`]), and the mapping from
//! `DOCUMENT_STORE_PROVIDER` onto a concrete adapter
//! ([`select_object_store`]).
//!
//! Document *lookup* — `DocumentRecord`, `lookup_document`, and
//! `resolve_private_document_url`, which resolve ownership by row visibility on
//! a tenant transaction before the port is ever touched — lands in task 4.11.
//! The port and the stub adapter exist here because application state holds
//! `vault: Arc<dyn ObjectStore>` and must be assembled before there is anything
//! to look up.

pub mod adapters;
pub mod port;

use std::time::Duration;
use std::{env, sync::Arc};

pub use adapters::StubStore;
pub use port::{ObjectStore, PresignedRead, VaultError};

/// The window every presigned read is granted: **exactly** 15 minutes.
///
/// Declared once, here, and passed *into* the port by the caller. An adapter
/// receives `ttl` and never chooses it, so no adapter can widen the window and
/// none of them has to agree on the number independently.
pub const PRESIGN_TTL: Duration = Duration::from_secs(15 * 60);

/// The variable naming which adapter serves the vault.
pub const DOCUMENT_STORE_PROVIDER_ENV: &str = "DOCUMENT_STORE_PROVIDER";

/// Selects `AzureBlobStore` — an account-key service SAS. Adapter due in task 4.12.
pub const AZURE_BLOB_PROVIDER: &str = "azure_blob";
/// Selects `S3Store` — a SigV4 presigned GET. Adapter due in task 4.12.
pub const S3_PROVIDER: &str = "s3";
/// Selects [`StubStore`] — deterministic, credential-free, network-free.
pub const STUB_PROVIDER: &str = "stub";

/// Every value `DOCUMENT_STORE_PROVIDER` may take, in documentation order.
///
/// Exposed so an error message and the selector cannot disagree about the
/// accepted set.
pub const SUPPORTED_PROVIDERS: [&str; 3] = [AZURE_BLOB_PROVIDER, S3_PROVIDER, STUB_PROVIDER];

/// Selects the vault adapter from the process environment.
///
/// Fails fast: this runs during state assembly in `main`, so a misconfigured
/// vault stops the process before it ever accepts a request. That is deliberate
/// and is *not* the same posture as the database registry, whose absence
/// degrades rather than aborts — a missing database leaves DB-free operations
/// serviceable, while a missing vault provider means nobody can say which
/// provider a minted URL would point at.
pub fn select_object_store() -> Result<Arc<dyn ObjectStore>, VaultError> {
    select_object_store_from(&mut |name| env::var(name).ok())
}

/// Selects the vault adapter from an arbitrary variable lookup.
///
/// The lookup is a parameter so selection is testable without mutating process
/// environment — `DOCUMENT_STORE_PROVIDER` is global state, and tests that set
/// it interfere with each other when run in the same process.
///
/// # Errors
///
/// - [`VaultError::Configuration`] when the variable is absent or empty. An
///   empty value is treated as absent, matching `finops-db`'s `load_settings`,
///   so the configuration failure mode is uniform across the codebase.
/// - [`VaultError::UnknownProvider`] when the value is not one of
///   [`SUPPORTED_PROVIDERS`]. **There is no fallback** — not to the stub, not to
///   any other provider.
/// - [`VaultError::AdapterUnavailable`] when the value is recognised but its
///   adapter has not been written yet (task 4.12).
pub fn select_object_store_from(
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> Result<Arc<dyn ObjectStore>, VaultError> {
    let provider = lookup(DOCUMENT_STORE_PROVIDER_ENV)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| VaultError::Configuration(DOCUMENT_STORE_PROVIDER_ENV.to_string()))?;

    match provider.as_str() {
        STUB_PROVIDER => Ok(Arc::new(StubStore::new())),
        AZURE_BLOB_PROVIDER => Err(VaultError::AdapterUnavailable {
            provider: AZURE_BLOB_PROVIDER,
        }),
        S3_PROVIDER => Err(VaultError::AdapterUnavailable {
            provider: S3_PROVIDER,
        }),
        _ => Err(VaultError::UnknownProvider(provider)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lookup_from(pairs: &[(&str, &str)]) -> impl FnMut(&str) -> Option<String> + use<> {
        let variables: HashMap<String, String> = pairs
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        move |name: &str| variables.get(name).cloned()
    }

    /// Selects with `pairs` and demands a failure.
    ///
    /// Written out rather than reached through `expect_err` because
    /// `Arc<dyn ObjectStore>` is deliberately not `Debug` — see the port's note
    /// on why an adapter holding an account key must not be printable — and
    /// `expect_err` requires the success type to be.
    fn selection_error(pairs: &[(&str, &str)]) -> VaultError {
        let mut lookup = lookup_from(pairs);
        match select_object_store_from(&mut lookup) {
            Ok(store) => panic!(
                "expected a selection failure, got the {} adapter",
                store.provider()
            ),
            Err(error) => error,
        }
    }

    #[test]
    fn the_presign_window_is_exactly_fifteen_minutes() {
        assert_eq!(PRESIGN_TTL, Duration::from_secs(900));
    }

    #[test]
    fn the_stub_provider_selects_the_stub_adapter() {
        let mut lookup = lookup_from(&[(DOCUMENT_STORE_PROVIDER_ENV, "stub")]);

        let store = select_object_store_from(&mut lookup).expect("stub is always selectable");

        assert_eq!(store.provider(), STUB_PROVIDER);
    }

    #[test]
    fn an_absent_provider_variable_is_a_configuration_error() {
        assert_eq!(
            selection_error(&[]),
            VaultError::Configuration(DOCUMENT_STORE_PROVIDER_ENV.to_string())
        );
    }

    #[test]
    fn an_empty_provider_variable_is_treated_as_absent() {
        for blank in ["", "   ", "\t"] {
            assert_eq!(
                selection_error(&[(DOCUMENT_STORE_PROVIDER_ENV, blank)]),
                VaultError::Configuration(DOCUMENT_STORE_PROVIDER_ENV.to_string()),
                "for {blank:?}"
            );
        }
    }

    /// The security-relevant half of selection: an unrecognised value must not
    /// quietly become the stub.
    #[test]
    fn an_unrecognised_provider_fails_fast_with_no_fallback() {
        for unrecognised in ["gcs", "STUB", "azure", "s3://bucket", "0"] {
            assert_eq!(
                selection_error(&[(DOCUMENT_STORE_PROVIDER_ENV, unrecognised)]),
                VaultError::UnknownProvider(unrecognised.to_string())
            );
        }
    }

    #[test]
    fn a_recognised_but_unwritten_adapter_is_reported_distinctly() {
        for provider in [AZURE_BLOB_PROVIDER, S3_PROVIDER] {
            assert_eq!(
                selection_error(&[(DOCUMENT_STORE_PROVIDER_ENV, provider)]),
                VaultError::AdapterUnavailable { provider }
            );
        }
    }

    #[test]
    fn every_supported_provider_is_recognised_by_the_selector() {
        for provider in SUPPORTED_PROVIDERS {
            let mut lookup = lookup_from(&[(DOCUMENT_STORE_PROVIDER_ENV, provider)]);

            let outcome = select_object_store_from(&mut lookup);

            assert!(
                !matches!(outcome, Err(VaultError::UnknownProvider(_))),
                "{provider} is documented as supported but the selector rejects it as unknown"
            );
        }
    }
}
