# Ledger studio cloud verification — 26 October 2026

Status: cloud functional verification passes, including the final counted
PostgreSQL gate: **676 passed, zero failed or ignored**, in 2690 seconds.
Merge/release acceptance remains pending separately approved live-AI verification
and the explicitly unrun platform/vendor checks below.
The later web-session and actual Py-mono verification is recorded separately in
[the authentication handoff](ledger-studio-pymono-auth.md).

## Source and provenance

The exact handoff was draft PR #141 at
`dc5d302a8ecfb972a41290329a5dbf82770456d0`, based on `bd5981d3`.
At the user's request, the task was rebased onto freshly fetched main
`553b44c95dc20979defc60c77010af32091aed4b`. That main already includes merged
PR #139, so durable PDF extraction and auth recovery are upstream dependencies.
No unrelated feature branch was merged by this continuation.

The finance/redesign code and browser harness checkpoint is
`6c935fadc217acde730b3cd299af66c8856c4e5b`. The final full PostgreSQL gate ran
at `7643396046189da05769cb1240dbe0d7e9855757`, after three test-only migration
fixtures were corrected to declare explicit perimeter scopes. Executable source
and browser harnesses are unchanged between those checkpoints. The subsequent
authentication follow-up adds browser session handling at `b9ca62a` and callback
claim checks at `308cb69`; it does not change the core/worker executable source.
All 58 original task
paths were retained: four support files are already byte-identical in main
(icons index, shared illustration, rows and UI index), and the other 54 remain
in the task diff. The exact source was fetched from GitHub; no Library archive
or old artifact was applied. Current core/worker executables were built from
source in Linux. No Mac was operated and no user key was transferred.

## Requirements-to-evidence matrix

All companies, documents and amounts are synthetic. HTTP and browser checks use
actual core/worker processes, PostgreSQL, local media, canonical commands and
durable Copilot APIs. The loopback model and identity issuer are fixtures.

| Requirement | Evidence on the integrated application | Limits |
| --- | --- | --- |
| Coherent product theme, icons and illustrations | 34 bespoke glyph masters, seven themed vector plates, shared ledger mark; real Chromium review of studio shell, overview, auth, Copilot, accounting, documents and settings | Browser visual review is not exhaustive accessibility or native acceptance |
| Responsive exact money | Posted 15-digit and maximum positive/negative balances; exact raw selection and 320/375/390/768px bounds checked. Final production run verifies actual journal and receipt readback | Earlier maximum-value reports supplement the final 15-digit production run; not a physical keyboard/device test |
| First company and authorization | Real RS256/JWKS/PKCE browser flow from zero assignments, wizard provisioning, welcome and accounting; later actual Py-mono email/phone OTP, stable pairwise identity, refresh, recovery and scoped logout pass 8/8 with its non-delivering sink. PostgreSQL rejects invalid/expired/wrong-issuer/wrong-audience tokens and foreign tenant/book access | External email/SMS delivery and deployed registration remain unverified. Provisioning rejects profiles bound to a different issuer; no silent rebinding or grant backfill |
| Workspace isolation and navigation | Real menu switches between two HTTP-created companies with distinct account rows, correct tenant/book reads and no cross-workspace rows; original bearer remains unchanged | Same authorized user owns both companies; separate-user denials are covered by the HTTP/PostgreSQL regressions |
| Accounting and recovery | UI account creation, exact balanced journal, reload/drilldown and original receipt recovery without resubmission; HTTP idempotency, changed-payload conflicts, receipt/claim and GL assertions | Broad finance regression gate passes; individual flows do not certify every financial operation |
| Incoming money and banking | Invoice issue, partial receipts, exact allocation, excess unapplied cash and subledger/GL tie-out; actual worker imports statement bytes and matches existing receipts through canonical commands | Live collections/provider behavior and full browser invoice/reconciliation journeys are not established by this harness |
| Settings and accessible forms | Real persistence, stale-version rejection, theme/system-theme checks; unit regressions pin draft versions and label/control/error associations | No exhaustive screen-reader or physical-device audit |
| Documents and PDF review | Real upload/list/download/checksum, offline file retention/retry, unsupported manual-draft recovery; PDF bytes → evidence → registered process worker → durable extraction → human correction → draft bill. Original media/version and review conflict verified | Native-text PDF, not OCR-model packaging/scanned-document accuracy or native file picker acceptance. Review creates a draft, not a posted bill/payment |
| Copilot and approvals | Actual HTTP/SSE tools, persisted conversation/history, retry, cancellation and provider-error recovery; Act requires human approval and posts one exact journal with canonical receipt/claim. Rejection, cancellation, duplicate approval and missing scopes denied | Scripted inference, not model quality/live AI. Act HTTP duplicate proof is sequential, not a concurrent approval/crash proof |
| Native/platform coverage | Linux Rust and Chromium only | macOS/Tauri, Windows, Safari, Expo/device, native keyboard and installer acceptance are unrun |

