# Design Document — Financial Engines

## Overview

Three domain modules plus one REST perimeter, all inside `apps/core`:

- `src/accounting/` — chart-of-accounts management and financial reporting over `chart_of_accounts` + `projected_ledger_entries`. All writes flow through `ledger::commit` (new `ACCOUNT_UPSERT` command type, journal posting reuses `BOOK_JOURNAL_ENTRY`).
- `src/tax/` — `tax_codes` CRUD, exact-decimal tax computation (`Decimal` + `render::format_money`, never float), taxed-entry expansion onto balanced journals, and `tax_postings` aggregation reports.
- `src/media/` — `media_objects` registry + a `MediaBackend` byte store (`local` filesystem / `azure` blob with least-privilege SAS).
- `src/api/` — versioned REST surface `/api/v1/*` on the existing axum app, reusing the GraphQL perimeter's auth resolution and adding a JSON error envelope (`{"error":{"code","message"}}`).
- `src/copilot/tools.rs` — the Copilot tool registry; read tools answer from tenant-scoped reads, the write tool routes through `copilot::command_gate` (advisory-only invariant preserved).

The GraphQL SDL and golden fixtures are untouched: the REST surface is additive.

## Data plane

New `tenant_template` revision `m20260919_000105_create_finance_tables`:

```sql
CREATE TABLE tax_codes (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    code VARCHAR(31) UNIQUE NOT NULL,
    name VARCHAR(127) NOT NULL,
    jurisdiction VARCHAR(63) NOT NULL DEFAULT '',
    inclusive BOOLEAN NOT NULL DEFAULT FALSE,
    components JSONB NOT NULL,            -- [{name, rate, account_number, compound}]
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE tax_postings (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    source_event_id UUID NOT NULL,
    journal_entry_id UUID NOT NULL,
    account_id UUID REFERENCES chart_of_accounts(id),
    tax_code VARCHAR(31) NOT NULL,
    component_name VARCHAR(63) NOT NULL,
    direction VARCHAR(7) NOT NULL,        -- OUTPUT | INPUT
    base_amount NUMERIC(28,4) NOT NULL,
    tax_amount NUMERIC(28,4) NOT NULL,
    posted_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_tax_postings_code ON tax_postings(tax_code, posted_at);

CREATE TABLE media_objects (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    bucket TEXT NOT NULL,
    object_key TEXT NOT NULL,
    content_type VARCHAR(255) NOT NULL,
    size_bytes BIGINT NOT NULL,
    checksum_sha256 VARCHAR(64) NOT NULL,
    original_filename TEXT,
    uploaded_by_user_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_media_object_location UNIQUE (bucket, object_key)
);
```

The schema-diff fold-in list gains exactly these three tables.

## Tax computation

`tax::compute::compute_tax(amount: Decimal, code: &TaxCode) -> TaxComputation`:

- **Exclusive** (`inclusive=false`): `base = amount`; each component `tax_i = round4(base * rate_i / 100)`; `gross = base + Σ tax_i`.
- **Inclusive** (`inclusive=true`): `divisor = 1 + Σ(rate_i/100)` for flat codes, `Π(1 + rate_i/100)` when every component is flagged `compound`; `base = round4(gross / divisor)`; each component `round4(base * effective_share)`; residual `gross - base - Σ` is folded into the LAST component so `base + Σ tax_i == gross` identically.
- `rate` is a non-negative percent string (`"18"` ⇒ 0.18); parsing rejects negatives/non-decimals.
- All outputs render via `render::format_money`.

`POST /api/v1/tax/post` expands each input line `{account_number, amount, side(debit|credit), tax_code?, tax_direction?}`: exclusive lines post `amount` plus one extra same-side line per component to the component's `account_number`; inclusive lines post `base` plus component lines for each `tax_i`. The expanded journal must balance (Σ debits == Σ credits) before commit; then `ledger::commit` appends the event and the journal projection writes `projected_ledger_entries` plus one `tax_postings` row per component line (payload carries `tax` metadata verbatim).

## Accounting reports

All computed in SQL over the tenant scope and rendered through `format_money`:

