# LedgerMind UX v2.0.1 — implementation plan

Source authority: `UX_HANDOFF.md` + `SCREEN_INDEX.md` + `design-map.json` (design_version 2.0.1) + `KICKOFF.md` (kickoff brief). Figma file `ow2pqKhjHANUgc2VLe4C7g`.

Baseline: `main` @ `639aed9` (Finance OS hard cutover HC00–HC13 complete). Baseline checks: `apps/web` eslint+tsc clean; `packages/ui`, `packages/ui-native` lint+tsc clean; `packages/design-tokens` has **no resolvable eslint config** (pre-existing; eslint exits "no config found").

Integration branch: `devin/ux2-integration`. Lane branches: `devin/ux2-<lane>` off it; draft PRs back to integration; umbrella PR integration→main at acceptance. Integration owner (this session) owns: design-tokens, packages/ui|ui-native|icons|api-client contracts, navigation/shell, auth/scope, lockfiles, docs/ux-v2 ledgers. Workers own disjoint feature paths only.

## Phase gates (per kickoff §6)

| Phase | Contents | Gate |
|---|---|---|
| 0 Baseline | this doc + coverage.json + handoff pack | ledger committed |
| 1 Foundations | tokens→atoms→molecules (ui + ui-native), all mapped interaction states | both themes + small-width render checks, package tests |
| 2 Shell | Home/Tasks/Money/Ask + More tools; 232px sidebar / 88px rail / bottom tabs; scoped context header; typed recovery states | real context reads; keyboard + SR labels; web+native parity |
| 3 Everyday | lane A money-in (invoice→receipt→part-paid); lane B money-out/documents (upload→review→duplicate→bill-approved, expense); lane C Ask read-only (ask/working/answer/history/ai-settings/memory) | each lane wired to v2 contracts, owner drives web+native |
| 4 Dependent | payments prepare→approve→release→sent→settled + unknown recovery; recon match; Act proposals via workflow.preview | real preview/receipt contracts; independent authorization |
| 5 Expert | close (blocked/ready/confirm/closed), tools index, workspace switching, settings, onboarding/sign-in, workbenches (accounting/journal/report/audit/procurement/inventory/projects/assets/tax/treasury/group/automations) | represented behavior only; full-flow gaps stay explicit |
| 6 Acceptance | 14 flows E2E web+native; financial truth cases; themes; breakpoints; a11y; retire replaced UI | all gates; umbrella PR |

## Lane ↔ screen assignment (69 states; coverage.json is authoritative)

- **P2 shell**: home, tasks, money, tools(index), offline, conflict, unavailable — plus base layouts (workspace/decision/review templates)
- **P3a money-in**: invoice-new, invoice-review, invoice-issued, invoice, receipt, receipt-recorded, invoice-part-paid
- **P3b money-out**: upload, document-review, duplicate, evidence, bill-review, bill-approved, expense, expense-submitted
- **P3c ask**: ask, ask-working, ask-answer, chat-history, ai-settings, memory-cleared
- **P4 dependent**: payment-prepare/approve/release/sent/settled, unknown, bank, bank-match, bank-matched, ask-proposal, ask-result, ask-cancelled, period-blocked
- **P5 expert**: close, close-blocked, close-ready, close-confirm, close-closed, workspace, workspace-empty, settings, sign-in, verify-code, onboarding, welcome, accounting, journal, report, audit, procurement, inventory, inventory-item, projects, assets, tax, treasury, group, automations
- Dark variants (home-dark, ask-dark) ship with their screens via theme tokens — no separate routes.

## Financial-truth invariants (enforced in lanes)

- Money: Monetary_String end-to-end; never float math; balances from authoritative reads only.
- Receipt/invoice: issue ≠ collected; partial receipt leaves remaining per `receivables/get_open_item` allocation data.
- Recon: match creates link only — never a second receipt.
- Bill approve ≠ payment; payment prepare/approve/release are separate authorized commands.
- OUTCOME_UNKNOWN: recover via `commands/read_receipt` on original idempotency identity — never re-post.
- Close blocked: cannot reach close-confirm; fresh `close.readiness.evaluate` preview required.
- Drafts stay scoped to their entity/book; cancelled on scope change.

## Known baseline risks / notes

- `design-tokens` eslint config missing (pre-existing) — lint via tsc+prettier for that package; record, don't fix silently.
- Mobile app today uses a left drawer; v2 requires bottom tabs on compact — shell rewrite in P2 (native).
- No `tax.*` v2 command namespace; tax workbench likely reads `extensions.*` packs — lane owner verifies and reports.
