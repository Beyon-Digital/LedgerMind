# Payroll, India first (roadmap Phase 7, stream 8)

Scope: gap F1 from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md) (`docs/roadmap/2026-11-ai-run-suite.md:98`, stream 8 at `:218`): salary structures, PF, ESI, professional tax, TDS on salary, payslips, and ledger posting through the existing command path. Payroll runs are prepared by people, or by the AI through the governed gate ([ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md)). Ledger posting covers the run journal and the settlement journals a person records after paying salaries or statutory dues outside LedgerMind. Bank payment files for salaries are not in this stream: they belong to stream 4 ("payment runs and bank payment files for upload", `:214`) and are listed under Deferred in `design.md`. Salary TDS reuses the Phase 5d withholding pack type, as the roadmap line for this stream says ("it reuses the Phase 5 withholding packs", `:218`).

Constraints that bind every requirement:

- Money is exact `Decimal` over `NUMERIC(28,4)`, rendered only through `render::format_money` (`apps/core/src/render.rs:27`). It travels as decimal text. A JSON number or binary float for money, a rate or a quantity is refused.
- Every write goes through `wire::command` (`apps/core/src/api/v2/wire.rs:638`) and then `uow::execute` (`apps/core/src/finance/commands/uow.rs:339`), so its receipt and audit rows exist before any effect is visible. Every write has a caller-owned idempotency key, and every operation has a row in the boundary authority table (`apps/core/src/finance/commands/authority.rs:1003`, which is binary-searched, so rows stay sorted).
- Tenant isolation goes through `db::routing` (`apps/core/src/db/routing.rs:43`). The entity always comes from the caller's binding, never from the payload.
- History is append-only. A posted run, its lines, its journal and its payslips are never rewritten. Corrections go forward only, as a reversal or an adjustment run.
- Ledger effects go through the existing posting bridge (`apps/core/src/finance/posting/bridge.rs:49`), using the synthetic-invocation pattern of `commercial::documents::posting::commit_journal` (`apps/core/src/finance/commercial/documents/posting.rs:298`). Payroll never writes ledger tables directly.
- Every AI-originated write goes through `act_gate::submit_command` (`apps/core/src/finance/copilot/act_gate.rs:874`) under the workspace's active policy set. An AI-originated call can never decide an approval, edit a policy, change payroll configuration, record a payment or touch bank details. Payroll adds no payment-release operation, so the floor list (`act_gate.rs:118-127`) is unchanged.
- Every command added here has exactly one row in the reach decision table (`apps/core/src/finance/copilot/reach/decisions.rs`). The coverage tests in `apps/core/src/api/v2/reach_coverage.rs:26-94` enforce this once `universe()` (`reach_coverage.rs:14-23`) also chains the payroll `OPS` list, which the first slice that adds a payroll command does.
- Reach is prepare-and-export only: no live bank feed, no live payment release, no filing partner (`docs/roadmap/2026-11-ai-run-suite.md:220`).
- New tables and columns arrive only as new tenant-template migrations, numbered at build time (next free after `main`; the latest today is `m20261119_000161_item_master_links`, `apps/core/migrations/tenant_template/src/lib.rs:145`). The `schema_diff.rs` extra-table list (`apps/core/tests-container/tests/schema_diff.rs:132-150`) is extended in the same slice. The golden parity suite stays green, and no financial `/api/v1` route is added.

## Glossary

- **Employee**: an active `parties` row with an open `PAYEE` role (`apps/core/src/finance/commercial/master_data/types.rs:137`), plus one `payroll_employees` profile. This is the same party model expense claims use (`apps/core/src/finance/expenses/claims.rs:300-316`).
- **Statutory pack**: a runtime `COUNTRY_PACK` in the extension registry with id `payroll.<family>.<jurisdiction>` (bundled: `payroll.in-statutory.in`). It holds the PF, ESI, professional tax (PT) and due-date rows. It holds no bank-file layout.
- **Withholding pack**: the Phase 5d pack type: a `tax.` pack (`apps/core/src/tax/store.rs:41`) whose `tax-pack-meta` row declares `pack_type: withholding` (bundled: `tax.in-tds.in`, file `apps/core/src/tax/packs/in-tds.json`, defined by the india-tax-depth spec, design section 7). Phase 5d's rows are withholding sections. Payroll adds salary schedule rows to the same pack, keyed `salary.<regime>.<tax-year>`.
- **Withholding registration**: the Phase 5d registration that enables the withholding pack for an entity, records the TAN as its registration number and pins the pack version (india-tax-depth requirement 7.4).
- **Component**: one earning or deduction line type (for example `BASIC`, `HRA`, `SPECIAL`, `LOAN_RECOVERY`). Its flags say whether it counts towards PF wages, ESI wages, PT wages and taxable salary, and whether it is prorated.
- **Salary structure**: a named, effective-dated set of components with default calculations.
- **Assignment**: an employee's effective-dated pay: the structure revision plus per-component monthly amounts.
- **Payroll run**: one computation for one entity and one calendar month. The kind is `REGULAR` or `ADJUSTMENT`. The state is one of `DRAFT`, `SUBMITTED`, `APPROVED`, `POSTED`, `REVERSED` or `DISCARDED`.
- **Run line**: one employee's computed result in a run (earnings, employee deductions, employer contributions, net pay, trace). On an adjustment run every amount is a delta and may be negative.
- **Employee outstanding**: the net pay of the employee's lines in `POSTED` runs (regular and adjustment), minus the employee's amounts in salary payments that are not reversed. It is derived, never stored. A negative value is an amount to recover.
- **Authority**: a statutory payee of withheld amounts: `PF`, `ESI`, `PT:<state>`, `TDS`.

