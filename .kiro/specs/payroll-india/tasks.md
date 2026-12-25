# Payroll, India first: tasks

The order is the spec, then slices S1 to S11. Each slice is its own branch off `main` and runs the local gate before every push. Push only when the owner says to. Tick a box only when its proof is recorded in the Progress Log. Every slice adds the operations it introduces to these places in the same pull request: `finance/commands/authority.rs` (sorted), `finance/copilot/reach/decisions.rs` (sorted), `reach/catalog.txt` (regenerated with `LEDGERMIND_UPDATE_REACH_CATALOG=1`) and the `api/v2/payroll.rs` OPS and READS lists. From S2 on, `api/v2/reach_coverage.rs::universe()` chains `payroll::OPS`, so the coverage tests see every payroll command. Every slice that adds a table also adds it to `tests-container/tests/schema_diff.rs`. Each property test cites "Property N … Validates: Requirements X.Y" and is the only test for that property.

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, including the owner decisions and review resolutions in `design.md`. Decision 1 is agreed with the india-tax-depth spec owner (salary rows in `tax.in-tds.in`). Decision 13 (AI reach) needs explicit sign-off before S10 merges.

## R. Registers, salary runs and privacy (Requirements 12, 13, 14). First, before S1.

Brings forward the capabilities and settings of S2, the employees of S3, the runs of S5 and S7, and the salary payments of S8.

- [ ] R.1 The four capabilities, `access.rs`, the reach and person-only rows for every payroll command.
- [ ] R.2 Migration `m20261225_000446_payroll`: settings, employees, registers, runs, lines, events, salary payments.
- [ ] R.3 `register.rs` and `registers.rs`: suggest, confirm, check in words, accept, discard. Property 26.
- [ ] R.4 `setup.rs`, `employees.rs`: account map with provisioning, enrolment of many at once.
- [ ] R.5 `journal.rs`, `runs.rs`: submit, withdraw, decide, post, reverse, discard; the generic approval decision refuses a payroll run.
- [ ] R.6 Migration `m20261225_000447_salary_payment_runs`, `pay.rs` and the salary half of `payment_runs`.
- [ ] R.7 `api/v2/payroll.rs`, `packages/api-client/src/payroll.ts`.
- [ ] R.8 Properties 12, 24, 27 (unit) and 28, 29, 30 (`tests/payroll_db.rs`); the privacy table of `design.md` row by row.

## S1. Packs (Requirements 1.1–1.9). Precondition: india-tax-depth S7 on `main`.

- [ ] 1.1 `tax/withholding/salary.rs`: closed `SalarySchedule` (`deny_unknown_fields`) and pure `annual_tax`.
- [ ] 1.2 In 5d's withholding assembler, route `TAX_RATE` rows keyed `salary.*` to `SalarySchedule`; add `salary` (`serde(default)`) to `WithholdingDescriptor`; export carries it back.
- [ ] 1.3 New version of `tax/packs/in-tds.json` with `salary.<regime>.<tax-year>` rows. Check each value against its official source at review and record the source and access date in the provenance.
- [ ] 1.4 `finance/payroll/{pack,store}.rs`: prefix `payroll.`, PF, ESI, PT and due-date rows, validation with named reasons; bundled `in-statutory.json` with recorded sources.
- [ ] 1.5 Read `payroll/packs` (seeding before the read-only transaction, as `api/v2/tax.rs:58-71` does), the `meta.rs` chain and the route mount.
- [ ] 1.6 Tests: Properties 1, 2, 3 and 5 (unit); Property 4 (container, `tests-container/tests/payroll_india.rs`, with the `apps/core/tests/payroll_india_db.rs` twin). 5d's pack tests stay green.

## S2. Setup (Requirements 2.1–2.5, 10.1, 10.3, 10.4, 11.1)

- [ ] 2.1 Migration `payroll_setup` (new `.rs` and `.sql` files, byte-identical to `finance/payroll/migrations/tenant.sql`), with append-only triggers on revisions. No TAN column.
- [ ] 2.2 Add `payroll:read`, `payroll:prepare`, `payroll:approve` and `payroll:manage` to `roles.rs` (owner and admin only) with their scope mapping.
- [ ] 2.3 Commands `payroll.settings.save` (account-map type checks, distinct `SALARY_PAYABLE`, provisioning that looks each number up and refuses `account_number_taken` before `accounting::insert_chart_account`), `payroll.component.upsert` and `payroll.structure.revise` (refuse `PERCENT_OF` cycles). Reads `settings` (TAN from the withholding registration), `components` and `structures`.
- [ ] 2.4 Web: `ToolEntry.requires`, capability filter in `features/tools/ToolsPage.tsx` and `app/AppShell.tsx` from `getCapabilityScope`, Payroll page shell with the no-access state, setup section, account-map dialog (suggested free numbers, inline `account_number_taken` recovery), component dialog, structure editor. Add `packages/api-client/src/payroll-v2.ts`.
- [ ] 2.5 Chain `payroll::OPS` into `reach_coverage::universe()`.
- [ ] 2.6 Tests: Properties 23 and 24; supporting DB cases for append-only revisions and cycle refusal; web tests for the hidden entry, search, no-access page and each setup state; token check; screenshots at 375px and 1280px in light and dark.