Worker fixtures insert only the prerequisite catalog service principal and
membership for an exact HTTP-created synthetic entity. Financial user actions,
posting results, extraction transitions and bank matches are never seeded with
SQL or advanced by direct drain/commit helpers.

## Fixes found by actual integration

- ACTIVE fresh companies now receive a canonical primary book, fiscal year and
  12 open monthly periods through idempotent provisioning, preserving history.
- Extraction-review idempotency includes corrected fields. Changed corrections
  conflict; only successful, exactly matching legacy receipts can replay.
- Newly provisioned owners receive the supported invoice-approval scope.
- Canonical catalog onboarding verifies identity before any tenant membership
  exists and records the configured verifier's issuer. Financial routes still
  require actual tenant/entity membership.
- REST/GraphQL/MCP financial contexts intersect catalog grants with verified
  token scopes. Effective command capabilities cannot restore scopes omitted
  from a token. Direct local, worker and claim-recovery entrypoints preserve
  their guards. Existing raw v2 reads use active membership and authorized
  entity/book selection; individual domains retain their additional read checks
  (the documented HC10-G contract, not a universal ledger-read scope gate).
- UI fixes cover stale preferences, associated form labels/errors, complete
  exact amounts, readable document history and authoritative journal recording
  time from the original command receipt rather than an absent journal field.

No tenant reset, production data migration, silent issuer rebinding or broad
permission backfill was used.

## Executed finance/redesign gates before the session follow-up

| Gate | Result | Evidence in cloud workspace |
| --- | --- | --- |
| Web unit | 207/207, 27 files | `/workspace/.ledgermind-studio/web-tests-auth-final.log` |
| Shared UI unit | 17/17, 5 files | `/workspace/.ledgermind-studio/ui-tests-auth-final.log` |
| API-client unit | 22/22, 4 files | `/workspace/.ledgermind-studio/api-tests-auth-final.log` |
| Default core | 244 passed, 0 failed/ignored | `/workspace/.ledgermind-studio/core-default-auth-final.log` |
| Canonical onboarding/isolation regression | 1 passed, 0 failed/ignored; real PostgreSQL and assembled API | `/workspace/.ledgermind-studio/canonical-onboarding-final.log` |
| Core and integration Clippy | Both pass with `-D warnings` | `/workspace/.ledgermind-studio/core-clippy-auth-final.log`, `core-container-clippy-fixtures-final.log` |
| Source core/worker build | Pass | `/workspace/.ledgermind-studio/core-build-auth-final.log` |
| Broad final PostgreSQL | 676 passed, 0 failed/ignored; 74 summaries; 2690 seconds; FINANCE-GATE-PASS | `/workspace/.ledgermind-studio/core-container-fixtures-final.log` |
| Real HTTP journeys | 13 pass, 0 fail/blocked | `/tmp/ledger-studio-backend-e2e-auth-final.json` |
| Real Act approval HTTP | 6 pass, 0 fail | `/tmp/ledger-studio-copilot-act-auth-final.json` |
| Production browser | 23 pass, 0 fail, 0 page exceptions | `/tmp/ledger-studio-browser-production-final-auth/report.json` |
| Canonical SSO/workspace browser | 6 pass, 0 fail, 0 page exceptions, 0 dev-token requests | `/tmp/ledger-studio-onboarding-final/report.json` |