## 1. Statutory and withholding rules as runtime data

1.1 WHEN payroll needs a PF, ESI, PT or due-date rule THEN it SHALL read it from the active `payroll.` packs in the extension registry of the caller's entity. A pack that is `REGISTERED` or `SUSPENDED`, or whose compatibility range excludes the running contract, SHALL NOT be used.

1.2 (Changed: see "The calculation as built" in `design.md`.) WHEN payroll needs a TDS-on-salary rule THEN it SHALL read the `salary.*` rows of the withholding pack version pinned by the entity's enabled withholding registration. Payroll SHALL NOT keep its own copy of income-tax slabs. WHEN the entity has no enabled withholding registration THEN preparing a run SHALL be refused with `withholding_registration_missing`.

1.3 (Changed: see "The calculation as built" in `design.md`.) WHEN the statutory pack is read for an entity that lacks the bundled seed (or lacks its current version) THEN the seed SHALL be installed first through `extensions::install::install_reviewed_pack_tx` (`apps/core/src/finance/extensions/install.rs:38`), with a system reviewer and the bundled version. The withholding pack is seeded by the tax lane's own `ensure_bundled_tx` (`apps/core/src/tax/store.rs:635`). Installing SHALL be idempotent: a second run changes no row and appends no activation event.

1.4 Every rate, ceiling, threshold, slab bound and amount in a pack SHALL be a decimal string. WHEN a pack row is invalid (a non-decimal or negative rate, a rate above 1, overlapping or unordered slabs, a missing ceiling where a rule needs one, an unknown rounding mode, an unknown state code, an inverted window, an unknown field) THEN assembling the pack SHALL fail with a named reason, and the pack SHALL NOT be used.

1.5 WHEN a run is computed THEN each rule SHALL be taken from the rows effective on the last day of the run's pay period.

1.6 WHEN a pack gains a new version THEN existing runs SHALL stay pinned to the pack id, version and row keys they were computed with. A posted run SHALL remain explainable from rows that are still readable by `(pack_id, version)`.

1.7 The bundled India statutory pack SHALL describe:

- **PF**: employee rate, employer rate, the EPS share and its wage ceiling, EDLI and admin-charge rates with their bases, the PF wage ceiling, whether contribution on actual wages above the ceiling is allowed, and rounding.
- **ESI**: employee and employer rates, the gross-wage eligibility threshold, the two contribution periods (April–September and October–March), the daily-wage limit below which the employee share is exempt, and rounding.
- **PT per state**: monthly-wage slabs by category, month-specific overrides (for example a different February amount) and the annual cap. A state with no PT has an explicit empty rule.
- **Due dates**: the monthly due day per authority, with month exceptions.

1.8 (Changed: see "The calculation as built" in `design.md`.) The withholding pack's salary schedule rows SHALL be `TAX_RATE` rows keyed `salary.<regime>.<tax-year>`, whose payload is a closed salary schedule (unknown fields refused) distinct from the Phase 5d section payload. The withholding assembler SHALL route every `TAX_RATE` row whose key starts with `salary.` to the salary schedule type and every other `TAX_RATE` row to the section type. Each schedule SHALL describe, for its regime (`NEW`, `OLD`) and tax year: slabs, the standard deduction, rebate with marginal relief, surcharge bands with marginal relief, cess, the rate when no PAN is on record, rounding, whether it is the default regime, and the statutory reference. Seed values SHALL be checked against the official notification for the tax year at review, and the review SHALL record its source in the pack provenance. The Income-tax Act, 2025 applies from 1 April 2026, so the seed SHALL cite the provision in force for its tax year.

1.9 (Changed: see "The calculation as built" in `design.md`.) Payroll SHALL NOT add a second withholding pack prefix, meta schema or bundled withholding file. Its salary rows ship as a new version of `tax/packs/in-tds.json`.

