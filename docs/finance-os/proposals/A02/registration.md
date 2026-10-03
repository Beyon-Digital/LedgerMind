# A02 — Registration & wiring request (controller applies)

Worker lane: `copilot` / A02 — SME domain tools, action previews,
deterministic evals. Branch `devin/a02-sme-tools` off
`finance-os/integration`. Everything below is the controller-side wiring
the lane cannot land itself (root router, `finance/copilot/mod.rs`, the
existing copilot registries are all controller-owned).

## 1. Module wiring (single line)

`apps/core/src/finance/copilot/mod.rs` — add:

```rust
pub mod sme;
```

No other lib-side edits. The module is self-contained; every `crate::*`
path it uses already exists on `finance-os/integration` HEAD
(`db::routing`, `errors`, `render`, `finance::{context, authorization,
commands, commercial, evidence, posting, receivables, payables,
settlements, reconciliation, reporting, workflow}`). Until this line
lands, the module is exercised byte-identically via `#[path]`-include in
`finance_agent_sme*.rs` — the same self-verification pattern as
`finance_agent_grounding.rs` / `finance_workflow.rs`.

## 2. Copilot tool-registry registration (controller-owned `apps/core/src/copilot/*`)

The lane's tool surface is `sme::contract::tools()` — nine
`ToolContract` rows (six `read`, three `preview`):

| id | effect | modes | capability (any-of) |
|---|---|---|---|
| `sme.cash_movement` | read | ask/analyze | `party:read` |
| `sme.ar_aging` | read | ask/analyze | `party:read` |
| `sme.ap_aging` | read | ask/analyze | `party:read` |
| `sme.customer_statement` | read | ask/analyze | `party:read` |
| `sme.vendor_statement` | read | ask/analyze | `party:read` |
| `sme.unmatched_bank_items` | read | ask/analyze | `party:read` |
| `sme.open_items` | read | ask/analyze | `party:read` |
| `sme.document_status` / `sme.bill_status` / `sme.payment_status` | read | ask/analyze | `party:read` |
| `sme.preview_record_payment` | preview | act | `payment:record` |
| `sme.preview_record_receipt` | preview | act | `payment:record` |
| `sme.preview_confirm_match` | preview | act | `bank:match` |
| `sme.preview_correct_document` | preview | act | `invoice:draft \| bill:draft` |

Entry point: `sme::invoke(&DbRegistry, &ResolvedExecutionContext, mode,
tool_id, &serde_json::Value) -> Result<ToolOutcome, SmeToolError>` —
already does the full §16.1 gate (unknown → `FEATURE_UNAVAILABLE`,
mode → `mode_denied`, capability → `missing_capability`, args →
`args_unknown` / `args_missing` / `args_invalid`). The registry wiring
only needs to:

1. list `sme::contract::tools()` on the tool-discovery surface (id,
   version, domain, description, effect class, modes, schemas per §16.1);
2. route invokes for `sme.*` ids to `sme::invoke` inside the existing
   Command_Gate advisory path — the previews produce
   `workflow.preview.create` artifacts; **no preview executes a domain
   command** (execution remains `domain command + bound approval`, §16.3).

`SmeToolError` maps onto `contracts/v1/error-vocabulary.md`: `FORBIDDEN`,
`FEATURE_UNAVAILABLE`, `DEPENDENCY`, `INVALID_ARGUMENT` — expose `code`,
`reason`, `next_action` verbatim (fields are private; accessors
`.code()` / `.reason()` / `.next_action()`).

## 3. Deterministic-eval surface

`tests-container/tests/finance_agent_sme_evals.rs` is the SME slice of
`copilot_evals.rs` (same `cases()` + PASS/FAIL report idiom, real
Postgres, no model). `copilot_evals.rs` is controller-owned, so the new
matrix lives as a sibling file; merging `sme::cases()` into
`copilot_evals::cases()` is a controller-side copy-paste if a single
suite is preferred.

## 4. No migrations, no registry edits, no goldens

- Migration ids requested: **none** (no new tables).
- `apps/core/src/copilot/*`: untouched (READ-ONLY rule kept).
- `docs/finance-os/{migrations.json,TASKS.md,progress.json}`: untouched.
- Golden fixtures / snapshots: none regenerated.

## 5. Contract deviations worth noting

- `sme.preview_*` gates are on the *propose* capability, not the execute
  capability: the correction preview gates on `invoice:draft|bill:draft`
  (what a proposing service principal can hold — SP memberships resolve
  as `DATA_ENTRY`), while the P10 artifact's bound-approval requirement
  names the write capability the approver must hold.
- `party_id` is optional on the record-payment/receipt previews — the
  preflight resolves payee + book + currency from the bound open items;
  a mismatch against a caller-supplied `party_id` answers
  `party_mismatch`, never guesses.
