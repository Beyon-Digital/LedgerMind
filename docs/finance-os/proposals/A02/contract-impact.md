# A02 — Contract impact assessment

## What the lane declares (additive surface only)

- **New tool family** `sme.*` under `finance::copilot::sme` — nine §16.1
  contracts (six read tools in `ask`/`analyze`, three preview tools in
  `act`). All ids are versioned `TOOL_VERSION` alongside the contract
  row; adding tools is additive to the registry.
- **`ToolOutcome`**: `Answer(SmeAnswer)` | `Preview(PreviewArtifact)` |
  `Unavailable { reference, reason }`. `Unavailable` is a first-class
  valid answer (§16.1), never an error and never fabricated content.
- **Errors**: `SmeToolError` onto the v1 error vocabulary
  (`FORBIDDEN`, `FEATURE_UNAVAILABLE`, `DEPENDENCY`,
  `INVALID_ARGUMENT`) with `reason` (`missing_capability:*`,
  `mode_denied:*`, `args_*:*`, `stale_version:*`, `state_unexpected:*`,
  `resource_absent`, `party_mismatch`, `book_mismatch`,
  `currency_mismatch:*`, `insufficient_residual:*`,
  `targets_exceed_amount:*`, `typed_gap:*`) and `next_action`.

## No changes to existing contracts

- `contracts/v1/*` untouched — the lane consumes `command-envelope.md`
  and `approval-binding.md`, it does not modify them.
- C08 (`finance::reporting::sme`) service outputs are surfaced
  **verbatim** in fact `detail` (aging rows keep `residual_as_of`;
  statements keep `items_residual`/`settlements_held`/`closing_balance`)
  — the read tools never recompute SME numbers.
- K03 match facts cite `recon_matches`/`recon_match_lines` rows with
  `row_version`; previews bind `expected_version` to the observed
  version (no stale-cache action, §16.2).
- `workflow.preview.create` (P10) is used as-is: `bound_digest` =
  `workflow::digest::intent_digest(PayloadView{command_type,
  contract_version: 1, entity, book, envelope_target, source_refs: [],
  approval_id: None, policy_revision: None, payload})` — identical
  material to what the eventual domain command will digest, so the
  preview's binding is the execution's binding.

## Preview intent/target shape (the durable seam)

- `intent` mirrors `ExecuteInput`: `command_type`, `contract_version: 1`,
  `entity_id`, `book_id`, `target`, `source_refs: []`, `payload`
  (the verbatim `record_payload` echo — optional slots emit `null`
  exactly as the domain service does).
- `intent.target` / P10 `target` =
  `{kind: <table>, id: <uuid>, expected_version: <row_version>}` of the
  resource the caller bound — `ap_bills` (bill resolution),
  `ap_open_items`/`ar_open_items` (direct item), `recon_matches`,
  `commercial_headers_v2`.
- `plan.extra.diff` = the typed diff rows (`residual_before` →
  `residual_after`, `row_version`, `via` — e.g. `bill:<id>` proves the
  bill→open-item resolution); `plan.intended_effects` mirrors the
  domain command's effect kinds.

## Invariants preserved

- A01 injection invariant: undeclared args (`capability_override`,
  document-supplied grants) are rejected `args_unknown` before any
  handler runs; capability checks read only the resolved context.
- Serde-free module: `serde_json` appears only under `#[cfg(test)]` in
  the lane (the module builds `serde_json::Value` through `json!` like
  every other finance lane — no `serde::Serialize` derives).
- No new tables, no catalog/migration changes, no GraphQL/REST surface.
