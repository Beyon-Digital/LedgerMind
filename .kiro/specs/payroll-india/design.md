# Payroll, India first: design

Payroll is a new finance domain lane, `apps/core/src/finance/payroll/`. PF, ESI, PT and due dates come from a runtime `payroll.` pack in the existing extension registry. TDS on salary comes from salary schedule rows added to the Phase 5d withholding pack (`tax.in-tds.in`), which this spec co-designs with the india-tax-depth spec instead of defining a second pack type. Journals go through the existing posting bridge, and approvals use the existing workflow engine. Everything the AI does goes through the existing governed gate. Salary is paid outside LedgerMind and recorded by a person; bank payment files stay with stream 4. Nothing in posted history changes: payroll adds tables and revisions, and touches no existing row.

## Review resolutions

Each objection from the adversarial review was checked against the code. R-numbers follow the order the objections were raised; duplicates are marked.

| # | Objection | Verdict | Resolution |
|---|---|---|---|
| R1 | The withholding pack type conflicts with Phase 5d (`wht.` prefix and own meta versus 5d's `tax.` prefix, `pack_type: withholding` and a `deny_unknown_fields` `Section`); the TAN is stored twice. | Real. `tax/store.rs:41` is `EXT_PREFIX = "tax."`; india-tax-depth design.md:79-82 and owner decision 15 put withholding there, and :214 leaves salary to payroll. The roadmap says payroll "reuses the Phase 5 withholding packs" (`docs/roadmap/2026-11-ai-run-suite.md:218`). | One prefix, one meta, one file: salary schedule rows `salary.<regime>.<tax-year>` are `TAX_RATE` rows in 5d's `tax.in-tds.in`, with their own closed `SalarySchedule` payload. 5d's withholding assembler gains one routing rule: a key starting with `salary.` is a schedule, every other row a `Section`. S1 depends on 5d's S7 having merged; the "whichever lands first" fallback is removed. The TAN leaves payroll settings: it is the withholding registration's number (5d requirement 7.4). Requirements 1.2, 1.8, 1.9 and 2.1; owner decision 1. |
| R2 | The payroll bank-file writer and `PAYMENT_FILE` row duplicate and contradict stream 4. | Real. suite-payments design.md:97 owns `finance/settlements/files/` and `payments.bankfile.in`; :114 says nothing else calls `vault::open` and allows an audited re-download. Stream 4 (`roadmap:214`) precedes stream 8. | Removed. Payroll has no bank-file writer, no `PAYMENT_FILE` row and never opens the vault. Salary payments are recorded by a person after paying at the bank (section 7). Salary lines in stream 4's payment runs are listed under Deferred, with the hook stream 4 would use. |
| R3 | One approval binds one `beneficiary_revision`, so a multi-employee batch cannot detect one employee's bank-detail change. | Real. `approval.rs:1100-1108` compares one scalar; `beneficiaries.rs:114-127` counts per beneficiary; `intents.rs:119-125` is single-beneficiary. | Moot: payroll no longer has a batch, an approval over beneficiaries or a release (R2, R22). When stream 4 adds salary lines, each payment-run line is one intent with one beneficiary pin, which is the shape `verify_binding` supports. Recorded in Deferred. |
| R4 | `source_version = run.row_version` at submit always goes stale because submit and decide bump the row. | Real. `approval.rs:1096-1098` refuses on any difference; `claims.rs:1371-1390` binds the draft header's stable version instead. | Runs carry `compute_version`, advanced only by prepare and recompute. Submit binds it; post observes it. State transitions bump only `row_version`. Requirement 5.1; Property 13. |
| R5 | A run can be reversed while a batch with its lines is `PREPARED` or `APPROVED`, leading to a double salary payment. | Real for the old design. | Batches are gone (R2). Reversal now checks, under lock, that no employee of the run has already been paid that line's net (`salary_already_paid`) and that no authority has been paid more than the reduced due (`statutory_already_paid`). Requirement 5.7; Property 17. |
| R6 | The Tasks inbox offers the generic `workflow.approval.decide` for payroll approvals, leaving the run stuck; no server guard. | Real. `decisions.ts:164-184` falls through to `decider: "workflow"`; mobile `TasksScreen.tsx:63-86` falls back to `/payments`; `workflow.approval.decide` has no source-kind check (`api/v2/domains/workflow.rs:19-41`, `workflow/service.rs:474`). | S6 adds a server guard: `workflow::service::decide_approval` refuses operations in a `DOMAIN_OWNED` list (`payroll.run.post`) with `approval_decided_elsewhere`. S6 routes the web row to the payroll run screen (`decider: "elsewhere"`) and leaves payroll approvals out of the mobile list until S11 adds its screens. Requirements 5.2, 10.7; Property 19. |
| R7 | Requirement 10.2 cannot hold: receipts, audit detail and approval previews are readable through generic routes with no capability check. | Real. `api/v2/domains/commands.rs:19-90` uses `wire::read_tx` with no capability; receipts expose `result` (`commands/receipts.rs:24-31`), audit exposes `detail` (`commands/audit.rs:96-103`); `list_approvals` returns `impact_preview` and `amount` to any member (`workflow.rs:397-417`, `approval.rs:40-41`); work items copy the amount into `safe_parameters` (`approval.rs:396-400`). | Two layers. (1) Payroll results, audit details and approval previews are aggregates-only by rule (requirement 10.6). (2) S6 adds `finance/authorization/restricted.rs` with `read_capability_for(operation)`, and the six generic reads replace result, detail, preview, amount and currency with `{"restricted": true}` for `payroll.*` operations when the caller lacks `payroll:read`. Property 20. |
| R8 | An adjustment's negative net delta is blocked by the negative-net rule, so overpayment recovery cannot post. | Real. Requirements 4.9, 4.10 and 5.7 contradicted each other. | `negative_net_pay` is blocking on `REGULAR` lines only. Adjustment lines are deltas and may be negative. Salary is settled against a per-employee outstanding balance, not per line, so a negative delta simply lowers the balance (to below zero means "to recover"). Requirements 4.9, 4.10, 5.8; Property 16. |
| R9 | `reach_coverage::universe()` does not chain `payroll::OPS`. | Real (`reach_coverage.rs:9`, `:14-23`, `:39-46`). | S2, the first slice with payroll commands, adds `.chain(payroll::OPS.iter())` and `use super::payroll`. Listed in the S2 files and tasks 2.5. Duplicate: R23. |
| R10 | No mechanism hides a tool entry by capability. | Real. `ToolsPage.tsx:11-12` and `AppShell.tsx:178-186` render every entry; `nav.ts` has only informational `roles`. | `ToolEntry` gains optional `requires?: string`; `ToolsPage.tsx` and `AppShell.tsx` filter on `granted_capabilities` from `getCapabilityScope` (`lib/preferences.ts:154`), the pattern `ReopenPeriodDialog.tsx:86-90` already uses. The route shows a no-access state. S2 file list updated. Requirement 11.1. |
| R11 | `payroll.run_summary` must be an SME tool contract. | Real (`enterprise/profiles.rs:239-248`, `sme/contract.rs:218`; the `read_tool!` macro hard-codes `party:read`). | Renamed `sme.payroll_run_summary`, a hand-written `ToolContract` in `sme/contract.rs` with capability `payroll:read`, dispatched in `sme/mod.rs`, aggregates only. S10 files. Requirement 9.4. |
| R12 | "Create missing accounts" can silently adopt an unrelated account; accounts are not per book. | Real (`accounting/service.rs:143-146`, `:161-170`: `ON CONFLICT (account_number) DO NOTHING`, no book column). | Provisioning looks each number up first and refuses `account_number_taken`; the account map checks type per role and requires a distinct `SALARY_PAYABLE`. Requirement 2.2 says "workspace chart". Property 23. |
| R13 | A beneficiary's `secret_ref` may be a payment token and its currency may not be INR. | Real (`master_data/types.rs:315-316`, `vault.rs:137`). | Payroll no longer opens the vault (R2), so the vault-ref check belongs to stream 4's file writer. Enrolment now refuses a non-INR beneficiary (`beneficiary_currency_mismatch`). Requirement 3.3. |
| R14 | The missing-PAN rules contradict each other. | Real (old 4.8, 4.10 and Property 9). | One rule: no PAN and zero annual tax gives zero TDS with warning `pan_missing`; otherwise TDS is the larger of the regular amount and the no-PAN rate on the month's taxable salary, with warning `pan_missing_higher_rate`. Missing PAN is never blocking. Requirement 4.8; Property 10. |
| R15 | Internal contradictions: (a) assignment inclusion, (b) `paid_amount`, (c) Property 13 versus reverse, (d) `journal.rs` slice, (e) Property 17 assumes an exclusive payable account. | Real, all five. | (a) Every overlapping employee gets a line; no assignment is blocking (4.1). (b) `paid_amount` and `hold` removed from the line. (c) Property 14 freezes lines and trace, and the header except the one `REVERSED` transition (5.6). (d) `journal.rs` plan functions land in S4 (pure); commit wiring lands in S7. (e) Property 16 is stated over payroll's own journals (ids recorded on runs and payments), plus the distinct-account rule in 2.2. |
| R16 | Duplicate of R5. | Real. | As R5. |
| R17 | Duplicate of R3. | Real. | As R3. |
| R18 | Any member can approve an AI-prepared payroll run and read its shared preview. | Real. `approver_spec_from(None)` gives `any_member` (`act_gate.rs:140-146`); `approval.rs:887`, `:961`; the view lands in the shared row (`reach/tool.rs:168-176`, `act_gate.rs:1060-1100`). | (1) `ReachTool` gains `approver_capability()` (default `None`); the gate adds `required_capability` to the stored spec, and `check_eligibility` and `eligible_user_ids` (`approval.rs:859-935`) require it in addition to the spec's kind. Absent field, unchanged behaviour. The payroll tool returns `payroll:prepare`. (2) Names and codes are gone from the view (R27). (3) R7's redaction hides totals from non-holders. Requirement 9.2; Property 22. |
| R19 | Post checks only the digest, so stale YTD figures can post wrong TDS; Property 12 cannot hold. | Real. | Post recomputes every line from current inputs, revisions and YTD with the pinned pack versions and refuses `APPROVAL_STALE` `run_basis_moved` unless the recomputed digest equals the bound one. A stale run is withdrawn (`payroll.run.withdraw`, new), recomputed and resubmitted. A later pack version is not staleness (pins hold, 1.6). An `earlier_month_unposted` warning flags the usual cause. Requirements 4.10, 5.3, 5.4; Property 13 restated. |
| R20 | Statutory outstanding can go negative after a payment, falsifying Property 18. | Real. | Reversal refuses when it would leave an authority paid in excess (`statutory_already_paid`); a negative adjustment may legitimately leave an excess, which is shown as "Paid in excess" and never refunded by payroll. Property 18 is restated as an exact identity (due − paid, either sign) plus "a payment never exceeds the positive outstanding". Requirements 8.1, 8.2. |
| R21 | Netting of negative adjustments into payments is not recorded. | Real for the old line-based batches. | Payments are recorded per employee against the derived employee outstanding (sum of posted net, either sign, minus unreversed payments). No per-line allocation exists to lose, and reversing a payment restores the balance. Property 16. |
| R22 | Salary payment batches and bank files exceed this stream's scope and build a parallel pipeline. | Real (`roadmap:214`, `:218`; AGENTS.md hard-cutover paragraph). | Batches, release and the bank file are deferred to stream 4. Payroll keeps only the recorded settlement journal, which is ledger posting inside this stream's scope. Duplicate in substance of R2. |
| R23 | Duplicate of R9. | Real. | As R9. |
| R24 | Several properties are split across test kinds; Property 22 is vitest while the header says proptest; Property 19 leans on non-property tests. | Real. | Properties were split so that each maps to exactly one property-based test function in one named file. Rust properties use proptest; the one web property uses fast-check, and the header says so. A container property's single test function is also called by the private-Postgres twin; that is the same test, not a second one. Example tests are listed separately as "supporting". |
| R25 | `format_money` in the digest rounds rates, so different rates can share a digest. | Real (`render.rs:27-28`). | Money is written through `format_money` only after a scale check (more than 4 places is refused); rates, days and other decimals are written as exact normalised text. Rates are stored with up to 10 fractional digits. Requirement 4.14; Property 11. |
| R26 | Requirements let the AI prepare adjustments; the design does not. | Real. | Requirement 5.8 now says a person only; the tool schema stays `REGULAR` only. |
| R27 | Employee names reach the model unfenced. | Real. | The model, the approval row and the preview carry counts per reason code only: no names and no codes. Requirement 9.5; Property 21. |
| R28 | Release has two entry points, one outside `wire::command`. | Real for the old design. | Moot: release is removed (R2). |
| R29 | A held line can never be paid; `paid_amount` listed and not stored. | Real. | `hold` is removed; the person picks which employees to pay when recording a payment, and unpaid amounts stay in the employee outstanding. `paid_amount` is removed (R15b). |
| R30 | "Submit" copy and two primary actions break DESIGN.md. | Real (`DESIGN.md:105`, `:150`). | Labels are "Send for approval", "Approve" (primary) with "Reject" (secondary), "Post to ledger", "Withdraw" (secondary). One primary per state. Requirement 11.2. |

No objection was rejected outright. R3, R13, R17 and R28 are resolved by removing the feature they applied to rather than by patching it.

## Findings that shaped the design

1. **Phase 5d owns the withholding pack type.** `tax::store::load_catalog_tx` (`apps/core/src/tax/store.rs:580-602`) assembles every active `tax.` pack (`store.rs:41`) and puts any shape it cannot assemble in `rejected` (`store.rs:593-597`). The india-tax-depth spec adds `pack_type: withholding` to the `tax-pack-meta` row and a withholding assembler (its design section 7). Salary schedules ride in that same pack as a second row family. Statutory PF, ESI and PT rules are not tax, so they use their own `payroll.` prefix, read through `install::active_packs_with_rows_tx(tx, entity, prefix)` (`apps/core/src/finance/extensions/install.rs:138`). Pack ids only need to be slugs (`apps/core/src/finance/extensions/manifest.rs:310-312`).
2. **Pinned versions come from registrations.** Tax registrations pin `pack_version` (`apps/core/src/tax/registrations.rs:71`, `:659-674`), and `store::load_pinned_tx` (`store.rs:606`) reads a pinned version. Payroll reads salary schedules from the version pinned by the entity's withholding registration, and pins its `payroll.` pack versions per run through `pack_version_with_rows_tx` (`install.rs:172`).
3. **The extension registry already has the row kinds.** `ConfigRowKind` has `TAX_RATE`, `RETURN_FORM` and `REPORTING_MAP` (`apps/core/src/finance/extensions/types.rs:170-200`). Seeding goes through `install_reviewed_pack_tx` (`install.rs:38`). No new pack table is needed.
4. **`payments.prepare` cannot pay an employee, and stream 4 will not either as designed.** It needs live AP open items (`apps/core/src/finance/settlements/intents.rs:84-99`) and a `VENDOR` payee (`intents.rs:119`, `:264-283`). The stream 4 payment-run design is a batch of those intents (suite-payments design.md:9-10). So payroll records salary settlements itself, and salary lines in payment runs are a stream 4 extension (Deferred).
5. **Employees are already PAYEE parties.** Expense claims validate an active party with an open `PAYEE` role (`apps/core/src/finance/expenses/claims.rs:300-316`), and the web already has an employee picker (`apps/web/src/features/expenses/EmployeePicker.tsx`, `apps/web/src/features/expenses/api.ts:108-117`).
6. **The approval-bound post pattern exists, with a stable bound version.** `expenses.claim.post` verifies and consumes the binding while posting and binds the draft header's version, which does not move on claim state changes (`claims.rs:1366-1390`). `verify_binding` refuses on any `source_version` difference (`apps/core/src/finance/workflow/approval.rs:1096-1098`). Payroll binds a `compute_version` for the same reason.
7. **Generic decisions and reads are not domain-aware.** `workflow.approval.decide` decides any approval (`apps/core/src/api/v2/domains/workflow.rs:19-41`, `workflow/service.rs:474`). The web inbox already knows that some decisions belong "elsewhere" (`apps/web/src/features/tasks/decisions.ts:29-35`). Generic receipt, audit and approval reads check no capability (`api/v2/domains/commands.rs:19-90`, `workflow.rs:397-417`). Payroll adds a domain-owned decision guard and a restricted-read rule (S6).
8. **Approver eligibility is a single kind today.** `check_eligibility` and `eligible_user_ids` switch on one `kind` (`approval.rs:859-935`), and a held AI write with no policy requirement gets `any_member` (`apps/core/src/finance/copilot/act_gate.rs:140-146`, `:1287-1292`). An additive `required_capability` field closes that gap for sensitive tools.
9. **Hand-written v2 surfaces live outside the generated catalog.** `api/v2/ops.rs` is generator output (`apps/core/src/api/v2/ops.rs:1`). New domains add their own `OPS` and `READS`, as `api/v2/tax.rs:18-37` and `api/v2/suite/mod.rs:22-33` do; `meta.rs` chains them (`apps/core/src/api/v2/meta.rs:95-110`), and so must `reach_coverage::universe()` (`apps/core/src/api/v2/reach_coverage.rs:14-23`).
10. **Fixed account roles are DB-checked.** `AccountRole` is a closed enum (`apps/core/src/finance/commercial/master_data/types.rs:481-492`) with a CHECK (`apps/core/migrations/tenant_template/src/m20261002_000122_create_master_data_tables.sql:357`). Payroll keeps its own account map in its settings revision. `insert_chart_account` reuses any existing number (`apps/core/src/accounting/service.rs:143-170`), so provisioning checks first.
11. **Profile tools must be SME contracts.** `validate_profiles` requires every profile tool to resolve in `sme::contract::contract` (`apps/core/src/finance/copilot/enterprise/profiles.rs:239-248`, `apps/core/src/finance/copilot/sme/contract.rs:218`).

## Module layout

```
apps/core/src/tax/withholding/        (owned by Phase 5d; S1 adds:)
  salary.rs     SalarySchedule (closed), annual_tax(), monthly_tds()   pure
  (one routing branch in 5d's assembler: key "salary." -> SalarySchedule)
apps/core/src/tax/packs/in-tds.json   (5d's file; S1 adds a version with salary.* rows)
apps/core/src/finance/payroll/
  mod.rs  error.rs  types.rs  digest.rs  rows.rs  rowutil.rs  ddl.rs
  pack.rs       statutory pack types and validation (pure)
  store.rs      prefix "payroll.", assemble/export, ensure_bundled_tx, load_active_tx
  packs/in-statutory.json
  setup.rs      settings, account map and provisioning, components, structures
  employees.rs  enrol, revise, assignments, declarations
  compute.rs    pure engine: proration, PF, ESI, PT, TDS call, net, exceptions
  journal.rs    pure plans (S4): run, reversal, salary settlement, liability settlement
  runs.rs       prepare, recompute, discard, submit, withdraw, decide, post, reverse
  salary_payments.rs   outstanding, record_payment, reverse_payment
  liabilities.rs       due, paid, record_payment, reverse_payment
  payslip.rs    payslip read model
  service.rs    uow wiring per command
  migrations/   tenant.sql (byte-identical to the tenant-template .sql files)
apps/core/src/finance/authorization/restricted.rs   (S6) read_capability_for(operation)
apps/core/src/api/v2/payroll.rs       OPS, READS, routes
apps/core/src/finance/copilot/reach/tools/payroll_prepare.rs   (S10)
```

## Data model (new tenant-template migrations, numbered at build time)

Each migration has the `.rs` and `.sql` pair, like `m20261119_000161_item_master_links.rs`, with a `down` that refuses. Each table has `entity_id` (FK `legal_entity_profile`), `row_version` and `created_command_id`. Money columns are `NUMERIC(28,4)`, and days are `NUMERIC(5,1)`. Rates are `TEXT` validated as decimals with at most 10 fractional digits. "Append-only" means a `BEFORE UPDATE OR DELETE` trigger that raises an exception, plus a no-truncate trigger, as in `m20261118_000156_bank_detail_vault.sql`.

1. **`payroll_setup`** (S2):
   - `payroll_settings_revisions`: revision, book_id, frequency CHECK 'MONTHLY', pay_day, pf_establishment_code, esi_employer_code, pt_registrations JSONB, funding_bank_account_id, account_map JSONB. Append-only. No TAN.
   - `payroll_components`: code UNIQUE per entity, name, kind CHECK, flags, calc_kind CHECK ('FIXED','PERCENT_OF'), percent_of_code, rate TEXT, override accounts, retired_from.
   - `payroll_structures` and `payroll_structure_revisions`: effective_from, components JSONB, append-only.
2. **`payroll_employees`** (S3):
   - `payroll_employees`: party_id UNIQUE per entity, employee_code UNIQUE per entity with a CHECK on the pattern.
   - `payroll_employee_revisions`: effective_from, joined_on, exit_on, work_state, pt_category, pf_member, uan, pf_on_actual, esi_number, beneficiary_id NULL. Append-only.
   - `payroll_assignments`: effective_from, structure_revision_id, component_amounts JSONB of decimal strings. Append-only.
   - `payroll_tax_declarations`: tax_year, regime CHECK, prev_taxable, prev_tds, other_income, old_regime_deductions. Append-only.
3. **`payroll_runs`** (S5):
   - `payroll_runs`: run_id, period_month DATE (first of month), kind CHECK, state CHECK, compute_version BIGINT, digest, pack pins JSONB, approval_id, journal_id, reversal_journal_id, totals. A partial UNIQUE index on `(entity_id, period_month)` WHERE `kind='REGULAR' AND state NOT IN ('DISCARDED','REVERSED')`. A guard trigger allows only the legal transitions; it lets `compute_version`, `digest` and lines change only in `DRAFT`, and once `POSTED` freezes every column except the transition to `REVERSED` with its journal id.
   - `payroll_run_lines`: employee_id, inputs JSONB, components JSONB (code, kind, amount text), pf, esi, pt, tds, employer amounts, net, exceptions JSONB, trace JSONB. Writable only while the parent run is `DRAFT` (trigger).
   - `payroll_run_events`: append-only, seq, kind, detail, command_id.
4. **`payroll_salary_payments`** (S8):
   - `payroll_salary_payments`: payment_id, paid_on, funding_bank_account_id, reference, total, journal_id. Append-only.
   - `payroll_salary_payment_lines`: payment_id, employee_id, amount CHECK > 0. Append-only.
   - `payroll_salary_payment_reversals`: payment_id UNIQUE, reason, reversed_on, journal_id. Append-only.
5. **`payroll_liabilities`** (S9):
   - `payroll_liability_payments`: authority, period_month, amount CHECK > 0, paid_on, challan_ref, funding_bank_account_id, evidence_id, journal_id. Append-only.
   - `payroll_liability_payment_reversals`: payment_id UNIQUE, reason, reversed_on, journal_id. Append-only.

`apps/core/tests-container/tests/schema_diff.rs` gains each new table, in sorted order, in the slice that adds it.

## Packs

### Salary schedule rows in the withholding pack (`tax.in-tds.in`, S1)

The pack, its meta row (`pack_type: withholding`), its seeding and its registration are Phase 5d's (india-tax-depth design section 7). S1 adds:

- `TAX_RATE` rows keyed `salary.<regime>.<tax-year>`. The payload is a `SalarySchedule` with `#[serde(deny_unknown_fields)]`: slabs `[ {from, to|null, rate} ]`, `standard_deduction`, `rebate {max_taxable, max_rebate, marginal_relief}`, `surcharge [ {above, rate} ]` with `marginal_relief`, `cess_rate`, `no_pan_rate`, `rounding`, `default: bool`, `statutory_ref`. The row window is the tax year, using the same end-date mapping as `tax/store.rs:13-18`.
- One routing branch in 5d's withholding assembler: a `TAX_RATE` row whose key starts with `salary.` decodes as a `SalarySchedule`, and every other row decodes as a 5d `Section`, as before. No Phase 5d section key starts with `salary.`, so 5d's rows are unaffected.
- `WithholdingDescriptor` gains `salary: Vec<SalarySchedule>` (`serde(default)`), so a descriptor with no salary rows round-trips unchanged.
- A new bundled version of `tax/packs/in-tds.json` with the salary rows, installed by `ensure_bundled_tx` (`store.rs:635`). Registrations stay pinned until a person upgrades them (`registrations.rs:834`).

`annual_tax(schedule, taxable) -> Decimal` is pure, works only in decimals, and applies marginal relief so that tax never rises by more than the income above a rebate or surcharge threshold.

### Statutory pack (`payroll.in-statutory.in`, S1)

Its rows:

- `REPORTING_MAP` `payroll-pack-meta` (schema `payroll-pack/1`).
- `TAX_RATE` `pf` (rates, ceilings, bases, `allow_actual_wage`, rounding per amount).
- `TAX_RATE` `esi` (rates, threshold, periods `[[4,9],[10,3]]`, `exempt_daily_wage`, rounding `CEIL_RUPEE`).
- `TAX_RATE` `pt.<state>` (categories, slabs, month overrides, `annual_cap`, or `{ "none": true }`).
- `RETURN_FORM` `due.<authority>` (due day, month exceptions; used only for the due calendar).

Rounding modes are a closed set: `NEAREST_RUPEE`, `CEIL_RUPEE`, `PAISA`. Every payload is `deny_unknown_fields`.

**Seed values and provenance.** The bundled JSON carries the values in force for the current tax year, with `source_refs` to the official EPFO, ESIC, state PT and CBDT notifications. A reviewer checks each value at the S1 pull request and records the check in the provenance `accessed_on`. This spec deliberately states no figure as fact. Seeded PT states are Maharashtra and Karnataka, with an explicit `none` rule for states that levy no PT (owner decision 10).

## Calculation engine (`finance/payroll/compute.rs`, S4)

The engine is a pure function:

```
compute_line(ctx: LineContext) -> LineResult
  LineContext { kind, month, days_in_month, employed_from, employed_to, lop_days,
                assignment?, structure_revision?, one_offs, deltas (adjustment only),
                employee_revision, declaration?, pan_valid,
                ytd (taxable, tds, pt_paid, months_elapsed),
                pf_rule, esi_rule (+ coverage decided at period start), pt_rule, salary_schedule }
  LineResult { components[], pf{ee, er_epf, eps, edli, admin}, esi{ee, er}, pt, tds,
               gross, deductions, employer_cost, net, exceptions[], trace }
```

1. **Paid days.** `paid_days = employed_days_in_month − lop_days`. Proration rounds to paisa, half away from zero (requirement 4.4).
2. **PERCENT_OF.** Components resolve in topological order. A cycle is refused when the structure is saved (S2).
3. **Wage bases.** PF, ESI and PT wages are flag sums over prorated earnings, plus flagged one-offs.
4. **PF and ESI** follow requirements 4.5 and 4.6. ESI coverage for the period reads the first-month ESI wage of the contribution period from posted runs, else from this run.
5. **PT.** The slab comes from the work state and month; the cap uses `ytd.pt_paid`.
6. **TDS.** `tax::withholding::salary::monthly_tds(...)` applies requirement 4.8, including the no-PAN rule.
7. **Net pay and exceptions** follow requirements 4.9 and 4.10. For an `ADJUSTMENT` line the engine takes the person's deltas as given and only sums them; it does not recompute statutory amounts.

`run_digest(run)` is a SHA-256 over canonical JSON of the sorted lines, the pack pins and the inputs (requirement 4.14): object keys sorted, money through `format_money` after a scale check, every other decimal as `Decimal::normalize()` text.

## Commands

All commands go through `wire::command` and `uow::execute`. "Cap" is the boundary capability in `authority.rs` (rows sorted, binary-searched at `authority.rs:1003-1008`). "Reach" is the row in `reach/decisions.rs`.

| Operation | Cap | Reach | Effect |
|---|---|---|---|
| `payroll.settings.save` | payroll:manage | Exclude | settings revision (+ optional account provisioning) |
| `payroll.component.upsert` | payroll:manage | Exclude | component row or retirement |
| `payroll.structure.revise` | payroll:manage | Exclude | structure revision |
| `payroll.employee.enroll` | payroll:manage | Exclude | employee + first revision |
| `payroll.employee.revise` | payroll:manage | Exclude | employee revision (incl. exit) |
| `payroll.assignment.revise` | payroll:manage | Exclude | assignment revision |
| `payroll.declaration.revise` | payroll:manage | Exclude | declaration revision |
| `payroll.run.prepare` | payroll:prepare | Offer | DRAFT run + lines (REGULAR, or ADJUSTMENT by a person) |
| `payroll.run.recompute` | payroll:prepare | Planned | recomputed DRAFT lines, new digest, compute_version + 1 |
| `payroll.run.discard` | payroll:prepare | Planned | DISCARDED |
| `payroll.run.submit` | payroll:prepare | Always | approval request bound to digest and compute_version; SUBMITTED |
| `payroll.run.withdraw` | payroll:prepare | Always | approval revoked; DRAFT |
| `payroll.run.decide` | payroll:approve | Exclude | APPROVED or back to DRAFT |
| `payroll.run.post` | payroll:approve | Always | recompute check, journal; POSTED |
| `payroll.run.reverse` | payroll:approve | Always | reversing journal; REVERSED |
| `payroll.salary.record_payment` | payment:record | Always | payment rows + settlement journal |
| `payroll.salary.reverse_payment` | payment:record | Always | reversal row + negating journal |
| `payroll.liability.record_payment` | payment:record | Always | payment row + settlement journal |
| `payroll.liability.reverse_payment` | payment:record | Always | reversal row + negating journal |

The four payment operations also require `payroll:read` inside the domain service, so a payment recorder without payroll visibility cannot see salaries. The only `Offer` and `Planned` rows (`payroll.run.prepare`, `recompute`, `discard`) pass the lints at `reach_coverage.rs:130-168`: no administrative capability and not approval-bound. `payroll.run.withdraw` revokes an approval but does not decide one, so it is `Always`, not `Exclude`.

**Results and audit (requirement 10.6).** Every handler returns `{run_id | payment_id, state, compute_version?, employee_count, totals{gross, deductions, employer_cost, net} | total}`. Audit details carry the same. `service.rs` builds both through one function, `public_summary(...)`, which takes only run or payment aggregates, so a per-line value cannot reach a receipt by accident.

### Posting (`journal.rs`)

The plans are pure and land in S4; commit wiring lands in S7 to S9.

- `plan_run_journal(totals_by_account) -> Vec<Value>` builds aggregated lines from the settings revision's account map (requirement 5.5). A negative account total on an adjustment run goes on the opposite side.
- `plan_reversal(plan)` negates every line.
- `plan_salary_settlement(total)` debits salary payable and credits the funding account's `ledger_account_id` (`apps/core/src/finance/banking/types.rs:117`). `plan_liability_settlement(authority, total)` debits the authority's payable account instead.
- `commit` uses the synthetic `journal.post` invocation with a derived idempotency key and command identity, exactly as `commit_journal` does (`commercial/documents/posting.rs:298-338`). The bridge enforces period state, account validity and balance (`posting/bridge.rs:1-22`). Every journal id is stored on the payroll row that caused it, which is what Property 16 sums over.

### Run approval (`runs.rs`)

- **`submit`** refuses with blocking exceptions, then calls `approval::request` (`approval.rs:237`) with operation `payroll.run.post`, `bound_digest = run.digest`, `source_kind = "payroll_runs"`, `source_id = run_id`, `source_version = run.compute_version`, `amount = None`, `impact_preview = {month, kind, employee_count}`, `create_work_item = true`, and approver spec `{kind: capability, capability: "payroll:approve", sod: "requester_neq_approver"}` (vocabulary at `claims.rs:1063`).
- **`decide`** locks the run, calls `approval::decide` (`approval.rs:484`) with the existing SoD and waiver rules, and moves the run to `APPROVED` or back to `DRAFT` in the same transaction.
- **`withdraw`** calls `approval::revoke` (`approval.rs:1167`) and returns the run to `DRAFT`.
- **`post`** locks the run, calls `verify_binding` with `ObservedFacts { source_version: Some(run.compute_version), .. }`, rebuilds every `LineContext` from current rows (inputs, revisions effective for the month, YTD from posted runs, the run's pinned pack versions), recomputes, and compares the digest. On a mismatch it refuses `APPROVAL_STALE` `run_basis_moved` before consuming. Then `consume_binding`, the journal commit, and `POSTED`.
- **`reverse`** locks the run and the employees' payment rows, computes each employee outstanding and each authority's paid and due for the month, refuses `salary_already_paid` or `statutory_already_paid` (requirement 5.7), and otherwise commits the reversal on the later of today and the period end.

### Domain-owned decisions and restricted reads (S6)

- `workflow/service.rs` gains `const DOMAIN_OWNED: &[&str] = &["payroll.run.post"]`. `decide_approval` (`service.rs:474`) loads the approval and refuses an operation in that list with `FORBIDDEN` `approval_decided_elsewhere` before `approval::decide` runs. `decide_approval_by_policy` (`service.rs:550`) gets the same check. Existing operations are not in the list, so their behaviour is unchanged.
- `approval.rs` honours an optional `required_capability` in `approver_spec`: `check_eligibility` and `eligible_user_ids` (`approval.rs:859-935`) require it in addition to the spec's `kind`. Specs without the field behave as today.
- `finance/authorization/restricted.rs`: `read_capability_for(operation) -> Option<&'static str>` returns `payroll:read` for `payroll.*` and `None` otherwise. The generic reads in `api/v2/domains/commands.rs` (`get_receipt`, `read_receipt`, `list_audit_for_command`) and `workflow/service.rs` (`get_approval`, `list_approvals`, `list_work_items`) apply it per row: when the caller lacks the capability, `result`, `detail`, `impact_preview` and `safe_parameters` become `{"restricted": true}`, and `amount` and `currency` become null. Ids, operation and state stay visible so the inbox can still route.
- Web `features/tasks/decisions.ts`: `approvalKind` maps `payroll.run.post` to `{title: "Approve a payroll run", decider: "elsewhere"}`, and `approvalHref` links to `/app/tools/payroll?run=<source_id>`. Other `payroll.*` approvals (the AI's held prepare) map to `{title: "Approve a payroll draft", decider: "workflow"}`; their eligibility is enforced by `required_capability`.
- Mobile `screens/tasks/TasksScreen.tsx`: approvals whose operation starts with `payroll.` are left out of the list until S11.

### Salary payments (`salary_payments.rs`, S8)

- **`outstanding(tx, employee_ids)`**: one query summing `net` over lines of `POSTED` runs (regular and adjustment) minus unreversed payment lines, per employee. Never stored.
- **`record_payment`** locks the employees' rows in `payroll_employees` in id order (the serialisation point for payments and reversals), computes outstanding, refuses any amount above it (`amount_exceeds_outstanding`), appends the payment and lines, and commits the settlement journal.
- **`reverse_payment`** locks the payment and its employees, refuses a second reversal, appends the reversal row and commits the negating journal.

### Statutory liabilities (`liabilities.rs`, S9)

`due(authority, month)` sums the run lines' statutory amounts for posted runs of that month (adjustment deltas included, reversed runs excluded); `paid` sums unreversed payments. `record_payment` locks a per-entity advisory key on `(authority, month)`, refuses `amount_exceeds_outstanding`, and commits the settlement journal. `reverse_payment` mirrors salary.

### AI preparation (S10)

- **`ReachTool` hook.** `reach/tool.rs` gains `fn approver_capability(&self) -> Option<&'static str> { None }`. At `act_gate.rs:1287-1292`, for a held (not policy-decided) write, the gate inserts `required_capability` into the stored spec when the tool returns one. No existing tool returns one, so existing approvals are unchanged.
- **The tool `payroll.prepare_run`** (`reach/tools/payroll_prepare.rs`): `op = "payroll.run.prepare"`, `review = Policy`, `amount_bearing = true`, `undo = CreationOnly` (the person discards the draft), `groups = ["payroll"]`, `required_scope = "ledger:write"`, `caps_all = ["payroll:prepare", "payroll:read"]`, `approver_capability = Some("payroll:prepare")`. Schema `{ month: "YYYY-MM" }`, closed; the tool pins `kind: "REGULAR"`. `facts` computes the run in a read transaction with the pure engine and returns the total net amount, `INR` and `period_open` for the period-end date (the query at `act_gate.rs:430-456`). `readable`, `approval_view` and the model-visible result carry month, employee count, totals and counts per reason code only (requirement 9.5).
- **Profile and read tool.** `enterprise/profiles.rs` gains `agent.payroll_specialist` with tools `["sme.payroll_run_summary"]`, a ceiling of `payroll:prepare` and `payroll:read`, and effect `Preview`. `sme/contract.rs` gains a hand-written `ToolContract` for `sme.payroll_run_summary` (capability `payroll:read`, `EffectClass::Read`, read modes), dispatched in `sme/mod.rs` to `payroll::service::run_summary` (aggregates only). `reach/grants.rs` grants groups `["payroll", "memory"]`. The offered-set test (`reach_coverage.rs:97-113`) is updated deliberately.

### Reads (`api/v2/payroll.rs` READS, all `payroll:read`, all `wire::read_tx_prepared` with pack seeding as `api/v2/tax.rs:58-71`)

`payroll/packs`, `payroll/settings`, `payroll/components`, `payroll/structures`, `payroll/employees`, `payroll/employee`, `payroll/runs`, `payroll/run`, `payroll/run_lines`, `payroll/payslip`, `payroll/outstanding`, `payroll/salary_payments`, `payroll/liabilities` and `payroll/due_calendar`. Money is decimal text, PAN is masked, and beneficiaries appear only as `account_display`. The TAN shown in settings comes from the withholding registration.

## Registers, salary runs and privacy (25 December 2026)

This section overrides the rest of this document where they differ.

**One run, two sources.** `payroll_runs.source` is `REGISTER` or `COMPUTED`. The tables of S2 (settings), S3 (employees), S5 (runs) and S8 (salary payments) therefore ship with the register import, in `m20261225_000446_payroll.sql`; the calculation slices add to them.

```
finance/payroll/
  access.rs     who may use payroll, and from where
  register.rs   pure: suggest columns, read rows, checks in words
  registers.rs  read, map, discard, accept
  setup.rs      settings revisions and the account map
  employees.rs  enrol (many at once), revise
  journal.rs    pure: the month's journal
  runs.rs       submit, withdraw, decide, post, reverse, discard
  pay.rs        what is owed, salary payment runs, payments recorded and reversed
  reads.rs      every payroll read
api/v2/payroll.rs   routes; not in suite/reads.rs, whose reads are offered to the assistant
```

**Why the file is not media.** Media and evidence are readable with `media:read` and `evidence:read`, which many roles hold. The cells go straight into `payroll_registers.grid`, and the SHA-256 on the receipt says which file it was.

**Salary payment runs.** `payment_runs.purpose` is `BILLS` or `SALARY`. A salary line names an employee, a beneficiary and its revision instead of an intent. Export locks the employees, checks that each is still owed the amount and that the bank details are the ones the run was made with, and then builds the file with the same writers. There is one file pipeline, as the hard-cutover directive requires.

**What stops each way out**

| Way out | What stops it | Test |
|---|---|---|
| A role without the capability | `access::require` first in every command and read; `payroll:*` held by owner and admin only, and by a custom role only if the owner adds it; a firm's staff only if the client's ceiling for the firm holds it | Property 24, Property 27 |
| An API key or service principal | `NEVER_FOR_KEYS`; person-only | Property 27 |
| The assistant reading | payroll reads are outside the generated registry; `access::require` refuses the assistant's channel even for the owner | Property 27, `no_payroll_read_is_offered` |
| The assistant writing | every row is `Exclude`; the gate refuses the prefix `payroll.` | Property 14 of ai-first-surface over `PERSON_ONLY_OPS`, reach coverage |
| Payment-run reads (offered to the assistant) | their SQL asks for purpose `BILLS` | Property 28 |
| Receipts, audit, effects, approvals, work items | results and refusals are ids and states; the approval binds a digest and previews the month only; notes stay in `payroll_run_events` | Property 28 |
| Payload digests | a digest of a guessable amount could be tried out, so employee ids are random and never leave payroll reads | by construction |
| Webhooks | bodies are ids; no event lists a payroll operation | `no_event_names_payroll` |
| Logs | no logging call in `finance/payroll`; pay types print a placeholder; query logging is off (`db/registry.rs`) | `payroll_writes_no_logs`, Property 26 |
| Media and search | the file is never stored as media; search covers documents, contacts and accounts | by construction |
| The ledger | one journal per month and per payment run, by account, naming the month only | Property 12, Property 28 |
| Browser caches | payroll reads answer `no-store` | DB test |

**What is not stopped, and why.** The month's totals are in the books, as they must be; with one employee the total is that person's pay. A bank statement's own text may name an employee and an amount, and whoever may read the statement (and the assistant working for them) sees that. The owner's own export of the whole workspace includes payroll. An employee's name is in Contacts, as a payee; their pay is not.

**Properties**

- **Property 26: a register is read exactly or not at all.** For any rows and any order and split of columns, writing them as CSV, confirming the columns and reading them back gives the same amounts; changing one figure gives a stopping problem on that row. Validates: Requirements 12.2, 12.3. [`payroll/register.rs`: `property_26_a_register_is_read_exactly_or_refused`]
- **Property 27: only a person with the capability, in the app.** For any principal kind, channel and set of capabilities, access is given exactly to a person on the app's own channel who holds the capability. Validates: Requirement 14.1. [`payroll/access.rs`: `property_27_only_a_person_with_the_capability_in_the_app`]
- **Property 28: nothing about pay leaves payroll.** For any register taken through its whole life, no receipt, effect, audit row, approval, work item, evidence row, webhook delivery, and no answer to a member without payroll, holds a name, an individual amount or a total from it, except the month's journal totals in the ledger. Validates: Requirements 14.3, 14.5, 14.6, 14.7. [`tests/payroll_db.rs`: `property_28_nothing_about_pay_leaves_payroll`]
- **Property 29: accepted rows are the run.** For any clean register, the run's lines, its journal and what each employee is owed all follow from the rows, and reversing leaves every payroll account at zero. Validates: Requirements 12.4, 12.6, 5.5, 5.7. [`tests/payroll_db.rs`: `property_29_a_register_becomes_the_months_journal`]
- **Property 30: nobody is paid twice.** For any sequence of salary runs, returns, recorded and reversed payments, what is in open runs plus what is paid never exceeds what an employee is owed. Validates: Requirements 13.1, 13.2, 7.1, 7.2. [`tests/payroll_db.rs`: `property_30_nobody_is_paid_more_than_they_are_owed`]

## The calculation as built (25 December 2026)

This section overrides the rest of this document where they differ.

- **Income-tax schedules are in payroll's own pack** (`payroll.in-statutory.in`, rows `salary.<regime>.<tax-year>`), not in `tax.in-tds.in`. No withholding pack is bundled: the pages that state the section rates refused us, so there is nothing to add rows to, and a pack with salary rows and no sections would show every workspace a withholding pack that withholds nothing. The rows have the shape of requirement 1.8 and can move when that pack exists. Preparing a run therefore does not ask for a withholding registration (requirement 1.2).
- **Figures are off until a person reviews them.** `payroll.rules.review` installs the bundled version through the extension registry with that person as the reviewer. Nothing is seeded (this replaces requirement 1.3 and Property 4). `payroll/rules` shows each figure with its source, marked approximate.
- **Only payroll changes payroll's figures.** The general extension commands, which ask for `policy:manage`, refuse a pack whose id starts with `payroll.`, and a row nobody reviewed is not read.
- **An account that still holds what is owed cannot be changed** in the settings, or a payment would leave the old one and the new one both wrong.
- **Anything that would change a line after approval sends the run back**, a warning included: adding somebody's bank details after approval is refused at posting with `run_basis_moved`.
- **A run follows the figures in use when it is prepared or computed again**, and is posted with the version it is pinned to.
- **A state we have no figures for is a warning** (`pt_figures_missing`), not "no tax": no official list of states without professional tax was found. The category `EXEMPT` is for a person the state exempts.
- **The PF administrative charge is left out** and every line of a PF member says so (`pf_admin_charge_left_out`), until an official figure is found.
- **An employee's structure entry carries how it is calculated**, not the component; a component carries what it counts towards. Component account overrides (2.2) are not built.
- **Adjustments are a command of their own**, `payroll.run.adjust`: the person gives what each amount changes by, and net pay follows.
- **Months from an imported register count towards the year** with total earnings as taxable salary. Months before payroll was kept here go in the declaration (`previous_taxable`, `previous_tax`).
- **The old regime's higher nil slabs for people aged 60 and over are not applied**, as payroll keeps no date of birth.
- **September 2026** uses the ceiling of 25,000 for the whole month, by the last-day rule (1.5). No official page says how to split it.

Properties 2, 4, 13, 14, 15, 17, 19, 21 and 22 are not separate tests: 2 and 4 went with the withholding rows and the seed, 21 and 22 with the assistant, and the others are held by the database's own triggers and index, by Properties 18, 29 and 30, and by the refusal tests of `tests/payroll_db.rs`.

## Web (`apps/web/src/features/payroll/`)

The route is `/app/tools/payroll`, added to the `RoutePage` switch (`apps/web/src/app/routes.tsx:80`, next to `:243-246`). The nav entry goes in the `people` group (`apps/web/src/app/nav.ts:231-236`) with `requires: "payroll:read"`. `ToolEntry` gains that optional field, and `ToolsPage.tsx` and `AppShell.tsx` filter on `granted_capabilities` from a tenant-scoped `getCapabilityScope` query (`apps/web/src/lib/preferences.ts:154`; the same check as `features/close/ReopenPeriodDialog.tsx:86-90`). Without the capability, the page shows "You don't have access to payroll." with no action. The client lives in `packages/api-client/src/payroll-v2.ts`, following `tax-v2.ts:248-256`.

- **Runs.** A month list with state as text and icon. The run workspace has a summary strip (employees, gross, deductions, net, employer cost, in tabular numerals). Exceptions come first, each with a link to fix it. The lines table becomes stacked rows below 768px. An inputs dialog covers LOP and one-offs. One primary action per state: `DRAFT` "Send for approval"; `SUBMITTED` for a holder of `payroll:approve` "Approve", with "Reject" and "Withdraw" as secondary buttons; `APPROVED` "Post to ledger", with "Withdraw" secondary; `POSTED` none, with "Reverse" as a secondary destructive button whose final confirm dialog is the only filled danger. A `run_basis_moved` refusal shows inline: "Something changed since this run was approved. Withdraw it, recompute and send it again." with a "Withdraw" action.
- **Payslip.** A print view with a print stylesheet; draft payslips say "Draft" in text.
- **Employees.** A list and a record with profile, pay history (revisions), declarations, and the salary bank account picked from the party's INR beneficiaries (links to the party record for adding one). Enrolling uses the existing `EntityPicker` over PAYEE parties.
- **Payments.** Outstanding per employee ("To recover" for a negative balance, in text). "Record payment" opens a dialog prefilled with every positive outstanding amount, editable per employee, with paid date, funding account and reference. The dialog says: "Record a payment you have already made at your bank. Payroll sends nothing to the bank." Each recorded payment has "Reverse" as a secondary action with a reason.
- **Liabilities.** A table by authority and month (due, paid, outstanding or "Paid in excess", due date), with record and reverse dialogs using the same copy.
- **Setup.** Settings, an account map with "Create missing accounts" (suggested free numbers, inline `account_number_taken` error with "Choose another number"), components and structures.

Only `@finops/ui/primitives` is used (`dialog.tsx`, `select.tsx`, `entity-picker.tsx`, `field.tsx`, `feedback.tsx`), with Lucide icons and token classes from `packages/ui/src/tailwind.css`. Each UI slice runs the token check from ADR-0012 item 6 and takes screenshots at 375px and 1280px in light and dark.

## Mobile (`apps/mobile`, S11)

S11 adds `src/app/(app)/payroll/index.tsx` (runs waiting for the caller's decision) and `decide.tsx` (run summary, totals only, "Approve" primary and "Reject" secondary). They mirror `src/app/(app)/payments/approve.tsx`, use `@finops/ui-native` and the same tenant-scoped query keys, and call `payroll.run.decide`. `TasksScreen.tsx` stops leaving payroll approvals out and routes them to `/payroll/decide?run=<source_id>`.

## Correctness properties

Each property maps to exactly one property-based test function, named in brackets. Rust properties use proptest (at least 100 cases, no deadline); the one web property uses fast-check (at least 100 runs). The doc comment cites "Property N … Validates: Requirements X.Y". "Container" means `apps/core/tests-container/tests/payroll_india.rs` against real Postgres; the private-Postgres twin `apps/core/tests/payroll_india_db.rs` (like `party_item_data_db.rs`) calls the same test body, so it is the same test, not a second one. Example tests that support a property are listed per slice, not here.

- **Property 1: Statutory pack round trip.** For every valid statutory pack, exporting to a manifest and assembling it back yields the same typed pack; every rate, slab and window survives as decimal text. Validates: Requirements 1.4, 1.6, 1.7. [`payroll/store.rs`: `prop_statutory_round_trip`]
- **Property 2: Salary schedules route and round-trip.** For any generated withholding pack mixing 5d sections and salary schedules, assembly puts every `salary.*` row in `salary` and every other row in `sections`, export and re-assembly is identity, and a schedule with an unknown field is refused. Validates: Requirements 1.8, 1.9. [`tax/withholding/salary.rs`: `prop_salary_rows_route_and_round_trip`]
- **Property 3: Invalid packs are never usable.** For any generated statutory pack or salary schedule with one defect (non-decimal or out-of-range rate, overlapping or unordered slab, unknown rounding or state, inverted window, unknown field), assembly fails with a named reason. Validates: Requirement 1.4. [`payroll/pack.rs`: `prop_one_defect_is_refused`]
- **Property 4: Seeding is idempotent, isolated and keeps pins readable.** Installing the statutory seed twice changes no row and appends no activation event; a pack installed in one tenant is invisible in another; only `ACTIVATED` packs are read; a pinned `(pack_id, version)` stays readable after a newer version activates. Validates: Requirements 1.1, 1.3, 1.6, 10.5. [container: `prop_seed_idempotent_isolated_pinned`]
- **Property 5: Effective-dated selection.** For any set of non-overlapping windows and any month, the selected row is the one covering the month's last day, and none is selected when no window covers it. Validates: Requirement 1.5. [`payroll/pack.rs`: `prop_selects_row_covering_period_end`]
- **Property 6: Proration.** For any monthly amount and paid days in `[0, days]`, the prorated amount is in `[0, monthly]`, monotone in paid days, equals `monthly` at full days and `0` at zero, and has at most 2 fractional digits. Validates: Requirement 4.4. [`compute.rs`: `prop_proration`]
- **Property 7: PF.** For any PF wage, member flags and pack row, the employee share equals the rate × the capped (or actual) base, rounded; EPS never exceeds the EPS rate × the EPS ceiling; employer EPF plus EPS equals the employer total; a non-member gets all zeros. Validates: Requirement 4.5. [`compute.rs`: `prop_pf`]
- **Property 8: ESI.** For any sequence of monthly ESI wages across a contribution period, coverage set in the first month persists to the period end and resets at the next; amounts round up to the rupee; an exempt daily wage gives an employee share of 0; not covered gives 0. Validates: Requirement 4.6. [`compute.rs`: `prop_esi`]
- **Property 9: PT.** For any state rule, PT is non-decreasing in wage within a month and category; month overrides apply only to their month; over a tax year the total never exceeds the annual cap; a `none` state gives 0. Validates: Requirement 4.7. [`compute.rs`: `prop_pt`]
- **Property 10: Salary TDS.** For any schedule: `annual_tax` is non-decreasing in taxable income and, with marginal relief, never rises by more than the income above a rebate or surcharge threshold; for constant monthly pay over a full year the twelve monthly amounts sum to the annual tax within 12 × the rounding unit; monthly TDS is never negative; with no PAN, TDS is zero when the annual tax is zero and otherwise at least the no-PAN rate × the month's taxable salary. Validates: Requirements 1.8, 4.8. [`tax/withholding/salary.rs`: `prop_salary_tds`]
- **Property 11: Determinism and digest.** For any generated run context, computing twice gives byte-identical lines and the same digest; changing any input, pinned row, revision, YTD figure or rate (including a change beyond the fourth decimal place) changes the digest; money given as a JSON number, or with more than 4 fractional digits, is refused. Validates: Requirements 4.3, 4.13, 4.14. [`digest.rs`: `prop_digest_deterministic_and_sensitive`]
- **Property 12: Net pay and journal plans balance.** For any regular or adjustment run, each line's net equals earnings minus employee deductions exactly; the run plan balances and per account equals the sum of the lines mapped to it, with negative totals on the opposite side; the reversal plan is the exact negation; settlement plans balance. Validates: Requirements 4.9, 5.5, 5.7, 7.1, 8.2. [`journal.rs`: `prop_plans_balance`]
- **Property 13: Approval binding and basis.** For any submitted run and any generated sequence of state transitions, decide and withdraw do not make the binding stale; any change to an input, revision or YTD basis after submit makes `post` refuse `run_basis_moved` without consuming the approval; posting without an approved, unconsumed approval is refused; a second post with a new key is refused, and a replay returns the original receipt. Validates: Requirements 5.1, 5.3, 5.4, 10.3. [container: `prop_post_binding_and_basis`]
- **Property 14: Posted history is immutable and corrections go forward.** After post, every line and trace row is byte-identical across any later command sequence (recompute attempts, reverse, adjustments, payments); the header changes only by the one `REVERSED` transition; direct UPDATE and DELETE on lines raise; YTD excludes reversed runs and includes adjustments. Validates: Requirements 5.6, 5.8, 5.9, 10.4. [container: `prop_posted_history_immutable`]
- **Property 15: One live regular run per month.** Under any interleaving of prepare, discard and reverse for one month, at most one live `REGULAR` run exists, and concurrent prepares with different keys produce one run and one conflict. Validates: Requirements 4.1, 4.12. [container: `prop_one_live_regular_run`]
- **Property 16: Salary payable identity.** Across any sequence of posts, reversals, adjustments, payments and payment reversals, the sum of payroll's own journal lines on `SALARY_PAYABLE` equals posted net (either sign) minus reversed runs minus unreversed payments; each employee outstanding equals the same per employee; a payment above the outstanding is refused and changes nothing. Validates: Requirements 5.8, 7.1, 7.2, 7.3, 7.5. [container: `prop_salary_payable_identity`]
- **Property 17: Reversal never creates a refund.** For any posted run and any prior payments, `reverse` succeeds exactly when every employee's outstanding is at least the line's net and every authority's paid amount for the month stays within the reduced due; when refused, nothing changes. Validates: Requirement 5.7. [container: `prop_reversal_guards`]
- **Property 18: Statutory liabilities.** For any posting, adjustment, reversal and payment sequence, outstanding equals due minus paid exactly per authority and month (either sign); a payment above a positive outstanding, or any payment when outstanding is zero or negative, is refused; each settlement journal equals its amount. Validates: Requirements 8.1, 8.2. [container: `prop_liability_identity`]
- **Property 19: Payroll decisions are domain-owned.** For any `payroll.run.post` approval in any state, the generic `workflow.approval.decide` (by a person or by policy) refuses with `approval_decided_elsewhere` and leaves the approval and run unchanged, while `payroll.run.decide` moves both together. Validates: Requirements 5.2, 10.7. [container: `prop_generic_decide_refused`]
- **Property 20: Payroll data stays behind `payroll:read`.** For any generated sequence of payroll commands and any caller role and scope set without `payroll:read`, every payroll read refuses, and the generic receipt, audit, approval and work-item reads return no per-employee value and no payroll amount (the test searches every response for every line value and total it generated); for every caller, receipts and audit details carry no per-employee value. Validates: Requirements 10.2, 10.6. [container: `prop_payroll_reads_restricted`]
- **Property 21: AI outputs are discreet.** For any generated run, the tool's readable preview, approval view and model-visible result contain no employee name, code, per-line amount, PAN, UAN, ESI number or account display. Validates: Requirement 9.5. [`reach/tools/payroll_prepare.rs`: `prop_ai_outputs_aggregate_only`]
- **Property 22: AI preparation is governed.** For any generated policy set (including allow-everything and deny rules), an AI `payroll.run.prepare` either executes with a POLICY actor under a matching ALLOW, is held with an approver spec carrying `required_capability: "payroll:prepare"` that a member without it cannot decide, or is refused with no approval minted, and never creates a run without a recorded policy decision. Validates: Requirements 9.1, 9.2, 9.4. [container: `prop_ai_prepare_governed`]
- **Property 23: Account provisioning never adopts.** For any existing chart and any requested provisioning, the command either creates exactly the missing accounts with the requested numbers and types, or refuses (`account_number_taken`, wrong type, or a shared `SALARY_PAYABLE`) and creates nothing. Validates: Requirement 2.2. [container: `prop_provisioning_never_adopts`]
- **Property 24: Payroll authority.** For every role and scope combination, `capabilities_for` yields the payroll capabilities exactly as requirement 10.1 says (owner and admin only by default), and every new operation has exactly one sorted authority row. Validates: Requirements 10.1, 10.3. [`authorization/roles.rs`: `prop_payroll_capabilities`]
- **Property 25: UI status and money rendering.** For every run state, exception severity and decimal string, the rendered row shows a text label (never colour only), formats every amount as `format_money`-equivalent text with tabular numerals, and the record-payment dialogs state that nothing is sent to the bank. Validates: Requirements 6.2, 11.2, 11.3. [web vitest with fast-check: `payroll-render.property.test.tsx`]

## Slice plan

Each slice is one pull request off `main`, mergeable on its own, and runs the local gate before any push. The gate is: `CARGO_INCREMENTAL=0 cargo test`, both clippy runs with `-D warnings`, the counted container suite via `scripts/run-suite-counted.py` (or the private-Postgres twin in the Claude sandbox), golden parity and `schema_diff.rs`, and for UI `npx turbo run lint --filter=@finops/web`, typecheck, vitest, the token check, and screenshots at 375px and 1280px in light and dark. Each slice adds its operations to `authority.rs` (sorted), `reach/decisions.rs` (sorted), `reach/catalog.txt` (regenerated) and the `payroll` OPS and READS lists in the same pull request.

**S1. Packs: salary schedules and the statutory pack** (no migration). Precondition: india-tax-depth S7 (withholding pack type) is on `main`.

- Scope: requirements 1.1–1.9.
- Files: `tax/withholding/salary.rs` (new), 5d's withholding assembler (one routing branch, `salary` field on the descriptor), `tax/packs/in-tds.json` (new version), `finance/payroll/{mod,pack,store,error,types}.rs`, `finance/payroll/packs/in-statutory.json`, `finance/mod.rs` (`pub mod payroll`), `api/v2/payroll.rs` (READS `payroll/packs` only), `api/v2/meta.rs` (chain), `api/v2/mod.rs` (mount).
- Tests: Properties 1, 2, 3, 5 (unit) and 4 (container). Supporting: 5d's own pack tests stay green, proving its rows are unaffected.
- Review gate: every seed value checked against its official source, with the source recorded.

**S2. Setup: capabilities, settings, account map, components and structures.**

- Scope: requirements 2.1–2.5, 10.1, 10.3, 10.4 (setup tables), 11.1 (nav gating).
- Migration: `payroll_setup` (new file).
- Files: `finance/payroll/{setup,service,rows,rowutil,ddl,digest}.rs`, `finance/authorization/roles.rs` (4 capabilities), `finance/commands/authority.rs`, `reach/decisions.rs`, `api/v2/payroll.rs`, `api/v2/reach_coverage.rs` (`use super::payroll` and `.chain(payroll::OPS.iter())` in `universe()`), `schema_diff.rs`; web `features/payroll/{PayrollPage,SetupSection,AccountMapDialog,ComponentDialog,StructureEditor,NoAccess}.tsx`, `packages/api-client/src/payroll-v2.ts`, `app/nav.ts` (`requires` field and the entry), `features/tools/ToolsPage.tsx` and `app/AppShell.tsx` (capability filter), `app/routes.tsx`.
- Tests: Properties 23 and 24. Supporting: DB cases for append-only revisions and the cycle refusal; web tests for hidden entry, no-access page and each setup state; token check; screenshots.

**S3. Employees, assignments and declarations.**

- Scope: requirements 3.1–3.7.
- Migration: `payroll_employees`.
- Files: `finance/payroll/employees.rs`, reads `employees` and `employee`, web `EmployeesSection.tsx`, `EmployeeRecord.tsx` (reuses `EntityPicker`; beneficiary select over the party's INR beneficiaries).
- Tests: supporting DB cases for the PAYEE, entity and active checks (mirroring `claims.rs:300-316`), the beneficiary party and currency checks, the employee-code pattern, revision ordering and version conflicts; web tests and screenshots. (Property 14's append-only rule covers revision tables from S7 onward; S3 adds example tests for its own triggers.)

**S4. Calculation engine and journal plans** (pure, no migration, no UI).

- Scope: requirements 4.4–4.10, 4.14, 5.5 (plan).
- Files: `finance/payroll/compute.rs`, `finance/payroll/journal.rs` (plans only), `tax/withholding/salary.rs` (`monthly_tds`), worked examples in `finance/payroll/compute_tests.rs`: a full month, LOP, joiner, exit, a PF member above the ceiling, ESI crossing mid-period, PT in February, the new versus old regime, no PAN with and without tax, and an adjustment line with a negative delta.
- Tests: Properties 6, 7, 8, 9, 10, 11 and 12.

**S5. Runs: prepare, recompute, discard and the run workspace.**

- Scope: requirements 4.1–4.3, 4.11–4.13, 6.2.
- Migration: `payroll_runs`.
- Files: `finance/payroll/runs.rs` (prepare, recompute, discard), `payslip.rs` (draft), reads `runs`, `run`, `run_lines`, `payslip`, web `RunsSection.tsx`, `RunWorkspace.tsx`, `RunInputsDialog.tsx`, `PayslipView.tsx`.
- Tests: Property 15. Supporting: exception gating, `withholding_registration_missing`, the compute-version trigger, web tests and screenshots.

**S6. Domain-owned decisions and restricted reads** (no migration). Must merge before S7 creates payroll approvals.

- Scope: requirements 5.2 (guard), 9.2 (`required_capability` support), 10.6, 10.7.
- Files: `finance/authorization/restricted.rs` (new), `api/v2/domains/commands.rs`, `finance/workflow/service.rs` (`DOMAIN_OWNED`, redaction in `get_approval`, `list_approvals`, `list_work_items`), `finance/workflow/approval.rs` (`required_capability` in `check_eligibility` and `eligible_user_ids`), web `features/tasks/decisions.ts`, mobile `screens/tasks/TasksScreen.tsx`.
- Tests: Property 20 (over the S5 commands; later slices extend its generator). Supporting: unit tests for `required_capability` (present, absent, unknown capability), the existing workflow, expense and payment approval suites stay green, web and mobile inbox tests for payroll rows.

**S7. Submit, decide, withdraw, post, reverse and adjust; final payslips.**

- Scope: requirements 5.1–5.9, 6.1, 6.3.
- No migration; the S5 trigger already encodes the later transitions.
- Files: `runs.rs` (submit, withdraw, decide, post, reverse, adjustment kind), `journal.rs` commit wiring, web actions (one primary per state), the print stylesheet.
- Tests: Properties 13, 14 and 19. Supporting: a period-closed refusal case, the `run_basis_moved` flow end to end, web tests and screenshots.

**S8. Salary payments recorded.**

- Scope: requirements 7.1–7.5, 11.3 (salary dialog), and the salary half of 5.7.
- Migration: `payroll_salary_payments`.
- Files: `finance/payroll/salary_payments.rs`, the salary guard in `runs.rs::reverse`, reads `outstanding` and `salary_payments`, web `PaymentsSection.tsx`, `RecordSalaryPaymentDialog.tsx`, `ReversePaymentDialog.tsx`.
- Tests: Property 16. Supporting: concurrent recording for one employee, web tests and screenshots.

**S9. Statutory liabilities.**

- Scope: requirements 8.1–8.3, and the statutory half of 5.7.
- Migration: `payroll_liabilities`.
- Files: `finance/payroll/liabilities.rs`, the statutory guard in `runs.rs::reverse`, reads `liabilities` and `due_calendar`, web `LiabilitiesSection.tsx`, `RecordStatutoryPaymentDialog.tsx`.
- Tests: Properties 17 and 18. Supporting: web tests and screenshots.

**S10. AI preparation through the gate.** Needs owner sign-off on decision 13.

- Scope: requirements 9.1–9.6.
- No migration.
- Files: `reach/tool.rs` (`approver_capability` hook), `act_gate.rs` (`required_capability` on held writes, `:1287-1292`), `reach/tools/payroll_prepare.rs`, `reach/registry.rs`, `reach/grants.rs`, `enterprise/profiles.rs` (`agent.payroll_specialist`), `sme/contract.rs` and `sme/mod.rs` (`sme.payroll_run_summary`), `payroll/service.rs` (`run_summary`), `reach_coverage.rs` (offered set, deliberate), `tests-container/tests/copilot_evals.rs::cases()` and `finance_copilot_reach_tools.rs`.
- Tests: Properties 21 and 22. Supporting: eval cases (allow, held, deny, held-but-ineligible decider, `tools/invoke` and MCP cannot bypass); `validate_profiles` stays empty; the existing gate and reach suites stay green.

**S11. Mobile decisions.**

- Scope: requirements 10.7 (mobile half), 11.4.
- Files: `apps/mobile/src/app/(app)/payroll/{index,decide}.tsx`, `apps/mobile/src/screens/payroll/`, `apps/mobile/src/screens/tasks/TasksScreen.tsx` (route payroll approvals).
- Tests: jest component tests, `npx tsc --noEmit`, and `npx expo export --platform android` as the bundling smoke check.

**Dependencies.** india-tax-depth S7 → S1 → S2 → S3 → S4 → S5 → S6 → S7 → S8 → S9. S10 needs S7 (and the 2b reach PR-B to E stack, already on `main`). S11 needs S7. S8 and S9 may swap, but Property 17 lands with whichever is second.

## Deferred (and why)

- **Salary lines in payment runs and bank files.** Stream 4 owns payment runs, `finance/settlements/files/` and the `payments.bankfile.in` pack (suite-payments design.md:97, :114). Its runs are batches of AP intents (design.md:9-10), so salaries need a stream 4 extension: a `SALARY` line source over payroll's employee outstanding, one intent per employee with one beneficiary pin (the shape `verify_binding` supports, `approval.rs:1100-1108`), the vault-ref check on the beneficiary, and outcomes recorded through `payroll.salary.record_payment` with the run as reference. Payroll's `salary_payments::outstanding` is the read that extension would call. Building it here would create a second payment pipeline beside stream 4, which the hard-cutover directive forbids.
- **Statutory return files** (EPF ECR, ESIC monthly contribution, quarterly TDS return, annual salary TDS certificate): this stream stops at payslips and posting. `RETURN_FORM` rows and the `RETURN_PREPARATION` capability level leave room. The TAN for those files will come from the withholding registration.
- **Payslip PDF and email:** need Phase 7 streams 2 (PDF) and 1 (outbound email).
- **Scheduled monthly AI preparation:** needs the 2c `agent.run` worker job and triggers (`.kiro/specs/ai-operator/tasks.md` items 19–22, unchecked). Registering an automation is person-only (`act_gate.rs:109-110`).
- **Automatic recovery of negative balances** (deducting "to recover" amounts in a later run): the person records smaller payments for now.
- **Other payroll items:** Labour Welfare Fund, gratuity and bonus provisions, leave and attendance integration, automatic arrears on back-dated revisions (an adjustment run covers it), loans and advances, full and final settlement, HRA and other old-regime exemption calculators (only the declared total is captured), proof-of-investment workflow, employee self-service, cost-centre dimensions per employee, multi-frequency and multi-currency payroll, and non-India packs.
- **AI reach beyond preparing a regular draft** (inputs, adjustments, setup, payments): owner decision 13 keeps the first offer minimal.

## Rejected alternatives

- **A separate `wht.` withholding prefix and pack file:** conflicts with Phase 5d and the roadmap (R1).
- **Income-tax slabs in the `payroll.` pack:** keeps a second copy of withholding data and contradicts the roadmap line for this stream.
- **Payroll's own payment batches and bank file:** a parallel pipeline to stream 4 (R2, R22).
- **Pay salaries through AP bills and `payments.prepare`:** puts salaries into AP lists, needs a `VENDOR` role on employees (`intents.rs:279-281`) and a bill per employee per month.
- **Per-employee journal lines:** would expose individual pay to every `ledger:read` holder.
- **Binding the run's `row_version`:** state transitions move it, so every post would be stale (R4).
- **Hard-coding Indian rates in Rust:** contradicts the runtime-pack decision of roadmap Approach 2 (`docs/roadmap/2026-11-ai-run-suite.md:130`).

## Owner decisions (defaults taken)

Each default is the safer option. Changing one is a data or configuration change, unless noted.

1. **TDS on salary lives in Phase 5d's withholding pack** (`tax.in-tds.in`, `tax/packs/in-tds.json`) as `salary.*` rows, and payroll waits for 5d's S7. Payroll requires an enabled withholding registration (TAN) before preparing a run, so salary TDS always comes from a reviewed, pinned version.
2. **Separate `payroll.` prefix for PF, ESI, PT and due dates**, so tax never sees them.
3. **Four new capabilities, held only by `SYSTEM_ADMIN` and `COMPANY_OWNER` by default**, not `FINANCE_MANAGER` or `DATA_ENTRY`. They map onto existing scopes, so no OAuth scope is added. Recording payments also needs `payment:record`.
4. **The ledger journal is aggregated per run.** Individual pay lives only in payroll tables behind `payroll:read`, and generic receipt, audit and approval reads redact payroll operations for everyone else.
5. **Salary is paid outside LedgerMind and recorded by a person**, against a per-employee outstanding balance. Bank files for salaries come with stream 4.
6. **Run approvals are decided only on the payroll screen** (`payroll.run.decide`); the generic decision refuses them.
7. **Missing PAN is a warning, not a block**, with the higher-rate rule applied when tax is due.
8. **Monthly frequency, calendar-month periods, calendar-day proration.** A 26-day or 30-day basis would be a later settings option.
9. **The default regime is the schedule marked default (the new regime)** unless the employee's declaration for the tax year says otherwise.
10. **Seeded PT states are Maharashtra and Karnataka, plus explicit "none" rules.** Other states are added as pack rows after review.
11. **PT category instead of gender.** Payroll asks for a PT category only where a state's slabs differ, and never stores gender. Aadhaar is never stored.
12. **Rounding.** Prorated earnings round to paisa, half away from zero, and net pay is not rounded further. Statutory amounts follow the pack's per-rule rounding.
13. **AI reach.** A dedicated profile `agent.payroll_specialist`, with one offered tool (`payroll.prepare_run`, `REGULAR` runs only, `Review::Policy`, held writes decidable only by `payroll:prepare` holders). The model sees totals and counts per reason code only. This changes the reviewed offered set, so it needs owner sign-off.
14. **Rule dates.** Rules are taken as of the last day of the pay period.
15. **Posting a run is `Always`** (a person, every time), and post re-checks the whole computation. ADR-0011's floor list is unchanged because payroll releases no payment.
16. **Payslips are delivered in-app and printable only.**
17. **Employees remain visible as `PAYEE` parties in the contacts list** (as expense employees already are). Their pay is not.
18. **Mobile can decide a run but not record payments or change setup.**
19. **Negative balances are carried, not chased.** An employee "to recover" balance or an authority "paid in excess" balance is shown and left for the person to settle.