## S3. Employees (Requirements 3.1–3.7)

- [ ] 3.1 Migration `payroll_employees`: employees (code pattern CHECK), employee revisions, assignments and declarations, all append-only.
- [ ] 3.2 Commands `payroll.employee.enroll`, `payroll.employee.revise`, `payroll.assignment.revise` and `payroll.declaration.revise`. Optional beneficiary: active, same party, `INR`. Reads `employees` and `employee` (PAN masked, beneficiary as `account_display` only).
- [ ] 3.3 Web: employees list and record, enrolment through `EntityPicker` over PAYEE parties, beneficiary select over the party's INR beneficiaries with a link to the party record.
- [ ] 3.4 Tests: supporting DB cases for PAYEE, entity and active checks, beneficiary party and currency checks, the code pattern, effective-date ordering and version conflicts; web tests; screenshots.

## S4. Calculation engine and journal plans (Requirements 4.4–4.10, 4.14, 5.5)

- [ ] 4.1 `finance/payroll/compute.rs` (pure, regular and adjustment lines) and `tax/withholding/salary.rs::monthly_tds` with the no-PAN rule.
- [ ] 4.2 `finance/payroll/digest.rs`: canonical text, money through `format_money` after a scale check, other decimals exact.
- [ ] 4.3 `finance/payroll/journal.rs` plans (pure): run, reversal, salary settlement, liability settlement.
- [ ] 4.4 Golden worked cases: full month, LOP, joiner, exit, PF above the ceiling, ESI crossing within a period, PT in February, new versus old regime, no PAN with and without tax due, adjustment with a negative delta.
- [ ] 4.5 Tests: Properties 6, 7, 8, 9, 10, 11 and 12 (unit, at least 100 cases each).

## S5. Runs (Requirements 4.1–4.3, 4.11–4.13, 6.2)

- [ ] 5.1 Migration `payroll_runs`: runs (with `compute_version`), lines and events; the one-live-regular-run partial index; a guard trigger for transitions, draft-only line writes and post-freeze.
- [ ] 5.2 Commands `payroll.run.prepare` (REGULAR and ADJUSTMENT; refuses `withholding_registration_missing`), `payroll.run.recompute` and `payroll.run.discard`, with aggregates-only results built by `public_summary`. Reads `runs`, `run`, `run_lines` and `payslip` (draft).
- [ ] 5.3 Web: runs list, run workspace (summary, exceptions first, lines as stacked rows below 768px), inputs dialog, draft payslip.
- [ ] 5.4 Tests: Property 15 (container); supporting exception gating, the compute-version trigger and the missing-registration refusal; web tests; screenshots.

## S6. Domain-owned decisions and restricted reads (Requirements 5.2, 9.2, 10.6, 10.7). Merge before S7.

- [ ] 6.1 `finance/authorization/restricted.rs` with `read_capability_for`.
- [ ] 6.2 Redaction in `api/v2/domains/commands.rs` (`get_receipt`, `read_receipt`, `list_audit_for_command`) and `finance/workflow/service.rs` (`get_approval`, `list_approvals`, `list_work_items`).
- [ ] 6.3 `DOMAIN_OWNED` guard in `workflow::service::decide_approval` and `decide_approval_by_policy` (`approval_decided_elsewhere`).
- [ ] 6.4 Optional `required_capability` in `approver_spec`, honoured by `check_eligibility` and `eligible_user_ids`.
- [ ] 6.5 Web `features/tasks/decisions.ts`: payroll run approvals route to the payroll screen; payroll drafts titled "Approve a payroll draft". Mobile `screens/tasks/TasksScreen.tsx`: leave out `payroll.*` approvals.
- [ ] 6.6 Tests: Property 20 (container); supporting `required_capability` unit cases; existing workflow, expense and payment approval suites green; web and mobile inbox tests.

## S7. Approve, post and correct (Requirements 5.1–5.9, 6.1, 6.3)

