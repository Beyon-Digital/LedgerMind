# Payments, onboarding, workbench actions and webhooks (roadmap Phase 7, streams 4 to 7)

Scope: gaps F3, F4, F8, F7 and F6 from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md), in the roadmap's stream order:

- Stream 4: payment runs and bank payment files for upload (prepare and export only), and multi-currency allocation in AR/AP (F3, F4).
- Stream 5: guided onboarding: opening balances, bank, tax, chart import, and a country-specific starter chart, India first (F8).
- Stream 6: workbench actions for assets, treasury, consolidation and automations, and journal reversal (F7).
- Stream 7: outbound webhooks, signed, retried, per tenant and audited (F6).

Continues [usable-core](../usable-core/requirements.md) (payee vault, bank accounts, fiscal years, team), [party-item-data](../party-item-data/requirements.md) (party record, `EntityPicker`) and [tax-runtime-packs](../tax-runtime-packs/requirements.md) (tax packs as extension data, `tax.registration.enable`). Governing decisions: [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md) (AI writes) and [ADR-0012](../../../docs/finance-os/adr/0012-shared-design-system-migration.md) (shared design spec). Where this spec had to make a product decision, the default it took is listed under "Owner decisions (defaults taken)" in [design.md](design.md); every default is the safer choice.

Constraints that bind every requirement:

- Money is exact `Decimal` over `NUMERIC(28,4)`, travels as decimal text and is rendered only through `render::format_money`; no binary float anywhere, including in bank files and webhook payloads.
- Every write is a command through `uow::execute` (`apps/core/src/finance/commands/uow.rs:339`), so its receipt and audit row exist in the same transaction as its effect; audit failure blocks the write.
- Append-only history: posted journals, issued documents, allocation events, payment records, intent events, approvals and audit rows are never updated in place or deleted. Every correction is a forward compensating command.
- Tenant isolation through `db::routing`; nothing in this spec reads another tenant's schema.
- Every command takes an idempotency key; a replay returns the original receipt.
- Prepare and export only: no live payment release, no network call to a bank or payment provider, no bank feed, no filing partner.
- Every AI-originated write goes through the governed gate (`apps/core/src/finance/copilot/act_gate.rs`). Releasing a payment always needs a person (`act_gate::is_floor_operation`, `act_gate.rs:120`); an AI call can never edit a policy set, decide an approval or register an automation (`act_gate::excluded_reason`, `act_gate.rs:104`). Every new command gets exactly one row in `finance/copilot/reach/decisions.rs`, checked by `api/v2/reach_coverage.rs`.
- The golden parity suite and `tests-container/tests/schema_diff.rs` stay green: new tables and columns arrive only as new tenant-template migrations, and each new table is added to the schema_diff extra-table list.
- No financial `/api/v1` route is added (AGENTS.md, HC11).
- Web screens follow the shared design spec (`/Users/jai/.agents/DESIGN.md`, `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`): Radix-based primitives from `@finops/ui/primitives`, token-only Tailwind classes, one primary action per view, tabular numerals for money, status never by colour alone.

## Glossary

- **Payment run**: a person's batch of vendor payments from one funding bank account on one value date, exported as one bank upload file.
- **Run line**: one payee group inside a run: one party, one beneficiary (payee bank record), one or more AP open items, one payment intent.
- **File intent**: a `payment_intents` row whose connector is `FILE`: released by being written into a bank upload file, never dispatched to a provider.
- **Reservation**: the amount of an AP open item held by a live intent, derived from the intent's pinned targets. An intent is live while it is `RELEASED_TO_FILE`, or while it is `PREPARED` or `APPROVED` and its approval can still be used (not expired, revoked, rejected or consumed). A reserved amount cannot be paid, allocated, written off or voided by any other path.
- **Child invocation**: the per-line invocation a multi-line command derives for each line (idempotency key `<outer key>#<line key>`, the pattern document journal legs use), so per-line rows get distinct deterministic identities under one receipt.
- **Bank file format**: a coded writer (ISO 20022 `pain.001` XML or delimited text) plus its `PAYMENT_FILE` configuration rows in an activated extension pack.
- **Cross-currency allocation**: applying unapplied cash held in currency S to an open item in currency I, where S differs from I.
- **Starter chart**: the chart of accounts and suggested account-role mappings seeded when a workspace is provisioned.
- **Opening batch**: the set of opening balances for one book at one go-live date: a trial balance of balance-sheet accounts plus outstanding customer and vendor documents.
- **Manual journal**: a primary-book journal posted by a person's own `journal.post` command (a `journal.post` receipt exists for the journal's command id), as opposed to one posted inside a document, payment, asset, FX, opening-balance, book-adjustment or other lane command.
- **Webhook endpoint**: a workspace-owned HTTPS URL subscribed to named event types, with a signing secret held sealed in the tenant schema.