## 2. Payroll setup

2.1 WHEN a holder of `payroll:manage` saves payroll settings for an entity THEN the system SHALL store them as an append-only revision. Settings are: the book, pay frequency (`MONTHLY` only), the default pay day, the PF establishment code, the ESI employer code, the PT registration per state, the default funding bank account, and the account map. The TAN is not a payroll setting: it is the withholding registration's number, and payroll shows it from there.

2.2 The account map SHALL name, for each posting role, one active postable account of the workspace chart (`chart_of_accounts`, which has no book column): `SALARY_EXPENSE`, `EMPLOYER_PF_EXPENSE` and `EMPLOYER_ESI_EXPENSE` of type `EXPENSE`; `SALARY_PAYABLE`, `PF_PAYABLE`, `ESI_PAYABLE`, `PT_PAYABLE`, `TDS_SALARY_PAYABLE` and `OTHER_DEDUCTIONS_PAYABLE` of type `LIABILITY`. `SALARY_PAYABLE` SHALL differ from every other role's account. A component MAY override the expense or liability account it posts to, with the same type rule. WHEN the person asks to provision missing accounts THEN, for each missing role, the person gives a number and a name (the UI suggests free numbers). The system SHALL look the number up first and refuse with `account_number_taken` (naming the number) if any row already holds it. It SHALL then create only the missing accounts through `accounting::insert_chart_account` (`apps/core/src/accounting/service.rs:147`) in the same transaction, so an existing account is never adopted silently.

2.3 WHEN a component is created or revised THEN it SHALL have a code (uppercase slug, unique per entity), a name, a kind (`EARNING` or `DEDUCTION`), the flags `pf_wage`, `esi_wage`, `pt_wage`, `taxable` and `prorate`, and a calculation of `FIXED` (a monthly amount) or `PERCENT_OF` (a decimal rate of one other earning component, with no cycles). A component in use SHALL NOT be deleted; it may be retired from a date.

2.4 WHEN a salary structure is revised THEN a new revision effective from a date SHALL be appended. An earlier revision SHALL NOT be changed, and an assignment keeps referring to the revision it names.

2.5 WHEN payroll is used before settings exist, or with an incomplete account map THEN preparing a run SHALL be refused with a named reason. Nothing else in the workspace SHALL be affected.

## 3. Employees

3.1 WHEN a party is enrolled as an employee THEN the party SHALL be active, SHALL belong to the caller's entity and SHALL carry an open `PAYEE` role. Otherwise enrolment SHALL be refused with `employee_not_active`, `employee_entity_mismatch` or `employee_not_payee`.

3.2 An employee profile SHALL hold: employee code (unique per entity, matching `^[A-Z0-9][A-Z0-9_-]{0,31}$`), date of joining, optional exit date, work state (for PT), PT category (`DEFAULT` unless the pack defines others), PF membership with UAN and the "contribute on actual wages" flag, ESI number when covered, and an optional salary beneficiary. The PAN SHALL be read from the party's tax identities (validated by `master_data::validate`), never stored twice. Aadhaar SHALL NOT be stored.

3.3 WHEN a salary beneficiary is given THEN it SHALL be an active beneficiary of the same party (`apps/core/src/finance/commercial/master_data/types.rs:319-333`) whose currency is `INR`; otherwise the change SHALL be refused with `beneficiary_not_active`, `beneficiary_party_mismatch` or `beneficiary_currency_mismatch`. Payroll SHALL store only the beneficiary id and show only its masked `account_display`. Payroll SHALL NOT open the vault.

3.4 WHEN pay changes THEN a new assignment revision SHALL be appended with its effective date. An overlapping later revision wins from its own date, and earlier revisions stay readable. Back-dated revisions SHALL NOT change any posted run: the person settles the difference with an adjustment run (5.8).

3.5 WHEN an employee has an exit date THEN the run for the exit month SHALL prorate to the exit date, and later runs SHALL exclude the employee.

3.6 WHEN a person records tax declarations for a tax year THEN they SHALL be stored as append-only revisions: regime choice, previous-employer taxable salary and TDS, other income declared, and total eligible deductions for the old regime. Without a declaration, the pack's default regime SHALL apply.

3.7 All profile, assignment and declaration changes SHALL be version-checked (`expected_version`), audited and idempotent per key.

## 4. Payroll runs

4.1 WHEN a regular run is prepared for an entity and month THEN at most one live `REGULAR` run SHALL exist for that month (live means not `DISCARDED` and not `REVERSED`). The run SHALL have one line for every enrolled employee whose employment overlaps the month. An employee with no assignment effective in the month gets a line with the blocking exception `no_assignment` and zero amounts.