- [ ] 7.1 Commands `payroll.run.submit` (binds digest and `compute_version`, preview `{month, kind, employee_count}`), `payroll.run.decide`, `payroll.run.withdraw` (revokes), `payroll.run.post` (recompute-and-compare, `run_basis_moved`, journal through the posting bridge) and `payroll.run.reverse`, plus adjustment-run posting.
- [ ] 7.2 Final payslip read and the print stylesheet.
- [ ] 7.3 Web: "Send for approval", "Approve" with "Reject" and "Withdraw", "Post to ledger", "Reverse" (destructive confirm), the `run_basis_moved` inline recovery, payslip print.
- [ ] 7.4 Tests: Properties 13, 14 and 19 (container); supporting period-closed refusal and the stale-then-withdraw flow; web tests; screenshots.

## S8. Salary payments recorded (Requirements 7.1–7.5, 11.3, 5.7 salary half)

- [ ] 8.1 Migration `payroll_salary_payments`: payments, lines and reversals, append-only.
- [ ] 8.2 `salary_payments.rs`: `outstanding`, `payroll.salary.record_payment` and `payroll.salary.reverse_payment` (settlement journals); the `salary_already_paid` guard in `runs.rs::reverse`. Reads `outstanding` and `salary_payments`.
- [ ] 8.3 Web: payments section (outstanding, "To recover" in text), record-payment dialog with the nothing-is-sent copy, reverse dialog.
- [ ] 8.4 Tests: Property 16 (container); supporting concurrent recording; web tests; screenshots.

## S9. Statutory liabilities (Requirements 8.1–8.3, 5.7 statutory half)

- [ ] 9.1 Migration `payroll_liabilities`: payments and reversals, append-only.
- [ ] 9.2 Commands `payroll.liability.record_payment` and `payroll.liability.reverse_payment`; the `statutory_already_paid` guard in `runs.rs::reverse`. Reads `liabilities` and `due_calendar`.
- [ ] 9.3 Web: liabilities section ("Paid in excess" in text), record and reverse dialogs.
- [ ] 9.4 Tests: Properties 17 and 18 (container); web tests; screenshots.

## S10. (Withdrawn by requirement 14.2.) AI preparation through the gate (Requirements 9.1–9.6). Needs owner decision 13.

- [ ] 10.1 `ReachTool::approver_capability` hook and `required_capability` on held writes in `act_gate.rs`.
- [ ] 10.2 Reach tool `payroll.prepare_run` (`Review::Policy`, closed schema with pinned `REGULAR`, aggregates-only `readable`, `approval_view` and result), registered in `reach/registry.rs`.
- [ ] 10.3 Profile `agent.payroll_specialist`, its grant (`payroll`, `memory`), and the SME contract and dispatch for `sme.payroll_run_summary`; `validate_profiles` stays empty.
- [ ] 10.4 Deliberate update of the offered-set test in `reach_coverage.rs`.
- [ ] 10.5 Eval cases in `copilot_evals.rs::cases()` and container cases in `finance_copilot_reach_tools.rs`: allow, held, deny, held-but-ineligible decider, `tools/invoke` and MCP cannot bypass.
- [ ] 10.6 Tests: Property 21 (unit) and Property 22 (container).

## S11. Mobile decisions (Requirements 10.7, 11.4)

- [ ] 11.1 `apps/mobile/src/app/(app)/payroll/{index,decide}.tsx` and `src/screens/payroll/` (totals only, "Approve" and "Reject" through `payroll.run.decide`); `TasksScreen.tsx` routes payroll approvals there.
- [ ] 11.2 Tests: jest component tests, `npx tsc --noEmit`, `npx expo export --platform android`.

## Web property

- [ ] W.1 Property 25 (`payroll-render.property.test.tsx`, fast-check), added in S5 and extended by each later UI slice.

## Progress Log

### 25 December 2026 (branch `claude/payroll`)

- Written, not compiled: section R, and the server side of S1 to S9 as `design.md` "The calculation as built" describes. No box is ticked: Rust is built and tested on CI.
- Checked here: the four migrations apply to a schema built from scratch on Postgres 16; every SQL statement of `finance/payroll` and `finance/payment_runs` prepares; the triggers and checks refuse what they should, and the balance queries give the right figures over a run's whole life. The income-tax examples of `rules_tests.rs` were worked out separately in Python from the bundled file.
- `packages/api-client`: tests, type check and lint pass.
- Figures and sources: `apps/core/src/finance/payroll/packs/in-statutory.json`. Left out for want of an official page: the PF and EDLI administrative charges; professional tax of every state but Maharashtra and Karnataka; the old regime's slabs for people over 60. Found but uncertain: the ESI exemption at 176 a day (no notification under the Code), the pension rate (8.33 in the Scheme, eight and one third in S.O. 3580(E)).
