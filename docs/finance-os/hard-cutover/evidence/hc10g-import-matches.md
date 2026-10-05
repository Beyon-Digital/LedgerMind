# HC10-G — bank-import wire cap + proposed-matches read

Lane evidence for the two public-surface fixes HC10-A's journey findings
recorded (`hc10-public-journeys.md` gap table G1/G2).

Branch: `finance-os-hard-cutover/hc10g-import-matches` (base
`finance-os-hard-cutover/integration` @ tip incl. HC10-A–F).

## G1 — `banking.import.stage` byte source: **Option B (evidence-ref)**

**Root cause (verified):** `decode_importstagespec_v` decoded `content`
through the generic `list_field` collection helper, which applies
`MAX_BATCH_ITEMS = 100` — a 100-byte ceiling on staged statements.

**Design choice — Option B, following the codebase's own large-payload
convention.** Option A (a 1–4MB inline field) is architecturally
impossible on this surface, not merely undesirable: `envelope::
MAX_PAYLOAD_BYTES = 64 KiB` bounds every command payload, and the
domain code already documents that raw statement bytes "live on the
import row + evidence, never in a command payload". The established
binary-payload chain is `POST /api/v1/media` (raw bytes) →
`evidence.register` (anchored + server-verified) — `banking.import.stage`
now accepts the same reference:

- Wire payload gains optional `evidence_id` (uuid). `content` stays
  accepted for small inline statements.
- Exactly one source is required — `content_source_required` when
  neither, `content_source_ambiguous` when both (fail-closed, explicit).
- `service::resolve_stage_source` (prelude before `uow::execute`,
  same `with_tenant_connection` pattern as `books::batch_scope_books` —
  object storage never holds the command tx open):
  1. `evidence::objects::fetch_in_scope` — entity + book scoping enforced;
  2. `document_type` must be `BANK_STATEMENT`, `source_media_object_id`
     required;
  3. media row lookup — its `checksum_sha256` must equal the evidence
     row's (`statement_evidence_drift` otherwise);
  4. `MediaBackend::get(object_key, MAX_CONTENT_BYTES)` — banking's own
     4 MiB cap, `TooLarge` rejected (`content_too_large`), never trimmed;
  5. fetched bytes re-hashed against the pinned checksum
     (`statement_source_checksum`) — TOCTOU-safe by construction.
- `Cmd` carries `media: Option<Arc<MediaBackend>>` wired from
  `AppState`; absent backend → `media_backend_unconfigured`
  (fail-closed).

**New limits (explicit, no silent truncation):**

| Bound | Value | Where |
|-------|-------|-------|
| `MAX_INLINE_CONTENT_BYTES` | **8 KiB** | `banking/types.rs` — per-op inline cap for `content`. Worst-case JSON encoding (~4 chars/byte ⇒ ~32 KiB) stays inside the 64 KiB envelope bound. |
| `MAX_CONTENT_BYTES` (unchanged) | 4 MiB | resolved-byte cap on the evidence path (`MediaBackend::get`). |
| `MAX_PAYLOAD_BYTES` (unchanged) | 64 KiB | command envelope — why inline can't grow to 1–4MB by design. |

**Convergence:** stage's internal `objects::record` dedupes on
`(entity, checksum, document_type, book)` — a client-registered
`BANK_STATEMENT` evidence makes stage resolve `bank_imports.
evidence_id` to the client's own row (asserted in the journey test).
`ImportStageSpec` and `imports::stage` signatures are unchanged, so
callers outside this lane's allowed paths
(`integrations/payments/settlement.rs`) compile untouched.

## G2 — `GET /api/v2/finance/reads/reconciliation/session_matches`

Lists a session's matches, keyset-paged ascending on `match_id`
(`rows::session_matches_page`, `LIMIT` + exclusive `after` — the
unbounded `session_matches` stays internal). Params: `session_id`
(required uuid), `state` (comma list validated via `MatchState::parse`;
default = the open lifecycle states `PROPOSED,CONFIRMED`; `state=all`
for everything), `limit`/`cursor` (`MAX_PAGE_LIMIT`-capped;
`next_cursor` = last `match_id` when the page is full). Runs under
`wire::read_tx` REPEATABLE READ like every read; registered in
`ops::READS` between `match_left_lines` and `reporting/ap_aging`.

The listed `match_id` is the deterministic session+candidate digest —
`recon.match.confirm`/`commit`/`reject` accept it verbatim; no
client-side `digest::match_identity` call needed anymore.