## 1. Payment runs and bank payment files (F3)

1.1 WHEN a holder of `payment:prepare` creates a payment run, naming a funding bank account, a value date, a due-on-or-before date and optionally a set of vendors THEN the system SHALL propose one line per (vendor, payee bank record) holding every AP open item of the run's book that is `OPEN`, not on hold, due on or before the date, in the bank account's currency and not already reserved, and SHALL list every other due item of those vendors as excluded with a named reason (`on_hold`, `no_payee`, `payee_retired`, `payee_details_not_in_vault`, `currency_mismatch`, `already_reserved`, `not_whole_minor_units`).

1.2 WHILE a run is in `DRAFT` THEN a person SHALL be able to exclude a line or an item, and lower the amount to pay on an item (never above its open amount), and every change SHALL advance the run's `row_version`; a stale `expected_version` SHALL be refused without change.

1.3 WHEN a person prepares a `DRAFT` run THEN the system SHALL create one file intent per remaining line through the existing intent contract (`settlements::intents::prepare`), each line under its own child invocation, pinning the targets, the payee bank record revision, the funding account and the value date into each intent's digest, SHALL pin the payee bank record's and the funding account's vault references on the run, SHALL request one bound approval per intent, and SHALL move the run to `PREPARED` with a run digest computed over the sorted intent digests and the funding reference.

1.4 The total reserved on any AP open item by live intents SHALL never exceed that item's open amount, under any interleaving of concurrent prepares, single payments (`payments.prepare`) and treasury suggestions (`treasury.suggestions.apply`). A prepare that would exceed it SHALL be refused (`FORBIDDEN`, `already_reserved:<open_item_id>`) and SHALL write nothing. Reservations SHALL be computed from the targets already pinned on every intent, so intents created before this feature count.

1.5 WHEN a person decides a prepared run THEN each line SHALL be approved or rejected through the existing bound-approval path (`workflow/approval.rs`), the decider SHALL hold `payment:approve`, the separation-of-duties rule and its sole-approver waiver SHALL apply, and a rejected line's intent SHALL be `REJECTED` and its reservation released. An AI-originated call to decide a run line SHALL be refused by the gate before any policy evaluation (`act_gate::excluded_reason`).

1.6 WHEN a holder of `payment:release` exports an approved run THEN the system SHALL, for each approved line, verify the approval binding (digest, operation, unexpired, beneficiary revision unchanged), consume the approval once, move the intent to `RELEASED_TO_FILE`, and produce one bank file containing exactly those lines; a line whose binding no longer verifies SHALL become `LEFT_OUT` with its reason, its intent `CANCELLED` and its approval revoked. The export SHALL be refused when no line verifies, and SHALL be refused (`funding_details_changed`) when the funding account's vault reference differs from the one pinned at prepare. Exporting SHALL make no network call.

1.7 Export SHALL be a payment release for every governance purpose: the act gate SHALL treat it as a floor operation (never ALLOW for an AI-originated call), its reach decision SHALL be `Floor`, and only a person may perform it.

1.8 WHEN a run is exported THEN the system SHALL record the format and a snapshot of its pack configuration, the writer version, the file's message id and creation time, line count, control total (exact decimal, equal to the sum of the exported intents), file name and the SHA-256 digest of the file bytes, and SHALL NOT store the file bytes. WHEN a holder of `payment:release` downloads the file THEN the system SHALL first execute an audited download command through `uow::execute` (receipt and audit committed before any byte is built), SHALL regenerate the file only from the export record's pins and the pinned vault references (never the payee's or bank account's current reference), and SHALL refuse with no bytes if the regenerated digest differs from the recorded one. A replayed export SHALL return the original digest.

