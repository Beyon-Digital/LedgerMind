# Contract: `/api/v2/finance` surface shape (v1)

Locked in P01. Normative source: handoff §17, ADR-0008.

## Route groups

`/organizations`, `/entities` (catalog-owned), `/books`, `/periods`,
`/dimensions`, `/commands/{id}`, `/action-previews`, `/work-items`,
`/approvals`, `/parties`, `/items`, `/invoices`, `/bills`, `/credits`,
`/payments`, `/allocations`, `/bank-accounts`, `/statement-imports`,
`/reconciliations`, `/reports`, `/home-summary`, `/money-position`,
`/evidence`, `/capabilities`.

## Shape rules

- Typed commands per transition — no generic `status` PATCH.
- Idempotency key required on money-affecting mutations; `expected_version`
  (or `If-Match`) on versioned edits.
- Previews: source versions + expiry + effect summary + digest; execution
  revalidates authoritative facts and rejects stale previews
  (`APPROVAL_STALE`/`VERSION_CONFLICT`).
- Entity resolution: an omitted entity resolves only when exactly one
  authorized entity exists; otherwise explicit selection required. An omitted
  book resolves only to that entity's configured PRIMARY book.
- Pagination: keyset cursors carrying filter/order/snapshot context, signed or
  validated, bounded size, rejected under incompatible context; `limit+1` for
  `has_more`; totals never silently estimated.
- IDs opaque and globally unique; no routing data inside IDs. Financial
  quantities stay string-encoded.
- Simplicity read models (`home-summary`, `money-position`, `work-items`,
  `action-previews`, `capabilities`) are projections over domains — cash
  confirmed vs expected, book vs bank-reported vs available vs forecast are
  distinct fields; never infer account semantics from names
  ("cash"/"bank"/"receivable") — use validated account-role mappings.
- New financial routes require CORS preflight coverage for their actual
  methods/headers (baseline gap: `PUT`, `idempotency-key`, `last-event-id`
  missing at baseline — fix is controller-integrated, precise allowlist only).

## Compatibility

`/api/v1/*`, `/graphql`, `/ws/chat`, `/mcp`, `/auth/*`, `/dev/*`,
`/runtime-config.json`, `/health` keep working unchanged; compatibility
adapters translate, never reimplement.
