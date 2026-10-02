//! The C02 issue-path hook point. `issue_document` calls this after
//! `mark_issued` for receivable-side posting kinds so the open item (or
//! the credit-note settlement source) materializes in the same
//! transaction as the issue journal — one atomic issuance (FIN-005).
//!
//! The controller wires the call (see
//! `docs/finance-os/proposals/C03/registration.md`); until then the
//! standalone `receivables.open_item.materialize` command converges the
//! identical rows, and this entry is what the tests exercise for the
//! wired path.

use sea_orm::DatabaseTransaction;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::types::{DocumentHeader, DocumentKind};

use super::error::ReceivableError;
use super::materialize::{self, MaterializeOutcome};

/// Call inside `issue_document` (after `mark_issued`) when
/// `header.kind.side() == Receivable && header.kind.posts()`:
/// INVOICE → open item; CREDIT_NOTE → settlement source. Non-AR kinds
/// are ignored so the call site can stay unconditional per kind.
pub async fn on_document_issued(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<MaterializeOutcome, ReceivableError> {
    materialize::materialize_header(tx, ctx, inv, header).await
}

/// Whether the issued kind produces a receivable-side derived row —
/// the controller's call-site predicate.
pub fn materializes(kind: DocumentKind) -> bool {
    matches!(kind, DocumentKind::Invoice | DocumentKind::CreditNote)
}