Web/UI/icons/API-client typechecks, web/UI/icons lint, full web formatting and
production build pass on the final frontend source. Nine unchanged shared-UI
files have baseline formatting failures; they were preserved outside the task.
The dependency `dsir` emits Cargo's existing future-compatibility notice; current
strict Clippy checks pass.

The final broad command (Docker and Node available, no opt-out or credentials):

```sh
CARGO_INCREMENTAL=0 python3 scripts/run-suite-counted.py \
  --min-executed 676 --max-ignored 0 --timeout-seconds 3600 -- \
  npm run test -w @finops/core -- --locked \
  --manifest-path tests-container/Cargo.toml --no-fail-fast -- --test-threads=2
```

The source-built core SHA256 is
`654c3de66983fdae915d65730405cc0fe9908263d9265f8f133ee76c79ac6ab2`;
worker SHA256 is
`7fb42d2c4509858b7c56a520ed010d0a840603b80c6adf3f7cd890cae0f0d689`.
The production browser loaded actual `/runtime-config.json` with no injected
configuration and verified served JS equals `apps/web/dist` at SHA256
`5574adf2e227cc803a4920f14e9c2a9fe8d16f2cee74462bfdc11e98284abab5`.
The SSO fixture observed exactly one authorization, token mint, code exchange,
S256 verification and JWKS read, with zero rejected requests. Bearer values,
private keys, codes and verifier material are not retained in evidence.

## Prior failures and historical evidence

The first final-auth broad attempt stopped at 48 tests (42 pass, six fail, zero
ignored). All six cutover-rehearsal failures rejected migration operations
because test tokens omitted their explicitly granted migration scopes. The
production narrowing remains intact; fixtures must express their actual
operator/approver scopes. Those three affected fixture suites now pass 26/26
with zero ignored tests. No failed gate is labelled passed.

The earlier broad container gate passed 671 tests with zero failed/ignored in
2732 seconds. It compiled before the final canonical SSO/scope fix, so it is
baseline evidence and does not replace the final rerun. Earlier targeted DB
31/31 and 64/64 runs overlap the broad gate; they are not added to its total.

Initial HTTP/browser failures exposed the real provisioning, owner-scope and
review-digest bugs described above. Harness-only failures included ambiguous
selectors, premature restored-state assertions and missing worker setup. Failed
production attempts (22/1 and 20/3) remain failed; correctly registered fresh
production runs subsequently passed 23/23, including the final rebuilt runtime.

Maximum-value reports remain at `/tmp/ledger-studio-browser-max24/report.json`
and `/tmp/ledger-studio-browser-negative-max24/report.json` (23/23 each). These
are repeated scenarios with distinct amounts, not 46 additional unique cases.

## Publication and acceptance boundary

No merge or release is established by this record. All local cloud functional
gates pass, including the complete final PostgreSQL rerun. Keep the continuation draft
while the separately approved live-AI setup/acceptance is unresolved. No
Nyay/OpenRouter key was acquired or transferred; no live inference, paid call,
public deployment or new hosted Actions run is claimed. Skipped CI is unrun,
not passing, and required protections must not be bypassed.

The existing PR #141 branch remains an unchanged, reviewable handoff at
`dc5d302a8ecfb972a41290329a5dbf82770456d0`. The continuation is published as
draft [PR #142](https://github.com/Beyon-Digital/LedgerMind/pull/142), branch
`codex/ledger-studio-cloud`, preserving its published history. Fresh remote main
remained `553b44c95dc20979defc60c77010af32091aed4b` during the authentication
follow-up. Publication uses ordinary fast-forward pushes; no force push or
protection bypass occurred. No merge has happened.
