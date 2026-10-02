# C01 contract impact

Lane `commercial` / `commercial-master-data`. Normative source: handoff
§10.1 + §25 + `contracts/v1/{command-envelope,error-vocabulary,precision-and-rounding}.md`.
This note records every place the implementation fixed a semantic choice
the normative text left open, so the controller can adjudicate at
integration.

## Interpretations that became concrete

1. **"Restricted/encrypted at the field level" → masked display + opaque
   reference + hash binding; raw detail never persisted.** The schema
   deliberately has no column that can hold raw bank material:
   `beneficiary_details.account_display` must contain `'*'` (masked
   rendering like `****3000`) and `secret_ref` is an opaque
   vault/payment-token reference; `detail_hash` is the SHA-256 binding
   of `(currency, account_display, secret_ref)`. A caller attempting to
   stash an unmasked account string is rejected `FORBIDDEN
   unmasked_account_detail` at the service boundary. Rotation of the
   underlying secret is a `secret_ref` change — i.e. a new revision —
   while the bytes stay outside the database entirely.

2. **"Relevant pending payment approvals" = bound, pending, unconsumed,
   stale-revision.** The invalidation set is exactly
   `approvals WHERE beneficiary_id = X AND state IN
   ('REQUESTED','APPROVED') AND consumed_command_id IS NULL AND
   beneficiary_revision IS DISTINCT FROM <new_revision>` (P10 already
   persists `beneficiary_id`/`beneficiary_revision` on the approval
   row). Two surfaces act on it, both inside `workflow`, neither edits
   an approval row:
   - *emission*: each hit gets its approver-queue WorkItems resolved
     with `resolution = 'beneficiary_moved'` plus a new deduped
     `payment-reapproval:{approval_id}:{new_revision}` WorkItem on
     `queue = 'payments'` (`reason_code` names the beneficiary and
     revision; `evidence_refs` cites the revision row);
   - *execution*: `verify_binding`'s existing
     `beneficiary_revision` comparison fail-closes
     `APPROVAL_STALE beneficiary_moved` — a stale approval is DENIED at
     consume time even if the emission were somehow missed.
   Retiring a beneficiary (`status → 'RETIRED'`) appends a revision the
   same way and invalidates identically.

3. **Party uniqueness = `external_ref` adopt-or-conflict; display name
   is never an identity.** `create_party` with an `external_ref` that
   already maps to a live party adopts that party (idempotent return)
   when the attributes match, else `IDEMPOTENCY_CONFLICT`. Two contacts
   with the same display name produce two parties — name similarity
   only raises a deduped `party-duplicate:{entity}:{sha256(name)}`
   WorkItem (`review`/`dismiss`). There is no fuzzy-merge path in code;
   `legacy_contact_map` is append-only so even a mistaken explicit map
   can't rewrite history (a correction is a new contact→party claim
   plus a WorkItem, adjudicated by a human).

4. **Legacy import linearization = party insert, then claim.** The
   deterministic `party_id` (sha256-derived over
   `entity + external_ref|contact`) is inserted with
   `ON CONFLICT DO NOTHING`, then `legacy_contact_map`'s PK claim
   (`INSERT … ON CONFLICT DO NOTHING RETURNING`) decides the winner of
   a same-contact race — the loser skips the rest of that contact's
   import. Racing imports converge on byte-identical party rows; a
   racing *explicit* map can at worst orphan a deterministic party row,
   which duplicate detection surfaces for review. No lock ordering
   assumptions, no sleeps.

5. **Account-role lookup is per-book, explicit, currency-overlayed.**
   `account_role_mappings` keys `account_role → chart_of_accounts.id`
   on `book_id` (master data is entity-scoped but books carry the
   account semantics); `currency IS NULL` is the wildcard default via a
   partial unique index; resolution orders specific-currency before
   wildcard then `priority`. The 10-role CHECK
   (`AR_CONTROL`…`SUSPENSE`) is the complete vocabulary — no
   account-name parsing anywhere.

6. **Deterministic identities via sha256-truncated UUIDs.** Every row
   the module creates (parties, roles, details, revisions, terms, UoMs,
   items, prices, mappings, map rows) has an id derived from
   `sha256(namespace || key)` — identical replays and racing imports
   produce identical ids, which is what makes `ON CONFLICT DO NOTHING`
   correct instead of lossy.

## Contract surface delta

- **New command types** (9): `commercial.party.create`,
  `commercial.party.update`, `commercial.beneficiary.register`,
  `commercial.beneficiary.revise`, `commercial.contact.map`,
  `commercial.contacts.import`, `commercial.terms.upsert`,
  `commercial.catalog.upsert`, `commercial.account_role.map` — all
  `contract_version 1`, entity-scoped (`book_id = None`), through
  `uow::execute`.
- **New error codes**: none — everything folds into the frozen
  17-code vocabulary (mostly `FORBIDDEN` with reason suffixes like
  `unmasked_account_detail`, `duplicate_external_ref`,
  `invalid_payment_terms`; `VERSION_CONFLICT`,
  `IDEMPOTENCY_CONFLICT`, `FEATURE_UNAVAILABLE` for unsupported
  currencies, `NOT_FOUND`, `APPROVAL_STALE` via workflow).
- **WorkItem vocabulary additions** (emission, not schema):
  `item_type` values `party.duplicate_suspect` (queue `master-data`)
  and `payment.reapproval_required` (queue `payments`); resolution
  string `beneficiary_moved`.
- **`ObservedFacts::beneficiary_revision` producer**:
  `beneficiaries::current_revision` is the read seam C05/payment lanes
  call before `verify_binding`.
- No changes to command-envelope, error-vocabulary, capability
  taxonomy, or precision contracts.