4.2 WHEN inputs are given for a line of a `DRAFT` run THEN the system SHALL accept: LOP (loss-of-pay) days (a decimal with at most one fractional digit, between 0 and the days in the month), and one-off earnings and deductions (component code and exact amount). A one-off amount with more than two fractional digits SHALL be refused.

4.3 Computation SHALL be a pure function of the inputs, the pinned pack rows, the structure, assignment, employee and declaration revisions, and the year-to-date (YTD) totals from posted runs. The same inputs SHALL give byte-identical lines and the same run digest.

4.4 WHEN a component has `prorate` THEN its amount for the month SHALL be `monthly × paid_days / days_in_month`, rounded to paisa (half away from zero). `paid_days` is the employed days in the month minus LOP days, and `days_in_month` is the calendar days. A full month with no LOP SHALL give exactly the monthly amount.

4.5 WHEN an employee is a PF member THEN:

- the PF wage SHALL be the sum of prorated `pf_wage` earnings;
- the employee share SHALL be the employee rate × the PF base, where the base is the wage capped at the ceiling unless the employee contributes on actual wages;
- the employer total SHALL equal the employer rate × the same base, split into EPS (the EPS rate × the wage capped at the EPS ceiling) and the employer EPF share (the remainder);
- EDLI and admin charges SHALL be employer costs on their own bases;
- every amount SHALL be rounded as the pack says.

For a non-member every PF amount SHALL be zero.

4.6 WHEN ESI is computed THEN coverage SHALL be decided at the start of each contribution period: an employee whose ESI wage is at or below the threshold in the first month of the period stays covered for the rest of that period. A covered employee pays the employee rate on the month's ESI wage, unless the average daily wage is at or below the exempt limit, in which case only the employer pays. Amounts SHALL be rounded as the pack says (the bundled seed rounds up to the next rupee). An employee who is not covered pays nothing.

4.7 WHEN PT is computed THEN the slab SHALL come from the employee's work state, PT category and the month's PT wage, with the pack's month overrides. The year's total SHALL NOT exceed the state's annual cap. An employee in a state with no PT rule pays nothing, and an employee with no work state is a blocking exception.

4.8 WHEN TDS is computed for month `m` of a tax year THEN the system SHALL:

- project annual taxable salary as the YTD taxable salary, plus this month's taxable salary, plus this month's recurring taxable salary for each remaining month to the year end or the exit date, plus the previous-employer taxable salary and declared other income;
- subtract the regime's standard deduction and (old regime only) the declared deductions;
- compute the annual tax with slabs, rebate, surcharge and cess, using marginal relief where the pack defines it;
- set this month's regular TDS to `(annual tax − TDS already deducted this year − previous-employer TDS) / months remaining including this one`, floored at zero and rounded as the pack says.

WHEN the employee has no valid PAN THEN: if the annual tax is zero, TDS SHALL be zero and the line SHALL carry the warning `pan_missing`; otherwise this month's TDS SHALL be the larger of the regular TDS and the schedule's no-PAN rate × this month's taxable salary (rounded as the pack says), and the line SHALL carry the warning `pan_missing_higher_rate`.

4.9 Net pay SHALL equal total earnings minus total employee deductions (PF, ESI, PT, TDS and other deductions), exactly. WHEN net pay on a `REGULAR` line would be negative THEN the line SHALL carry the blocking exception `negative_net_pay`. On an `ADJUSTMENT` line, net pay is a delta and MAY be negative (5.8).

4.10 WHEN a run is computed THEN each line SHALL list its exceptions with severity `BLOCKING` or `WARNING`:

- `BLOCKING`: `no_assignment`, `work_state_missing`, `negative_net_pay` (regular lines only), `uan_missing` (a PF member without a UAN).
- `WARNING`: `pan_missing`, `pan_missing_higher_rate`, `esi_threshold_crossed` (inside a contribution period), `pt_category_unknown`, `beneficiary_missing`, `earlier_month_unposted` (a live regular run of an earlier month of the same tax year is not posted).

A run with any blocking exception SHALL NOT be submitted.

4.11 WHEN inputs change on a `DRAFT` run THEN the run SHALL be recomputed under `expected_version`, its digest SHALL change, and its compute version SHALL advance. A run in any other state SHALL NOT be recomputed.

4.12 WHEN a `DRAFT` run is discarded THEN it becomes `DISCARDED`, and its rows stay as history.

4.13 Every line SHALL keep a trace: the pack ids, versions and row keys used, the structure, assignment, employee and declaration revision ids, and the YTD basis. A posted line's trace SHALL be immutable.

4.14 The run digest SHALL be computed over canonical text in which money is written through `format_money` only after checking that the value has at most 4 fractional digits (a value with more is refused, never rounded), and rates, days and other non-money decimals are written as their exact normalised decimal text.

