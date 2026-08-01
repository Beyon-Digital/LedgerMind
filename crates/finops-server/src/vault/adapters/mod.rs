//! The [`ObjectStore`] implementations, one module per provider dialect.
//!
//! Only [`StubStore`] exists so far. `AzureBlobStore` (an account-key service
//! SAS) and `S3Store` (a SigV4 presigned GET) land in task 4.12, each signing
//! directly over `hmac`/`sha2`/`base64` with no cloud SDK in the dependency
//! closure. Until then `super::select_object_store` reports
//! [`VaultError::AdapterUnavailable`] for those two provider names rather than
//! falling back to the stub.
//!
//! Every adapter added here inherits the shared conformance suite (design
//! property S8, task 4.13) by implementing the port: no adapter carries its own
//! copy of the envelope assertions, so a new adapter cannot weaken them.
//!
//! [`ObjectStore`]: super::ObjectStore
//! [`VaultError::AdapterUnavailable`]: super::VaultError::AdapterUnavailable

pub mod stub;

pub use stub::StubStore;