**POLICIES row: none needed** — `commands/authority.rs::POLICIES` covers
command ops only; reads gate through the read_tx entity/book scope the
same way `fetch_match`/`match_left_lines` do.

## Files changed

- `src/api/v2/wire.rs` — `Cmd.media` field + `command_inner` wiring.
- `src/api/v2/specs.rs` — `decode_import_content_v` (per-op bounded
  byte-list decode replacing the `list_field`/`MAX_BATCH_ITEMS` cap).
- `src/api/v2/domains/banking.rs` — handler decodes `evidence_id`,
  passes media backend.
- `src/api/v2/domains/reconciliation.rs` + `ops.rs` — read + route +
  READS tuple.
- `src/finance/banking/types.rs` — `MAX_INLINE_CONTENT_BYTES`.
- `src/finance/banking/service.rs` — `resolve_stage_source` +
  `stage_import` signature (internal callers in tests updated).
- `src/finance/reconciliation/service/rows.rs` — `session_matches_page`.
- `tests-container/tests/public_journeys.rs` — fixture gets a real
  `MediaBackend::Local` + `/api/v1/media` route; NEW
  `hc10g_import_evidence_ref_and_session_matches_read`;
  `proposed_matches` rewritten onto the new read (keyset paging at
  `limit=2` exercised on multi-proposal sessions).
- `tests-container/tests/common/v2_client.rs` — `post_media` raw-bytes
  helper.
- `tests-container/tests/finance_bank_import.rs` — `mod media` crate
  shim (the `#[path]`-include technique's root needs it for
  `crate::media::…`) + `stage_import` call-site args.
- `tests-container/tests/finance_reconciliation.rs`,
  `tests-container/tests/finance_agent_sme_support.rs` — call-site args.

Patches: **none** — every change landed inside the allowed paths; no
signature changed that a non-allowed file reaches (`settlement.rs`
calls `imports::stage`, untouched).

## Commands executed

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
# Finished dev profile — 0 warnings, 0 errors

CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
# Finished dev profile — 0 warnings, 0 errors

SKIP_DOCKER_TESTS=0 CARGO_INCREMENTAL=0 cargo test --locked \
    --manifest-path tests-container/Cargo.toml \
    --test public_journeys --test api_v2_surface
# api_v2_surface:   2 passed; 0 failed; 0 skipped (real postgres:11-alpine)
# public_journeys:  3 passed; 0 failed; 0 skipped
#   hc10g_import_evidence_ref_and_session_matches_read ... ok
#   hc_t07_money_in_public_journey ..................... ok
#   hc_t08_money_out_public_journey .................... ok
```

Environment: testcontainers on `postgres:11-alpine` (Docker 29.7.2);
nothing skipped — every assertion ran against real Postgres.

## New journey — `hc10g_import_evidence_ref_and_session_matches_read`

| Step | Public surface | Asserted |
|------|----------------|----------|
| setup (invoice + issued doc + AR open item + 1500 receipt applied) | `commercial.document.*`, `receivables.open_item.materialize`, `payments.receipt.record`, `payments.unapplied.apply` | real payment to reconcile |
| ~24 KiB CSV upload (400 rows + the 1500 line) | `POST /api/v1/media` raw bytes | `media_objects` row records full `size_bytes`, bucket/key/checksum |
| evidence anchor | `evidence.register` (`BANK_STATEMENT`, `BATCH_IMPORT`, media-anchored fields from the upload response) | `evidence_id` in receipt |
| stage by reference | `banking.import.stage{evidence_id}` (no `content`) | SUCCEEDED; `banking/get_import` `evidence_id` == registered row (dedupe convergence) |
| parse + commit | `banking.import.parse` / `banking.import.commit` | committed import |
| session + candidates | `recon.session.open`, `recon.candidates.generate` | session id |
| **proposed matches via new read** | `GET …/reconciliation/session_matches` (`limit=2` + `cursor` pages) | ≥1 PROPOSED match; the proposal linking `payment_id` found by `allocations` right side |
| commit via listed id | `recon.match.confirm` + `recon.match.commit` on the listed `match_id` verbatim | COMMITTED; `linked_payment_id` == recorded payment — **no client digest** |

T07/T08 continue to pass with `proposed_matches` sourced from
`session_matches` instead of a client-side digest (line membership via
`match_left_lines` as before).