## 5. Approval, posting and corrections

5.1 WHEN a `DRAFT` run with no blocking exception is submitted THEN the system SHALL request an approval through `workflow::approval::request` (`apps/core/src/finance/workflow/approval.rs:237`) with operation `payroll.run.post`, the run digest as the bound digest, `source_kind = "payroll_runs"`, the run id as source id, the run's compute version as source version, no amount, and the approver spec `{kind: capability, capability: "payroll:approve", sod: "requester_neq_approver"}`. The run becomes `SUBMITTED`. The compute version changes only when lines are computed (prepare and recompute), never on a state transition.

5.2 WHEN a person decides a submitted run THEN the decision SHALL go through `payroll.run.decide`, which applies the existing separation-of-duties rule with its sole-approver waiver and moves the approval and the run in one transaction. Approval moves the run to `APPROVED`; rejection returns it to `DRAFT`. The generic `workflow.approval.decide` SHALL refuse an approval whose operation is `payroll.run.post` with `approval_decided_elsewhere` and change nothing. An AI-originated call SHALL NOT decide.

5.3 WHEN a person withdraws a `SUBMITTED` or `APPROVED` run (`payroll.run.withdraw`) THEN the approval SHALL be revoked (`approval::revoke`, `approval.rs:1167`) and the run SHALL return to `DRAFT`.

5.4 WHEN an approved run is posted THEN the system SHALL, in one transaction:

- verify the binding with `approval::verify_binding` (`approval.rs:1037`) against the run digest, observing the run's current compute version;
- recompute every line from the current inputs, revisions and YTD basis with the run's pinned pack versions, and refuse with `APPROVAL_STALE` (`run_basis_moved`) unless the recomputed digest equals the bound digest;
- consume the approval (`approval.rs:1117`);
- post one balanced journal through the posting bridge on the run's pay-period end date, refusing with `PERIOD_CLOSED` when the period is not open;
- set the run to `POSTED`.

If any step fails, nothing SHALL persist. A run refused as stale is withdrawn (5.3), recomputed and submitted again.

5.5 The run journal SHALL aggregate across employees, with no per-employee lines:

- debit the salary expense (gross earnings, per component expense account), employer PF expense (employer EPF, EPS, EDLI and admin) and employer ESI expense;
- credit salary payable (total net pay), PF payable (employee plus employer PF, EDLI and admin), ESI payable (employee plus employer), PT payable, TDS salary payable, and other deductions payable per component liability account.

The journal SHALL balance exactly. On an adjustment run a negative total appears on the opposite side of the same account.

5.6 WHEN a run is `POSTED` THEN its lines, components, exceptions and trace SHALL be immutable at the database level (trigger). Its header SHALL be immutable except the one transition to `REVERSED`, which sets the state and the reversal journal id. Only append-only events may follow.

5.7 WHEN a posted run must be undone THEN a person MAY reverse it (`payroll.run.reverse`). Under lock, the reversal SHALL be refused with `salary_already_paid` when, for any employee of the run, the employee outstanding is less than that line's net pay, and with `statutory_already_paid` when, for any authority, the amount paid for the run's month would exceed the amount due after the reversal. Otherwise it posts the exact negation of the run journal on a date in an open period (the later of today and the run's period end), sets the run `REVERSED` and frees the month for a new `REGULAR` run. A refused reversal is corrected with an adjustment run.

5.8 WHEN a correction is needed after posting THEN a person MAY prepare an `ADJUSTMENT` run for a later open month. The AI SHALL NOT prepare one. It carries per-employee deltas, given by the person, for earnings, deductions and each statutory amount, each positive or negative, and goes through the same submit, decide and post chain. Posting a negative net delta reduces the employee outstanding, which may then fall below zero: this is an amount to recover, settled by recording smaller payments later, and is never paid out as a negative amount. A negative statutory delta may likewise leave an authority's outstanding below zero, shown as paid in excess.

5.9 YTD totals for TDS and the PT annual cap SHALL include `POSTED` regular and adjustment runs and SHALL exclude `REVERSED` runs.

## 6. Payslips

6.1 WHEN a holder of `payroll:read` opens a payslip for a posted run line THEN it SHALL show:

- the employer name, the employee name and code, the month, paid days and LOP days;
- each earning and deduction with its amount, and the employer contributions;
- net pay, YTD gross, taxable salary and TDS, and the regime;
- the PAN masked to its last four characters, and the salary beneficiary's masked account display when one is set.

Every amount SHALL be rendered through `format_money`, with tabular numerals in the UI.

6.2 WHEN a payslip is shown for a run that is not posted THEN it SHALL be labelled as a draft in text, not by colour alone.

6.3 A payslip SHALL be printable from the web (a print stylesheet). PDF output and email delivery are deferred to roadmap Phase 7 streams 2 and 1.

## 7. Salary payments (recorded, not released)

7.1 WHEN a holder of `payment:record` and `payroll:read` records a salary payment already made at the bank (`payroll.salary.record_payment`) THEN it SHALL have the paid date, the funding bank account (an active `banking` account with a ledger account, `apps/core/src/finance/banking/types.rs:117`), a reference, and one or more per-employee amounts. Each amount SHALL be positive, have at most two fractional digits, and not exceed that employee's outstanding, checked under lock. The system SHALL append the payment and its lines and post one settlement journal for the total (debit salary payable, credit the funding account's ledger account) in an open period.

