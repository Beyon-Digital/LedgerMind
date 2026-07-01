/**
 * Scope gate — the pure predicate backing every `Scope_Gated_Action`.
 *
 * `scopeAllows` is the single source of truth for whether the
 * `Active_Tenant_Context`'s scope set permits a given `Operation_Scope`. It is a
 * total, side-effect-free function over its inputs so it can be exercised
 * directly by property tests and reused by the {@link ScopeGatedAction} wrapper
 * (Requirements 14.1, 14.2).
 *
 * Scope-gated UI is a **usability mirror** of server-side authorization, never a
 * replacement for it: the API independently enforces RBAC and the BOLA
 * boundary, so any operation that is nonetheless attempted must still handle an
 * `Authorization_Error` (Requirement 14.4). This module therefore performs no
 * authorization itself — it only answers the membership question the UI uses to
 * decide whether to enable, disable, or hide a control.
 */

/**
 * Whether the active scope set grants the required `Operation_Scope`.
 *
 * Returns `true` iff `required` is one of the strings in `scopes`. Membership is
 * an exact, case-sensitive string match — scopes such as `"ledger:write"` and
 * `"invoice:approve"` are opaque permission strings and are never normalized or
 * pattern-matched.
 *
 * @param scopes   The scopes of the active `Tenant_Mapping` (may be empty).
 * @param required The `Operation_Scope` the action needs (e.g. `"ledger:write"`).
 * @returns `true` when `required ∈ scopes`, otherwise `false`.
 */
export function scopeAllows(
  scopes: readonly string[],
  required: string,
): boolean {
  return scopes.includes(required);
}
