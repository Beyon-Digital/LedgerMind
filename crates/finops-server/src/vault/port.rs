//! The provider-neutral object-store port.
//!
//! Document storage is a port with adapters so Azure Blob and S3 are
//! interchangeable behind one seam. The port names exactly one capability —
//! *mint a short-lived, read-only URL for exactly one object* — in vocabulary
//! belonging to **neither** provider. "SAS" is an Azure word; S3's equivalent is
//! a SigV4 presigned GET. Naming the port `SasSigner` would leak Azure into
//! every call site and make the S3 adapter a lie, so the port says
//! [`ObjectStore::presign_read`] and all provider dialect lives strictly below
//! it. The Legacy service already injected its SAS generator as a callable, so
//! this widens an existing seam rather than inventing one.
//!
//! # Write capability is unrepresentable, not merely unused
//!
//! [`ObjectStore`] declares **no write, delete, or list method at all**. An
//! adapter cannot expose one through this trait and no call site can request
//! one. This is the same structural trick as the float-free copilot payload
//! type: push the guarantee into the type system so no runtime discipline is
//! required. It is strictly stronger than the Legacy code, which held
//! read-only-ness by passing `permission='r'` correctly *at each call site* — a
//! convention checkable only by review and silently breakable by the next
//! caller.
//!
//! # The security envelope is enforced at the boundary, not per adapter
//!
//! | Envelope element | Where enforced |
//! |---|---|
//! | Read-only | the trait's shape — no write/delete/list method exists |
//! | Exactly one object | [`ObjectStore::presign_read`] takes one `container` and one `key`; there is no prefix or bulk form |
//! | The window is exactly [`PRESIGN_TTL`] | the caller passes `ttl`; an adapter receives it and **never chooses it** |
//! | No URL when the tenant does not own the row | ownership resolves *before* the port is touched, so a denial reaches zero adapter invocations |
//!
//! A newly added adapter therefore cannot weaken the envelope, and the shared
//! conformance suite (design property S8, task 4.13) holds it to the same
//! obligations as the three adapters shipped with the port.
//!
//! [`PRESIGN_TTL`]: super::PRESIGN_TTL

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

/// A minted read-only URL for exactly one object, with the instant it lapses.
///
/// `expires_at` is carried alongside the URL rather than parsed back out of it
/// because the URL shape is provider-dependent (accepted deviation D11): the
/// Azure service SAS spells the expiry `se`, SigV4 spells it as an offset in
/// `X-Amz-Expires`, and a future adapter may spell it a third way. The GraphQL
/// field stays an opaque `String`, so only this struct's `expires_at` is a
/// stable place to read the window from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresignedRead {
    /// The provider-shaped presigned URL, assembled by the adapter.
    pub url: String,
    /// The instant the URL stops granting access.
    pub expires_at: DateTime<Utc>,
}

impl PresignedRead {
    /// Renders [`Self::expires_at`] as ISO-8601, the form every adapter reports.
    ///
    /// Kept on the value rather than at each call site so the rendering cannot
    /// drift between adapters — design property S8 asserts one form for all of
    /// them.
    #[must_use]
    pub fn expires_at_iso8601(&self) -> String {
        self.expires_at.to_rfc3339()
    }
}

/// Failures raised while selecting or using an [`ObjectStore`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    /// A required configuration variable was absent or empty.
    ///
    /// Carries the variable's name because adapters read their variables in a
    /// declared order and fail on the *first* missing one, before any request is
    /// issued — the same contract as `finops-db`'s `load_settings`, so the
    /// configuration failure mode is uniform across the codebase.
    #[error("{0} is missing or empty")]
    Configuration(String),

    /// `DOCUMENT_STORE_PROVIDER` named a provider the port does not know.
    ///
    /// This is a fail-fast error with **no fallback** to the stub or to any
    /// other provider: silently substituting a provider would mean a
    /// misconfigured deployment mints URLs nobody asked for.
    #[error(
        "DOCUMENT_STORE_PROVIDER={0} is not a recognised provider (expected azure_blob, s3, or stub)"
    )]
    UnknownProvider(String),

    /// The requested window could not be represented as an instant.
    ///
    /// Reachable only for a `ttl` far beyond the 15-minute window the callers
    /// pass. It exists so an adapter never has to panic on arithmetic.
    #[error("presign window of {0:?} does not resolve to a representable expiry")]
    InvalidWindow(Duration),

    /// The selected provider is recognised but its adapter is not compiled in
    /// yet.
    ///
    /// **Scaffolding.** `azure_blob` and `s3` are named by the port and by
    /// `DOCUMENT_STORE_PROVIDER`, but their signing implementations land with
    /// the adapters (task 4.12). Reporting this distinctly from
    /// [`Self::UnknownProvider`] keeps the two situations apart: the value is
    /// spelled correctly and *will* work, it simply is not built yet. This
    /// variant is removed once both adapters exist.
    #[error("the {provider} adapter is not implemented yet")]
    AdapterUnavailable {
        /// The recognised provider whose adapter is absent.
        provider: &'static str,
    },
}