7.2 WHEN a recorded salary payment did not reach the employee or was recorded in error THEN a person MAY reverse it with a reason (`payroll.salary.reverse_payment`). The system SHALL append a reversal row, post the exact negation of its settlement journal in an open period, and restore the employees' outstanding. A payment SHALL be reversed at most once.

7.3 The employee outstanding SHALL be derived from posted lines and payments, never stored on a run line, so posted lines stay immutable.

7.4 (Replaced by 13.) No salary payment SHALL be sent to a bank or any connector, and payroll SHALL NOT produce a bank file in this stream.

7.5 For payroll's own journals, the movement on the salary payable account SHALL always equal the net pay of posted runs, minus reversed runs, minus recorded payments, plus reversed payments.

## 8. Statutory liabilities

8.1 WHEN a holder of `payroll:read` opens the liabilities view THEN the system SHALL show, per authority and month:

- the amount due, from posted regular and adjustment runs, less reversed runs;
- the amount paid, from recorded payments that are not reversed;
- the outstanding amount (due minus paid; a negative value is shown as "Paid in excess");
- the due date from the pack.

The view SHALL be ordered by due date.

8.2 WHEN a person records a statutory payment (`payroll.liability.record_payment`) THEN it SHALL have the authority, month, amount, paid date, challan reference, funding bank account and optional evidence id. The amount SHALL be positive and SHALL NOT exceed the outstanding amount, checked under lock. A settlement journal SHALL be posted (debit the authority's payable account, credit the funding account's ledger account) in an open period. A person MAY reverse a recorded statutory payment with a reason (`payroll.liability.reverse_payment`), which posts the negation.

8.3 Statutory return files (EPF ECR, ESI monthly contribution, quarterly TDS return, annual salary TDS certificate) are out of scope (see Deferred in `design.md`).

## 9. AI preparation through the gate (withdrawn, see 14.2)

