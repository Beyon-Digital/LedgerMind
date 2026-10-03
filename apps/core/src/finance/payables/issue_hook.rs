//! The C02→AP integration seam: `on_document_issued` is invoked from the
//! issue kernel on BILL/DEBIT_NOTE documents so open items and debit-note
//! sources materialize atomically inside the issue transaction (FIN-005).
//! Free-standing until the controller wires the hook; the lane's own
//! `bill.post` + `open_item.materialize` exercise it directly.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::types::DocumentKind;

use super::error::PayableError;
use super::materialize::{materialize_header, MaterializeOutcome};

/// Kinds this lane materializes — called by the issue kernel to decide
/// whether to invoke the hook.
pub fn materializes(kind: DocumentKind) -> bool {
    matches!(kind, DocumentKind::Bill | DocumentKind::DebitNote)
}

/// Issue-kernel entry point: lock/materialize inside the issue tx. The
/// caller passes its freshly-updated header (ISSUED, schedule/journal
/// stamped).
pub async fn on_document_issued(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &crate::finance::commercial::documents::types::DocumentHeader,
) -> Result<Option<MaterializeOutcome>, PayableError> {
    if !materializes(header.kind) {
        return Ok(None);
    }
    materialize_header(tx, ctx, inv, header).await.map(Some)
}

/// Marker kept for the registration doc: the issue hook's header slot id
/// is documented for the controller's wiring diff.
pub const HOOK_RESOURCE: &str = "payables-domain";
#[allow(dead_code)]
const _: Uuid = Uuid::nil();