- `trial_balance(start?, end?)`: per active account `SUM(debit)`, `SUM(credit)`, `net = debit - credit` over `projected_ledger_entries` filtered by `posted_at` bounds; totals row.
- `income_statement(start?, end?)`: REVENUE and EXPENSE accounts' net activity; `net_income = revenue - expense`.
- `balance_sheet(as_of?)`: cumulative `current_balance` grouped ASSET / LIABILITY / EQUITY.
- `general_ledger(account_number, start?, end?)`: entries ordered by `posted_at, id` with a running balance.

`POST /api/v1/accounts` commits command `ACCOUNT_UPSERT {account_number, account_name, account_type, is_active?}`; its projection upserts `chart_of_accounts` honoring a real `account_type` (journal auto-upsert on insert keeps the payload's optional name/type, defaulting to ASSET/number).

## Copilot tools

`copilot::tools::TOOLS` — each `ToolSpec{name, description, parameters: json!({...JSON Schema...}), required_scope, mutating}`:

| Tool | Scope | Effect |
|---|---|---|
| list_accounts / get_account | ledger:read | chart read |
| general_ledger | ledger:read | projected entries |
| trial_balance / income_statement / balance_sheet | ledger:read | accounting reports |
| list_tax_codes / get_tax_code / compute_tax / tax_report | tax:read | tax reads / pure compute |
| list_media / get_media | media:read | media metadata / read URL |
| submit_journal_entry | ledger:write | `command_gate::submit` → `bookManualJournalEntry` |
| post_taxed_entry | tax:write | `command_gate::submit` → `postTaxedEntry` |
| create_tax_code / deactivate_tax_code | tax:write | tax-code config |
| media_upload_url / delete_media | media:write | media registry + bytes |

`invoke(registry, ctx, name, args)`: unknown tool → `NotFound`; missing scope → denied `ToolResult{status:"denied"}` (no audit, no effects — deny-by-default, mirroring the gate); argument validation → `Validation`; otherwise audit (`capability="TOOL"`, `action_kind=PRODUCED`, `operation_ref=tool name`) BEFORE execution, then dispatch.

## Media backends

`media::MediaBackend::from_env()`:

- `MEDIA_STORAGE_BACKEND=local` → `Local { root: MEDIA_STORAGE_ROOT (default `./media_store`) }`; bytes at `{root}/{object_key}`; download returns bytes directly. When `MEDIA_STORAGE_BACKEND` is unset the backend is `azure` if ALL three vault envs (`AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}`) are present, else `local`.
- `MEDIA_STORAGE_BACKEND=azure` → `Azure { settings: vault::load_vault_settings(), container: MEDIA_CONTAINER (default `media`) }`; upload via `put_block_blob`, download returns a 302-capable read-SAS URL (vault signer reused), `upload-url` mints a 15-minute create/write SAS.

Object key: `{tenant_id}/{yyyy}/{mm}/{uuid}/{sanitized}` where `sanitized` is basename-only `[A-Za-z0-9._-]` (others → `_`, empty → `file`). Uploads over `MEDIA_MAX_UPLOAD_BYTES` (default 26214400) are rejected pre-write. Registry row is inserted on the tenant-scoped transaction AFTER bytes land; a DB failure best-effort deletes the stored object (compensation).

## REST envelope

`api::ApiError{status, code, message}` → `{"error":{"code","message"}}`. Auth mirroring `graphql_handler`: canonical `auth_verifier` + `x-tenant-id` header when configured, else legacy HS256. Scopes: `ledger:read`/`ledger:write` (existing), `tax:read`/`tax:write`, `media:read`/`media:write` (new strings — tenant_assignments `granted_scopes` is `TEXT[]`, no migration needed).

## Testing

- Property tests (proptest, ≥100 cases, deadline-free): tax compute identities (`base + Σtax == gross` for inclusive; `gross == base + Σtax` exclusive; rates ≥0), journal validation acceptance/rejection, filename sanitization idempotence, tool-scope map completeness.
- Unit tests: report aggregation math on synthetic rows, tool argument validation, media key shape, ApiError rendering.
- `tests-container/tests/finance_integration.rs`: tax code insert → taxed post → tax report; media register/list/delete against a local backend; schema_diff extra-table list extended.