9.1 WHEN the AI prepares or recomputes a draft run THEN it SHALL do so only through the reach tool `payroll.prepare_run`, which runs `payroll.run.prepare` through `act_gate::submit_command`. The supplied facts are: `operation`, `amount` (the run's total net pay), `currency`, `agent_channel`, `agent_profile` and `period_open`. A fact that cannot be established SHALL be left out, so it evaluates UNKNOWN and never grants.

9.2 WHEN the workspace is on "Review everything" (`apps/core/src/finance/copilot/presets.rs:42-52`) THEN an AI-prepared run SHALL be held for a person's approval before the draft exists. Under "Routine on its own" it SHALL also be held, because that preset allows only `journal.post` (`presets.rs:85-95`). A held payroll write SHALL be decidable only by a holder of `payroll:prepare`, whatever approver the policy names, because the stored approver spec carries `required_capability: "payroll:prepare"`.

9.3 The reach decisions SHALL be:

- `payroll.run.prepare`: `Offer`, the only payroll offer.
- `payroll.run.recompute` and `payroll.run.discard`: `Planned`.
- `payroll.run.decide`: `Exclude` (an approval decision).
- `payroll.settings.*`, `payroll.component.*`, `payroll.structure.*`, `payroll.employee.*`, `payroll.assignment.*` and `payroll.declaration.*`: `Exclude` (configuration and personal data).
- `payroll.run.submit`, `payroll.run.withdraw`, `payroll.run.post`, `payroll.run.reverse`, `payroll.salary.record_payment`, `payroll.salary.reverse_payment`, `payroll.liability.record_payment` and `payroll.liability.reverse_payment`: `Always`.

9.4 The tool SHALL be offered only to a new agent profile `agent.payroll_specialist`, through a reach grant for the group `payroll` (`apps/core/src/finance/copilot/reach/grants.rs:18-29`). Its read tool `sme.payroll_run_summary` SHALL be a registered SME tool contract (`apps/core/src/finance/copilot/sme/contract.rs:218`) requiring `payroll:read`.

9.5 WHEN an AI-prepared run is shown to the model, stored in an approval row or a work item, or rendered as the tool's readable preview THEN it SHALL carry only:

- the month, employee count and totals (gross, deductions, employer cost, net);
- the exception count per reason code.

It SHALL NOT carry an employee's name, code, pay amount, PAN, UAN, ESI number or bank detail, so no user-supplied text reaches the model through this tool. The person's own run screen shows the full detail.

9.6 The copilot eval matrix and the reach container tests SHALL cover the tool with one case per policy outcome (allowed and executed under a custom allow rule, held, denied), one case proving that a held write cannot be decided by a member without `payroll:prepare`, and one case each proving that `tools/invoke` and MCP cannot bypass the gate.

## 10. Authorization, privacy and audit

10.1 The system SHALL add the capabilities `payroll:read`, `payroll:prepare`, `payroll:approve` and `payroll:manage` to `apps/core/src/finance/authorization/roles.rs`.

- `payroll:read` and `payroll:prepare` SHALL require the `ledger:read` and `ledger:write` scopes respectively.
- `payroll:approve` SHALL require `invoice:approve`.
- `payroll:manage` SHALL require `workspace:write`.

By default only `SYSTEM_ADMIN` and `COMPANY_OWNER` hold them (`roles.rs:46`). Recording salary and statutory payments also needs the existing `payment:record`.

10.2 Every payroll read SHALL require `payroll:read`. A holder of `ledger:read` alone SHALL see only the aggregated payroll journals.

10.3 Every new command SHALL require its capability at the boundary (`authority.rs`), carry an idempotency key, write its receipt and audit before effects, and return the original receipt on replay. A replay with a different payload SHALL be `IDEMPOTENCY_CONFLICT`.

10.4 Profile, assignment, declaration and settings revisions, run events, salary payments and their reversals, and liability payments and their reversals SHALL be append-only at the database level. Retiring or exiting is a new revision, never a delete.

10.5 A payroll read or command for another tenant's or entity's id SHALL behave as not found.

10.6 (Replaced by 14.3.) Payroll command results and audit details SHALL carry only ids, states, counts and run-level or payment-level totals, never a per-employee amount or identifier. Approval previews requested by payroll SHALL carry only the month, the run kind and the employee count. In addition, the generic reads `reads/commands/get_receipt`, `reads/commands/read_receipt` and `reads/commands/list_audit_for_command` (`apps/core/src/api/v2/domains/commands.rs:19-90`), and `reads/workflow/list_approvals`, `get_approval` and `list_work_items` (`apps/core/src/api/v2/domains/workflow.rs:397-417`, `apps/core/src/finance/workflow/service.rs:1317-1363`) SHALL replace the result, audit detail, impact preview, amount and currency with a `restricted` marker for any operation that starts with `payroll.` when the caller lacks `payroll:read`.

10.7 The web Tasks inbox (`apps/web/src/features/tasks/decisions.ts:164-184`) SHALL route a `payroll.run.post` approval to the payroll run screen instead of offering the generic decision. Until the mobile payroll screens exist, the mobile Tasks list (`apps/mobile/src/screens/tasks/TasksScreen.tsx:63-86`) SHALL leave out approvals whose operation starts with `payroll.`.

## 12. Registers prepared elsewhere (added 25 December 2026)

Most firms run payroll in another program and only need its result in the books. An imported register becomes a payroll run, so approval, posting, correction and payment are the same whatever the source.

12.1 WHEN a holder of `payroll:prepare` gives a month and a CSV or tab-separated file (`payroll.register.read`) THEN the system SHALL keep its cells, find the heading row and suggest which columns are which. The file SHALL NOT be stored as media, and the command SHALL record only the file's name, month, row count and SHA-256.

12.2 WHEN a person confirms the columns (`payroll.register.map`) THEN employee code, total earnings and net pay SHALL each be named. An amount MAY be the sum of several columns. A column SHALL be used once. Nothing SHALL be read from a register whose columns no person confirmed.

12.3 WHEN a mapped register is shown THEN its problems SHALL be said in words, each with the rows it is about and whether it stops the import. These stop it: an amount that cannot be read for certain, or is negative or finer than a paisa; a row with pay and no employee code; a code used twice; a code no employee has; net pay that is not total earnings less the deductions; deductions that do not add up to the file's own total of them; a totals row that differs from the sum of the rows; a file with no pay in it; a month that already has a live regular run; a month that has not started. These are only pointed out: a name unlike the employee's; an employee who had left; an employee of ours the file leaves out; employee PF or ESI with no employer share.

12.4 WHEN a register is accepted (`payroll.register.accept`) THEN the checks SHALL run again in the same transaction, any stopping problem SHALL refuse it with `register_has_problems`, and otherwise one `REGULAR` run of source `REGISTER` SHALL be created in `DRAFT` with one line per row. The run's lines SHALL be exactly the rows.

12.5 WHEN a register is discarded THEN its cells SHALL be erased. The same file for the same month MAY be read again.

12.6 WHEN a run of either source is posted THEN 5.4 and 5.5 apply, except that a run of source `REGISTER` has nothing to recompute: its stored lines SHALL still give the approved digest. Only the account roles whose total is not zero need an account.

## 13. Paying salaries through payment runs (replaces 7.4 and the first line of Deferred)

13.1 WHEN a holder of `payroll:prepare` and `payment:prepare` prepares a salary payment run (`payroll.pay_run.create`) THEN it SHALL be a payment run of purpose `SALARY` in the same tables, file formats and life cycle as a run of bills, with one line per employee for what they are still owed and is not already in another open run. An employee without active bank details in the vault SHALL be left out by default and refused when named.

13.2 WHEN a salary run is exported, downloaded, changed, cancelled or has a payment returned THEN `payments.run.*` SHALL do it, with the same person-only rules, and SHALL also require `payroll:read`. Without it the run SHALL behave as not found. The approval such a run rests on is the payroll run's own: only pay from posted runs is owed.

13.3 WHEN the bank has paid (`payroll.salary.record_payment` with the run) THEN one journal for the whole amount SHALL be posted by default, so nobody's pay appears in the ledger; the statement's one debit then matches it as any recorded entry. A person MAY ask for one journal per employee, for a bank that debits each payment by itself.

13.4 WHEN a statement line could be an exported salary run or one of its payments THEN `banking.line.categorize` SHALL refuse to file it elsewhere with `confirms_salary_payment` unless the person says it is a separate payment.

## 14. Where salary data may not go (added 25 December 2026; replaces 9 and 10.6)

14.1 Every payroll command and read SHALL require its `payroll:*` capability, a person (never a service principal or an API key) and a request from the app itself (never the assistant's or the worker's channel).

14.2 No payroll read SHALL be in the assistant's read registry, no payroll command SHALL be offered to it, and the gate SHALL refuse every `payroll.*` operation from it. Requirement 9 is withdrawn: no payroll figure is sent to a model, totals included.

14.3 A payroll command's result, refusal, business ids, effects and audit detail SHALL carry only ids, states and versions: no name, no amount, no total and no count of employees. A person's note on a decision or a reversal SHALL be kept with the run, not with the approval.

14.4 Payroll code SHALL write no log line, and the types that hold pay SHALL print as a placeholder.

14.5 No payroll operation SHALL cause a webhook. The export of a salary run causes the existing `payment.released`, which names the run's id only.

14.6 The reads of payment runs, payments waiting for a statement line and suggestions on statement lines SHALL leave salary runs out for everyone; payroll's own reads show them.

14.7 A ledger journal posted by payroll SHALL name the month and nothing else.

## 11. Web and mobile

11.1 The web app SHALL add a Payroll tool (`/app/tools/payroll`) in the "People" tool group (`apps/web/src/app/nav.ts:231-236`), shown in the tools grid (`apps/web/src/features/tools/ToolsPage.tsx:11-12`) and in shell search (`apps/web/src/app/AppShell.tsx:178-186`) only to holders of `payroll:read`, read from the capability scope (`apps/web/src/lib/preferences.ts:115-123`). Opening the route without `payroll:read` SHALL show a one-sentence no-access state. It SHALL have these sections:

- Runs: list, run workspace with inputs, exceptions and lines, and send-for-approval, decide, withdraw, post and reverse actions.
- Employees: list and record, with profile, assignment, declarations and beneficiary choice.
- Payments: employee outstanding, record payment and reverse payment.
- Liabilities: due, paid and outstanding per authority and month, record payment and reverse payment.
- Setup: settings, account map, components and structures.

11.2 The UI SHALL follow the shared design specification (`/Users/jai/.agents/DESIGN.md`, ADR-0012):

- Radix-based primitives from `@finops/ui/primitives` and token-only Tailwind classes, with no hex codes or arbitrary values;
- one primary action per view, and tabular numerals for money;
- button copy as plain verbs, never "Submit";
- status never conveyed by colour alone; the empty state is one sentence and one action;
- inline errors with a recovery action;
- 375px and 1280px layouts with no horizontal page scroll, in light and dark themes.

Wide tables become stacked rows below 768px.

11.3 The record-payment dialogs SHALL state, before the person confirms, that they record a payment already made at the bank and that payroll sends nothing to the bank.

11.4 The mobile app SHALL let a holder of `payroll:approve` review a run summary (totals only) and approve or reject it. Recording payments and setup stay on the web.