/// Computes the expiry of a window opening at `now` and lasting `ttl`.
///
/// Shared by every adapter so the window arithmetic — and its overflow
/// behaviour — has exactly one definition. Returns an error rather than
/// panicking, which is what lets [`ObjectStore::presign_read`] promise never to
/// abort a request.
pub(crate) fn window_expiry(
    now: DateTime<Utc>,
    ttl: Duration,
) -> Result<DateTime<Utc>, VaultError> {
    let delta = TimeDelta::from_std(ttl).map_err(|_| VaultError::InvalidWindow(ttl))?;
    now.checked_add_signed(delta)
        .ok_or(VaultError::InvalidWindow(ttl))
}

/// Mints short-lived, read-only URLs for single objects.
///
/// Held in application state as `Arc<dyn ObjectStore>`, hence the
/// `Send + Sync + 'static` bounds. The methods are synchronous: both shipped
/// signing schemes are local HMAC constructions that issue no request, so an
/// `async` surface would advertise I/O that does not happen.
///
/// # No `Debug` supertrait, on purpose
///
/// An adapter holds a signing credential — `AZURE_STORAGE_ACCOUNT_KEY`,
/// `S3_SECRET_ACCESS_KEY` — so requiring `Debug` here would oblige every adapter
/// to be printable and make a leaked key one careless `{:?}` away. The
/// convenience is not worth it: the same reasoning gives `DbSettings` and
/// `LMSettings` their hand-written, redacting `Debug`. Tests that need to name
/// an adapter use [`Self::provider`], which carries no secret.
pub trait ObjectStore: Send + Sync + 'static {
    /// The `DOCUMENT_STORE_PROVIDER` value this adapter answers to.
    ///
    /// Reported so a deployment can confirm which adapter was selected, and so
    /// the shared conformance suite can label the adapter under test.
    fn provider(&self) -> &'static str;

    /// Mints a read-only URL for the single object `container`/`key`, valid over
    /// `now .. now + ttl`.
    ///
    /// `ttl` is supplied by the caller — `resolve_private_document_url` passes
    /// the constant [`PRESIGN_TTL`] — because an adapter choosing its own window
    /// is precisely the drift the port exists to prevent.
    ///
    /// `container` and `key` are the port's provider-neutral names for the
    /// frozen `tenant_documents.blob_container` and `blob_path` columns. The
    /// columns are **not** renamed; they map onto these parameters.
    ///
    /// [`PRESIGN_TTL`]: super::PRESIGN_TTL
    fn presign_read(
        &self,
        container: &str,
        key: &str,
        now: DateTime<Utc>,
        ttl: Duration,
    ) -> Result<PresignedRead, VaultError>;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn instant() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2024-05-01T12:00:00Z")
            .expect("the fixture instant parses")
            .with_timezone(&Utc)
    }

    #[test]
    fn window_expiry_advances_by_exactly_the_ttl() {
        let now = instant();

        let expires_at = window_expiry(now, Duration::from_secs(15 * 60)).expect("window resolves");

        assert_eq!(expires_at - now, TimeDelta::minutes(15));
    }

    #[test]
    fn window_expiry_reports_an_unrepresentable_window_instead_of_panicking() {
        let error = window_expiry(instant(), Duration::MAX).expect_err("the window cannot resolve");

        assert!(matches!(error, VaultError::InvalidWindow(_)));
    }

    #[test]
    fn presigned_read_renders_its_expiry_as_iso_8601() {
        let read = PresignedRead {
            url: "https://example.invalid/c/k?sp=r".to_string(),
            expires_at: instant(),
        };

        assert_eq!(read.expires_at_iso8601(), "2024-05-01T12:00:00+00:00");
    }

    #[test]
    fn unknown_provider_names_the_rejected_value_and_the_accepted_set() {
        let message = VaultError::UnknownProvider("gcs".to_string()).to_string();

        assert!(message.contains("gcs"), "{message}");
        assert!(message.contains("azure_blob"), "{message}");
        assert!(message.contains("s3"), "{message}");
        assert!(message.contains("stub"), "{message}");
    }

    #[test]
    fn configuration_error_names_the_first_missing_variable() {
        assert_eq!(
            VaultError::Configuration("AZURE_STORAGE_ACCOUNT_NAME".to_string()).to_string(),
            "AZURE_STORAGE_ACCOUNT_NAME is missing or empty"
        );
    }

    /// The port must stay dyn-compatible: application state holds it as
    /// `Arc<dyn ObjectStore>`.
    #[test]
    fn the_port_is_usable_through_a_shared_trait_object() {
        struct Fixed;

        impl ObjectStore for Fixed {
            fn provider(&self) -> &'static str {
                "fixed"
            }

            fn presign_read(
                &self,
                container: &str,
                key: &str,
                now: DateTime<Utc>,
                ttl: Duration,
            ) -> Result<PresignedRead, VaultError> {
                Ok(PresignedRead {
                    url: format!("https://fixed.invalid/{container}/{key}"),
                    expires_at: window_expiry(now, ttl)?,
                })
            }
        }

        let store: Arc<dyn ObjectStore> = Arc::new(Fixed);
        let moved = Arc::clone(&store);

        let read = moved
            .presign_read("docs", "invoice.pdf", instant(), Duration::from_secs(60))
            .expect("the fixture mints a URL");

        assert_eq!(store.provider(), "fixed");
        assert_eq!(read.url, "https://fixed.invalid/docs/invoice.pdf");
    }
}