1.9 Full account numbers SHALL appear only inside the downloaded file. They SHALL NOT be written to any command payload, receipt, effect, audit row, outbox event, log line, webhook payload or table other than the vault's sealed ciphertext (`bank_detail_secrets`, migration `m20261118_000156`).

1.10 WHEN a bank file is generated THEN every amount SHALL be the intent's exact decimal amount formatted to the format's minor units without rounding; an amount that is not a whole number of minor units (for INR, any non-zero third or fourth decimal) SHALL have been excluded at run creation (1.1), so no rounding can ever occur at export.

1.11 The India pack SHALL ship two formats: ISO 20022 `pain.001.001.03` and a generic bulk-upload CSV for NEFT, RTGS and IMPS. Before a line is prepared the system SHALL validate the payee's IFSC (`^[A-Z]{4}0[A-Z0-9]{6}$`) and account number shape, and the funding account's own sealed details; a line that fails SHALL become `EXCLUDED` with the reason (`payee_ifsc_invalid`, `payee_account_invalid`, `amount_over_mode_limit`), the remaining lines SHALL be prepared, and the prepare SHALL be refused when no line remains. The payment mode per line SHALL follow the format's pack data (amount thresholds), and a person MAY override the mode for a run among the modes the format allows.

1.12 WHEN the funding bank account has no sealed account number and routing code THEN the run SHALL be creatable but SHALL NOT be preparable, and the screen SHALL say what is missing and offer to add it. A person with the capability that opens bank accounts SHALL be able to store the funding account's details through a dedicated route that seals them (the same pattern as `commercial.bank_detail.store`).

1.13 WHEN the bank has processed the file THEN a holder of `payment:record` SHALL record each line's outcome: `PAID` (bank reference, value date) books the payment through the existing payment path (`settlements::payments::record`), allocating exactly the intent's targets, deduplicated on the bank reference as a provider source, and never blocked by the line's own reservation; `RETURNED` (reason) moves the intent to `FILE_RETURNED`, releases the reservation and leaves the open items exactly as they were. If booking is refused for any other reason, nothing SHALL change, the line SHALL stay `IN_FILE` and the reason SHALL be shown. The run SHALL be `CLOSED` when every line is terminal (`EXCLUDED`, `REJECTED`, `LEFT_OUT`, `PAID`, `RETURNED` or `CANCELLED`). An AI-originated call to record a line outcome SHALL be refused by the gate before any policy evaluation.

1.14 WHILE a run is `DRAFT` or `PREPARED` THEN a person SHALL be able to cancel it: every live intent becomes `CANCELLED`, every reservation is released, and every outstanding approval is revoked with its work item resolved. Any holder of `payment:prepare` MAY cancel; the revocation is part of the cancel and records the cancelling person. An exported run SHALL NOT be cancellable; its exported lines resolve only through 1.13.

1.15 The existing single-payment flow (`payments.prepare` / `approve` / `release` with the `LIVE` and `SANDBOX` connectors) SHALL behave exactly as today; a `LIVE` release SHALL still park at `RELEASE_DISABLED`.

1.16 WHEN a person opens Payments THEN the app SHALL show payment runs (draft, waiting for approval, ready to export, exported, closed) beside the existing single-payment queue, and SHALL let each role act on its step only: create and edit (preparer), approve or reject lines (approver), export and download (releaser), record outcomes (recorder). Each step SHALL show its control total and line count, and a person SHALL never be asked to type an identifier.

1.17 WHILE an AP open item has a reservation THEN every other path that reduces or ends what is payable on it (payment record, payables allocation, unapplied-cash apply, FX payment and FX apply, cross-currency allocation, debit-note application, write-off, close, and void or cancel-replace of the bill) SHALL refuse any amount above `open_amount − reserved` (`in_payment_file:<run_id>` when the blocking intent is in an exported file, else `reserved_by_intent:<intent_id>`) and write nothing. Only the reserving intent's own booking (a sandbox release or a run's `PAID` outcome) MAY use its reserved amount.

1.18 A holder of `payment:prepare` SHALL be able to cancel a single `PREPARED` or `APPROVED` intent created by `payments.prepare` or `treasury.suggestions.apply` (`payments.intent.cancel`), which revokes its approval and resolves its work item. An intent whose approval has expired, been revoked or been rejected SHALL NOT reserve, whether or not it has been cancelled.

