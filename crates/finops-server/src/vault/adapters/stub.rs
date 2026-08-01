//! The network-free `StubStore` adapter.
//!
//! `StubStore` is the adapter behind `DOCUMENT_STORE_PROVIDER=stub`: it reads no
//! configuration variable, opens no connection, and needs no credential. It
//! exists so corpus capture, CI, and local development can exercise the whole
//! document path — ownership resolution, port invocation, URL assembly, window
//! reporting — without cloud credentials.
//!
//! # Scaffolding boundary
//!
//! What is implemented here is the **port contract**: a read-only permission
//! parameter, a single-object path, and a window running exactly `now .. now +
//! ttl` with the `ttl` the caller supplied. That is everything application state
//! needs from a vault today.
//!
//! What is **not** implemented here is the *shape-faithfulness* the golden
//! corpus depends on. Task 1.1 requires the capture-run stub to emit the same
//! query-parameter set as the provider it stands in for — `sp`/`st`/`se`/`sig`
//! for the Azure shape — with a deterministic signature derived from a fixed
//! test key, so that the comparator's presigned-URL rule is genuinely exercised
//! rather than passing vacuously. This adapter emits `sp`, `st`, and `se`,
//! which follow honestly from the port's own arguments, and deliberately emits
//! **no `sig`**: a signature is a cryptographic construction, and inventing one
//! here would be indistinguishable from the real thing while proving nothing.
//! The fixed-key signature lands with the other two adapters (task 4.12) and is
//! pinned there by known-answer vectors.
//!
//! Consequently: **this adapter is not yet fit for corpus capture.** It is fit
//! for wiring, for router and state tests, and for local development.

use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};

use crate::vault::{
    STUB_PROVIDER,
    port::{ObjectStore, PresignedRead, VaultError, window_expiry},
};

/// The host every stub URL is assembled under.
///
/// `.invalid` is reserved by RFC 2606 and can never resolve, so a stub URL that
/// escapes into a real request fails loudly at DNS instead of reaching some
/// unrelated host.
pub const STUB_HOST: &str = "https://stub.invalid";

/// The only permission any adapter may grant, spelled in the Azure service-SAS
/// dialect the stub stands in for.
///
/// The port cannot express a write, so this value is not a restriction the
/// adapter chose — it is the only thing the adapter is able to say.
const READ_ONLY_PERMISSION: &str = "r";

/// A deterministic, credential-free [`ObjectStore`] that issues no request.
#[derive(Debug, Clone, Copy, Default)]
pub struct StubStore;

impl StubStore {
    /// Builds the adapter. There is nothing to configure — `StubStore` reads no
    /// variables at all, which is why selecting it can never fail.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ObjectStore for StubStore {
    fn provider(&self) -> &'static str {
        STUB_PROVIDER
    }

    /// Assembles a deterministic read-only URL for exactly `container`/`key`.
    ///
    /// Determinism is the point: for a fixed `(container, key, now, ttl)` the
    /// output is byte-identical across processes and machines, so a test can
    /// assert on the whole URL rather than on fragments of it.
    fn presign_read(
        &self,
        container: &str,
        key: &str,
        now: DateTime<Utc>,
        ttl: Duration,
    ) -> Result<PresignedRead, VaultError> {
        let expires_at = window_expiry(now, ttl)?;
        let url = format!(
            "{STUB_HOST}/{container}/{key}?sp={READ_ONLY_PERMISSION}&st={start}&se={expiry}",
            start = timestamp(now),
            expiry = timestamp(expires_at),
        );

        Ok(PresignedRead { url, expires_at })
    }
}

/// Renders an instant in the second-precision UTC form the Azure SAS uses.
fn timestamp(instant: DateTime<Utc>) -> String {
    instant.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::PRESIGN_TTL;

    fn instant() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2024-05-01T12:00:00Z")
            .expect("the fixture instant parses")
            .with_timezone(&Utc)
    }

    #[test]
    fn the_adapter_reports_the_stub_provider_name() {
        assert_eq!(StubStore::new().provider(), "stub");
    }

    #[test]
    fn a_minted_url_is_deterministic_for_fixed_inputs() {
        let store = StubStore::new();

        let first = store
            .presign_read("tenant-docs", "invoice.pdf", instant(), PRESIGN_TTL)
            .expect("the stub mints a URL");
        let second = store
            .presign_read("tenant-docs", "invoice.pdf", instant(), PRESIGN_TTL)
            .expect("the stub mints a URL");

        assert_eq!(first, second);
        assert_eq!(
            first.url,
            "https://stub.invalid/tenant-docs/invoice.pdf\
             ?sp=r&st=2024-05-01T12:00:00Z&se=2024-05-01T12:15:00Z"
        );
    }

    #[test]
    fn the_window_is_exactly_the_ttl_the_caller_supplied() {
        let now = instant();

        let read = StubStore::new()
            .presign_read("c", "k", now, Duration::from_secs(42))
            .expect("the stub mints a URL");

        assert_eq!(read.expires_at, now + chrono::TimeDelta::seconds(42));
    }

    #[test]
    fn the_url_scopes_to_exactly_the_requested_object() {
        let read = StubStore::new()
            .presign_read("container-a", "nested/key-b", instant(), PRESIGN_TTL)
            .expect("the stub mints a URL");

        assert!(
            read.url
                .starts_with("https://stub.invalid/container-a/nested/key-b?")
        );
        assert!(
            !read.url.contains('*'),
            "a prefix or wildcard scope is unrepresentable: {}",
            read.url
        );
    }

    #[test]
    fn the_url_grants_read_and_nothing_else() {
        let read = StubStore::new()
            .presign_read("c", "k", instant(), PRESIGN_TTL)
            .expect("the stub mints a URL");

        assert!(read.url.contains("sp=r&"), "{}", read.url);
        for forbidden in ['w', 'd', 'l', 'c', 'a'] {
            assert!(
                !read.url.contains(&format!("sp=r{forbidden}")),
                "permission set must be read-only: {}",
                read.url
            );
        }
    }

    #[test]
    fn an_unrepresentable_window_is_reported_rather_than_panicking() {
        let error = StubStore::new()
            .presign_read("c", "k", instant(), Duration::MAX)
            .expect_err("the window cannot resolve");

        assert!(matches!(error, VaultError::InvalidWindow(_)));
    }

    /// The absent `sig` is a documented scaffolding boundary, not an oversight.
    /// This test pins it so task 4.12 has to delete the assertion consciously
    /// when it adds the fixed-key signature.
    #[test]
    fn the_stub_is_not_yet_shape_faithful_and_carries_no_signature() {
        let read = StubStore::new()
            .presign_read("c", "k", instant(), PRESIGN_TTL)
            .expect("the stub mints a URL");

        assert!(
            !read.url.contains("sig="),
            "the fixed-key signature lands with task 4.12: {}",
            read.url
        );
    }
}
