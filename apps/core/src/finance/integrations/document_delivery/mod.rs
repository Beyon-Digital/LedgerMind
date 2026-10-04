//! Document delivery (C07 — `integrations/document_delivery`): render an
//! issued document's frozen snapshot into a deterministic, content-
//! addressed, PDF-ready artifact and deliver it reliably over leased
//! jobs (P08) with attempt evidence, backoff classification, dead-letter
//! → WorkItem, and a replay-proof outbox receipt.
//!
//! The pieces, in dependency order:
//! - [`render`] — snapshot JSON → canonical HTML. Pure: same snapshot +
//!   template + version + locale ⇒ byte-identical body; `content_hash`
//!   is the artifact's address.
//! - [`recipients`] — C01 party-channel resolution with typed failures
//!   (`recipient_missing`/`recipient_invalid`/`channel_scope`).
//! - [`intents`] — the dispatch UoW body: ISSUED check, digest reverify,
//!   recipient pin, artifact + evidence, intent insert, job enqueue —
//!   all atomic.
//! - [`adapter`] — the send boundary: `DeliveryAdapter` implemented by
//!   `RecordedSink` (the lane's fake — never a real SMTP call; §25).
//! - [`worker::deliver_once`] — claim → prepare → send → fenced
//!   finalize, mirroring `drain_outbox_once`'s tx discipline: the send
//!   runs OUTSIDE any transaction.
//! - [`service`] — `document_delivery.dispatch` /
//!   `document_delivery.requeue` commands through `uow::execute`.
//!
//! The tenant schema lives in `migrations/tenant.sql` (see [`ddl`]);
//! the same bytes are proposed for the tenant_template registry under
//! `docs/finance-os/proposals/C07/`.

pub mod adapter;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod intents;
pub mod recipients;
pub mod render;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod types;
pub mod worker;

pub use adapter::{DeliveryAdapter, RecordedSend, RecordedSink};
pub use error::DeliveryError;
pub use recipients::ResolvedRecipient;
pub use render::RenderedArtifact;
pub use service::{dispatch, requeue, OP_DISPATCH, OP_REQUEUE};
pub use types::*;
pub use worker::deliver_once;
