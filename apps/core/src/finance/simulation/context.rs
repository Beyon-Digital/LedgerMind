//! `SimulationContext` — the isolation type at the heart of X04 (§15.4).
//!
//! A scenario's domain functions take `&SimulationContext`, never
//! `&ResolvedExecutionContext`. The type is a one-way *downgrade*: it is
//! constructed FROM a resolved context but carries only the
//! authority-free fields a scenario needs (entity/book scope, the
//! principal label for audit columns, tracing ids). Deliberately absent:
//!
//! - the capability set — nothing here can pass a `has_capability`
//!   check, so scenario code cannot even express an authorization
//!   decision;
//! - the route / connection handles — scenario functions receive an
//!   already-open `DatabaseTransaction` from the enclosing command UoW
//!   and cannot mint one of their own;
//! - claims, channel, and every other field `resolve_context` stamps —
//!   `ResolvedExecutionContext`'s private fields mean the only way to
//!   hold one is through catalog resolution, which this type cannot
//!   perform and into which no conversion exists.
//!
//! There is intentionally no accessor exposing a resolved context, no
//! `From<SimulationContext>` for any authority-bearing type, and no
//! route accessor: the type cannot widen back into ledger authority —
//! that is the type-level enforcement leg (§15.4: "enforced via types,
//! service registration, and storage credentials — NOT merely a
//! `simulation=true` flag").

use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;

/// The authority-free scenario scope. All fields are private; the only
/// constructor is [`SimulationContext::derive`].
#[derive(Debug, Clone)]
pub struct SimulationContext {
    entity_id: Uuid,
    tenant_id: Uuid,
    book_id: Option<Uuid>,
    /// `principal().id()` captured at derivation — audit columns only;
    /// it is a label, never an authority token.
    principal_label: String,
    correlation_id: Option<String>,
}

impl SimulationContext {
    /// The ONLY constructor — a downgrade. Anything that would let the
    /// scenario reconstitute authority (route, capabilities, claims) is
    /// dropped here by construction.
    pub fn derive(ctx: &ResolvedExecutionContext) -> Self {
        Self {
            entity_id: ctx.entity_id(),
            tenant_id: ctx.tenant_id(),
            book_id: ctx.book_id(),
            principal_label: ctx.principal().id().to_string(),
            correlation_id: ctx.correlation_id().map(str::to_string),
        }
    }

    pub fn entity_id(&self) -> Uuid {
        self.entity_id
    }

    pub fn tenant_id(&self) -> Uuid {
        self.tenant_id
    }

    pub fn book_id(&self) -> Option<Uuid> {
        self.book_id
    }

    /// The acting principal's id, as an audit label (created_by columns).
    pub fn principal_label(&self) -> &str {
        &self.principal_label
    }

    pub fn correlation_id(&self) -> Option<&str> {
        self.correlation_id.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The type's surface IS the proof — a compile-time enumeration of
    /// the accessors: scope ids + audit labels, and nothing that names a
    /// capability, a route, a claim, or a resolved context.
    #[test]
    fn surface_exposes_only_authority_free_accessors() {
        // This test exists as executable documentation: SimulationContext
        // has no `route()`, no `capabilities()`, no `resolve_*`, no
        // `into_execution_context`. Any future addition widening the
        // surface is a deliberate, review-visible API change — not a
        // `simulation=true` flag flip.
        let _ = |s: &SimulationContext| {
            let _ = s.entity_id();
            let _ = s.tenant_id();
            let _ = s.book_id();
            let _ = s.principal_label();
            let _ = s.correlation_id();
        };
    }
}