1.19 A file intent SHALL be decided only through its payment run; `payments.approve` on a file intent SHALL be refused (`lifecycle:use_payment_run`), and the single-payment approval queue SHALL NOT list run lines.

## 2. Multi-currency allocation (F4)

2.1 WHEN a holder of `payment:record` applies unapplied cash held in currency S to an AR or AP open item in currency I, with S different from I, THEN the person SHALL state both amounts: the amount of S consumed and the amount of I cleared. Both SHALL be positive, the S amount SHALL NOT exceed the settlement's unapplied residual, the I amount SHALL NOT exceed the item's open amount, and party and book SHALL match.

2.2 WHEN such an allocation is applied THEN in one transaction the system SHALL: reduce the source settlement's residual by the S amount; create a cross-currency settlement source in currency I for exactly the I amount and append its allocation event on the item, so every AR/AP settlement source and allocation event stays in its own currency; value the consumed cash at the settlement's bound rate (rate 1 when the currency is functional) and relieve the item's functional carrying amount proportionally (the FX lane's derived carry, including posted revaluations, cleared in full when the item is fully cleared); post one balanced journal in functional currency whose difference is realised exchange gain or loss on the accounts mapped to `FX_GAIN_REALIZED` / `FX_LOSS_REALIZED`; and append one immutable cross-currency link row recording both amounts, both rates and their stored rate versions, the functional figures and the journal.

2.3 WHEN the rate implied by the two amounts differs from the stored cross rate for the accounting date (derived through the functional currency) by more than the tolerance (a fixed 2.0000% in this phase) THEN the allocation SHALL be refused unless the person acknowledges the variance with a reason, which SHALL be recorded on the link row and in audit. WHEN no stored rate exists THEN the allocation SHALL be refused with `RATE_REQUIRED`; the system SHALL never assume 1:1 or fetch a rate.

2.4 WHEN a cross-currency allocation is reversed through `fx.allocation.reverse` THEN the system SHALL append a reversal allocation event, restore the item's open amount, its functional carry and the source settlement's residual by exactly the recorded amounts, and post the exact mirror of the recorded journal, never re-rating. A second reversal SHALL be refused (or converge to the first receipt on replay).

2.5 Same-currency allocation through `payments.*`, `fx.*`, `receivables.*` and `payables.*` SHALL behave exactly as today; their existing `currency_mismatch` refusals (`receivables/allocations.rs:320`, `payables/allocations.rs:390`, `fx/settlement.rs:1411`) SHALL remain, and the refusal reason SHALL point the person to the cross-currency allocation.

2.6 WHEN a person views a receipt or payment with unapplied cash, or an open item in a foreign currency THEN the app SHALL offer "Apply across currencies", showing both amounts, the implied rate, the stored rate, the variance and the resulting realised gain or loss before the person confirms.

2.7 The guard that refuses SECONDARY books through the generic book path (`finance/context/books.rs:99`, `:186`) SHALL stay as it is; secondary books continue to be created and activated only through `books.secondary.create` and `books.initialize`.

2.8 WHILE a cross-currency allocation stands THEN every other path that would reverse it or its source (`receivables.allocation.reverse`, `payables.allocation.reverse`, `payments.allocation.reverse`, the corrections commands, `commercial.document.void` and `cancel_replace` of the item's document, and reversal of the receipt or payment) SHALL be refused naming `fx.allocation.reverse`, and SHALL write nothing.

## 3. Country starter chart and account roles (F8)

3.1 WHEN a workspace is provisioned with country `IN` THEN the system SHALL seed the India starter chart, which SHALL contain every account of today's generic chart with the same number, name and type, plus the India additions listed in the design; WHEN provisioned with any other country THEN the seeded chart SHALL be exactly today's chart. Re-provisioning SHALL remain idempotent.

3.2 No starter-chart account number SHALL equal a `suggested_number` declared by any bundled tax pack, so enabling a tax registration never collides with or renames a starter account. Tax accounts SHALL continue to be created by the tax registration (5b), not by the starter chart.

3.3 WHEN a workspace is newly provisioned THEN the system SHALL map every account role that the starter chart suggests (AR control, AP control, customer and vendor advances, default revenue and expense, tax payable and receivable, bank fees, suspense, and the realised FX gain and loss roles `FX_GAIN_REALIZED` and `FX_LOSS_REALIZED` where present, mapped by their stored role strings) for the primary book, in the provisioning transaction, so a new workspace can issue an invoice and post a bill without manual mapping.

3.4 WHEN an existing workspace has unmapped roles THEN the setup checklist SHALL list them and a person SHALL be able to apply the suggested mappings in one command, which SHALL only add missing mappings and SHALL never change an existing one.

3.5 The starter charts and their role suggestions SHALL be data (one file per country plus a generic file), not code branches, so a new country's chart is added without changing the seeding code.

## 4. Chart import (F8)

4.1 WHEN a person uploads a CSV of accounts (number, name, type, optional active flag) THEN the app SHALL show a preview classifying each row as `create`, `update` (with the fields that would change), `unchanged` or `invalid` (with the reason), and SHALL write nothing until the person confirms.

4.2 An import SHALL never change the type of an account that has any posted journal line, and SHALL never deactivate an account mapped to an account role or used as a bank account's ledger account; such rows SHALL be `invalid` with the reason.

4.3 WHEN the person confirms THEN the commit SHALL apply exactly the previewed `create` and `update` rows in one atomic command; re-importing the same file SHALL classify every row as `unchanged` and SHALL have nothing to commit.

4.4 The preview SHALL be deterministic for the same file and chart, and SHALL accept at most 2,000 rows.

## 5. Opening balances (F8)

5.1 WHEN a person starts opening balances THEN they SHALL choose a go-live date inside an open fiscal period of the primary book, and the system SHALL keep one draft opening batch per book that the person can save and resume.

5.2 The batch SHALL hold (a) a balance per balance-sheet account (asset, liability, equity) as an exact decimal debit or credit, and (b) one row per outstanding customer invoice and vendor bill at go-live (party, original number, original date, due date, currency, outstanding amount). Revenue and expense accounts SHALL be refused in (a), and the AR and AP control accounts SHALL be refused in (a) because their balances come from (b).

5.3 WHEN the batch is shown THEN the app SHALL show total debits, total credits, the difference that will post to the Opening balance equity account, and the AR and AP totals implied by (b); a non-zero difference SHALL be shown as a warning with its amount, not hidden.

5.4 WHEN a person commits the batch THEN in one transaction the system SHALL post one opening journal dated the go-live date for (a) with the difference to Opening balance equity, and SHALL issue one opening document per row of (b), each under its own child invocation, with one line to Opening balance equity and no tax, so each materializes its AR or AP open item through the existing issue path. Opening documents SHALL be dated the go-live date for accounting and SHALL keep the original document date as their issue date and the original due date as their due date. They SHALL use a dedicated number series, keep the original number as their reference, and be marked as opening documents.

5.5 Opening documents SHALL carry no tax rows and SHALL be distinguishable by a stored marker so that tax returns and tax reports (roadmap Phase 5e) can exclude them.

5.6 A foreign-currency opening item SHALL be valued at a stored rate for the go-live date; with no stored rate the commit SHALL be refused with `RATE_REQUIRED`.

5.7 A committed batch SHALL never be edited. WHILE a committed batch exists for a book THEN a second commit for the same book SHALL be refused. Correction is forward-only through one compensating command (`setup.opening.reverse`) that, in one transaction, posts the exact mirror of the opening journal, voids every opening document, and marks the batch reversed; it SHALL be refused while any opening item has a standing allocation or a live reservation. After it, a new batch MAY be committed. `journal.reverse` SHALL refuse the opening journal naming `setup.opening.reverse`.

5.8 WHEN the opening batch is committed THEN every entered account's balance at the go-live date SHALL equal its entered balance, the AR and AP control balances SHALL equal the totals of the opening customer and vendor items, and Opening balance equity SHALL hold the single figure that balances the whole batch (entered debits less entered credits, plus opening receivables, less opening payables, as a credit), which is the figure shown before commit.

5.9 WHEN a bank account's ledger account has an opening balance THEN the setup screen SHALL offer to use it as that account's first reconciliation opening balance.

5.10 Committing opening balances SHALL require `journal:post`, plus `bill:post` when the batch has vendor items and `invoice:issue` when it has customer items; reversing them SHALL require `journal:post`, plus `bill:approve` and `invoice:correct` respectively, the same capabilities as issuing and voiding those documents directly.

## 6. Guided setup (F8)

6.1 WHEN a person who holds `entity:manage` opens the workspace after provisioning THEN the app SHALL offer a setup checklist with these steps, each showing done, not started, needs attention or not needed: business profile, chart of accounts (with import), account roles, bank accounts (with funding details for payment files), tax registration (only the steps the workspace's country needs), opening balances, team, and AI autonomy preset (read-only in this phase: it shows the active preset; changing it belongs to the roadmap Phase 3 autonomy settings screen).

6.2 Every step's state SHALL be derived from what is recorded in the books (not from a stored flag), except "not needed", which a person sets with a reason through an append-only command and can clear.

6.3 Each step SHALL open the existing screen or dialog for it (`banking.account.open`, `tax.registration.enable`, team invites) rather than a copy, and SHALL return to the checklist. The autonomy step SHALL link to the autonomy settings screen only once that screen exists; no preset screen is built by this spec.

6.4 The checklist SHALL never block using the product; it SHALL be reachable from Settings and from Home until every step is done or not needed.

## 7. Journal reversal (F7)

7.1 WHEN a holder of `journal:post` reverses a manual journal (a primary-book journal with a `journal.post` receipt) THEN the system SHALL post one new journal whose lines are the exact mirror of the original (each debit becomes a credit of the same amount and currency, same accounts and dimension sets), with `reversal_of` set to the original journal id, through the same posting path and period gate as `journal.post`.

7.2 The reversal date SHALL default to the original accounting date when its period is open; otherwise the person SHALL choose a date in an open period. A closed period SHALL never be posted to.

7.3 A journal SHALL be reversed at most once; a second reversal SHALL be refused naming the existing reversal. A reversal SHALL NOT itself be reversed (the person posts a new journal instead).

7.4 WHEN the journal was posted inside another command (document issue, payment, allocation, asset, FX, consolidation, inventory, intercompany, opening balances, or a secondary-book adjustment) THEN the reversal SHALL be refused with the reason `reversal_owned_by_lane:<operation>` naming the command that corrects it (void, allocation reverse, revaluation reverse, `setup.opening.reverse`, a new `books.adjustment.post`, and so on), or `not_a_manual_journal` when no owning lane link is found.

7.5 The original journal and its lines SHALL be unchanged, and both journals SHALL show their link in the journal detail screen.

## 8. Workbench actions (F7)

8.1 WHEN a person with the required capability opens Assets THEN they SHALL be able to register an asset, capitalize it, revise its schedule, post due depreciation (with the count and total shown before confirming), impair it and dispose of it, and register and settle a deferral, through the existing `assets.*` commands. Lease commands SHALL stay unavailable (F5 is out of scope).

8.2 WHEN a person opens Treasury THEN they SHALL be able to declare cash accounts, register and withdraw assumptions, run a forecast, evaluate a scenario, propose a transfer suggestion and apply it (which prepares a payment that still needs a person's approval and release), through the existing `treasury.*` commands.

8.3 WHEN a person opens Group reporting THEN they SHALL be able to create, activate and archive a group, add, update and remove members, put and retire account mappings, create, review and retire elimination rules, and execute a run, through the existing `consolidation.*` commands; the existing rule that a different person reviews an elimination rule SHALL be shown, not bypassed.

8.4 WHEN a person opens Automations THEN they SHALL be able to register, import, activate (review), suspend, disable and cancel an automation through the existing `agent.automation.*` commands. These actions SHALL be available to people only; their exclusion for AI-originated calls (`act_gate.rs:109`) SHALL stay.

8.5 Every action SHALL use a dialog built on the shared primitives, pick records through searchable pickers (never a pasted identifier), send one idempotency key per dialog session (a double submit yields one receipt), send `expected_version` where the command takes one, show the command's refusal reason in words with a recovery action, and refresh the affected reads on success.

8.6 Any action that posts to the ledger SHALL show, before confirming, the accounts and exact amounts it will post where the command's inputs determine them, or say plainly that the server computes them.

## 9. Outbound webhooks (F6)

9.1 WHEN a holder of `entity:manage` creates a webhook endpoint with an HTTPS URL, a description and a set of event types from the published catalog THEN the system SHALL store it for that workspace only, generate a signing secret server-side, seal it in the tenant schema, and return the secret exactly once in the creation response. The secret SHALL never appear in a command payload, receipt, audit row, log, read or later response.

9.2 The system SHALL refuse an endpoint URL that is not `https`, that carries credentials, or whose host resolves to a loopback, private, link-local (including cloud metadata), unspecified, multicast or reserved address; it SHALL check again at every delivery and pin the connection to the checked addresses, never follow redirects, and cap each delivery at 10 seconds.

9.3 WHEN a command that maps to a catalog event type commits a fresh successful outcome THEN, in the same transaction, the system SHALL stage one delivery per active endpoint subscribed to that type. A replayed command, a denied command (including a denial recorded as a receipt), a failed command and a rolled-back command SHALL stage nothing.

9.4 Each delivery SHALL be an HTTP POST of a JSON body with headers carrying the event id, event type, delivery attempt and a signature `t=<unix seconds>,v1=<hex HMAC-SHA256(secret, "<t>.<raw body>")>`. During a secret rotation's overlap window the header SHALL carry one `v1` per valid secret.

9.5 Payloads SHALL be thin: event id, type, occurred-at, contract version and the affected record's identifiers, numbers, status, currency and amounts (decimal text through `format_money`). They SHALL never contain a bank account number, a sealed reference, a tax identity value, a person's contact details or any secret.

9.6 WHEN a delivery gets a 2xx response THEN it SHALL be marked delivered; otherwise it SHALL be retried on the webhook schedule (9 attempts; delays 1 min, 5 min, 30 min, 2 h, 6 h, 12 h, 24 h, 24 h; about 68.6 hours end to end), then marked dead with a review work item. No HTTP call SHALL happen inside a database transaction. Every attempt SHALL be appended to an attempt log (time, status code or error class, duration), never the response body.

9.7 WHEN an endpoint's deliveries dead-letter for the configured number of consecutive events THEN the endpoint SHALL be paused automatically with the reason recorded. WHILE an endpoint is paused its pending deliveries SHALL be held without spending attempts. A person SHALL be able to resume it, which releases held deliveries and re-arms dead deliveries only on request.

9.8 A person SHALL be able to pause, resume, change events or URL, rotate the secret (with an overlap window), send a test event, see recent deliveries and their attempts, redeliver a dead delivery, and disable an endpoint (disabled endpoints are kept, never deleted). Every one of these SHALL be an audited command.

9.9 An endpoint SHALL only ever receive events of its own workspace.

9.10 An AI-originated call SHALL never create, change or test a webhook endpoint (it would be a data egress path); the gate SHALL refuse every `webhooks.*` operation before evaluation.

9.11 WHEN a person opens Settings THEN a Webhooks section SHALL list endpoints with status, event types and last delivery result, and SHALL provide the actions in 9.8 with the secret shown once after creation or rotation with a copy action.

## 10. Authorization, audit and AI reach

10.1 Every new command SHALL require an existing capability (no new capability is introduced): payment runs use `payment:prepare`, `payment:approve`, `payment:release` and `payment:record` by step; cross-currency allocation uses `payment:record`; single-intent cancel uses `payment:prepare` and file download `payment:release`; setup, starter-chart roles and webhooks use `entity:manage`; chart import uses `journal:post`; opening balances use `journal:post` plus the document capabilities in 5.10; journal reversal uses `journal:post` with a claim like `journal.post`.

10.2 Every new command SHALL be registered in `api/v2/suite/mod.rs` (`OPS`), in `finance/commands/authority.rs` (sorted, because it is binary-searched) and in `finance/copilot/reach/decisions.rs` (sorted) with exactly one decision, and the generated catalog SHALL be regenerated.

10.3 No new command SHALL be offered to a model in this phase: run export is `Floor` and in `act_gate::is_floor_operation`; run approval, run outcome recording, file download, funding-detail storage and every `webhooks.*` command are `Exclude` and refused by `act_gate::excluded_reason` before any policy evaluation; everything else is `Always`.

10.4 Every new read SHALL require the matching read capability, resolve the entity from the caller's binding, return money as text, and never return a secret or a sealed reference.

10.5 Mobile screens for these features are out of scope for this phase; the API SHALL be usable by a later native client without change.
