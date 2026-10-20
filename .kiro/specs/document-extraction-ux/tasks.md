# Implementation tasks

- [x] Reproduce the supplied document extraction 404 and record the failing surface.
- [x] Implement durable extraction, PDF/OCR processing, availability errors and source-backed suggestions.
- [x] Implement shared clients and bill/statement/general-document review across web/native.
- [x] Implement shared illustrations, icon refinements and accessible feedback states.
- [x] Repair callback/session recovery and configured-method auth UX.
- [ ] Verify targeted tests, real database/worker behavior, rendered layouts and packaged-build contracts.
- [x] Rebase/integrate PR #138 and resolve overlapping changes with independent checks.

## Progress log

### 2026-10-20

- Reproduced `Could not load live data (404).` by invoking extraction on the owner-supplied browser document. Metadata loads successfully and identifies a BANK_STATEMENT; the previous screen incorrectly rendered a supplier-bill form.
- Source audit found the media extraction route absent without the `ocr` feature, PDFs explicitly rejected and raw-text-only manual extraction. Runtime build identity of the protected development adapter is not inferred from repository state.
- Implemented version/checksum-pinned canonical extraction jobs, text-first PDF processing, optional scan OCR, explicit capability errors and opt-in source-backed AI suggestions. Parsing runs in a disposable child process with bounded input/output, concurrency and wall time; this is not an OS memory sandbox.
- Implemented separate bill/receipt, statement and general-document review on web/native, exact string amounts, editable suggestions, source access, scoped draft persistence and recoverable bill/import receipts. Bank statements use the existing canonical banking importer after explicit review.
- Added shared vector illustrations and refined icons, violet interaction roles, light/dark presentation and reduced-motion feedback. Auth now recovers callback/local/provisioning errors and presents configured methods truthfully.
- API-client tests pass (16); mobile tests pass (51 across seven suites), mobile/native/API typechecks pass, and Android production export succeeds (2,059 modules). The integrated web suite passed 174 tests before the final bill-retry regression; its latest rerun, Rust/real-database checks and native packaging remain in progress.
- Rendered actual-component fixtures cover auth, onboarding, bills and statements at desktop/phone widths in light/dark, including collapsed source preview, retry and layout overflow. Fixture renders do not establish live-provider or installed-runtime behavior.
- Integrated PR #138 locally and pushed native PostgreSQL-path and Apple-signing fixes back to its source branch. Its macOS ARM bundle passes; remaining native/DB jobs and the merge are pending.
- Independent review corrected complete confirmed-field persistence, upload payload pinning, exact-version source lookup, destination locking during imports and accepted/prepared receipt ordering against delayed autosaves. Canonical version rows, rather than caller-authored extraction references, select the source file.
- Clean-install CI at `9db217f` passes web 175, API client 16 and shared UI 13 tests, plus web lint/types and shared package types. Final source-binding/retry regressions and backend/native acceptance remain in progress; no production deployment is claimed.
- PR #138 merged normally into main as `4e2a824b11eb94a3ad7d09c5366b7c8628aa2f87` after a fresh no-op rebase and exact-head checks: core 211 tests/11 suites, PostgreSQL 666 tests/72 suites, zero failures/ignored, and all four native runtime/installer targets. Draft #139 now targets main.
- Final Android production export succeeds with 2,060 modules, 27 assets and a 5.1MB Hermes bundle. Focused document/statement/upload regressions pass 17 cases; native queue/share regressions pass seven cases. The final source-display regression and latest-head backend/native CI are still required before acceptance.
- Final frontend checks pass: 19 focused web document/statement/upload cases, 58 mobile tests/9 suites, 22 API-client tests, native/web types and changed-file lint. Production web build succeeds. Complete review bodies now reset synchronously by tenant/evidence; source text, quotes and statement metadata follow the selected immutable extraction run.
- OCR-enabled CI at `a5dafee` passes all parser, scan, generic-MIME, subprocess, provenance and exact-money unit tests. One cold-router test fixture lacked required runtime configuration; its fixture is corrected and configured real-database auth assertions remain strict. Final counted-suite acceptance is pending.
- Final `17a2eab` PR core CI passes 236 tests across 11 suites with zero failures/ignored, all-target Clippy, formatting, and no-OCR parser (4) plus mounted-route/auth (1) checks. Clean-install contracts pass web 180/20 files, API client 22/4, UI 13/4, desktop packaging 18, counted-gate 9, sidecar paths 6 and data-directory 5. Linux and macOS ARM installers pass runtime extraction/persistence smoke checks; real-PostgreSQL and remaining native targets are still running.
- Final review found and repaired profile-derived currency changing a lost-response bill retry. Web/native confirmation now persists the currency before mutation and waits when no explicit/extracted/profile currency exists. The focused bill suite passes 13 cases and mobile remains 58/9 suites, with both typechecks and changed-file lint passing.
- Windows native staging compiled successfully but its smoke bootstrap exceeded the embedded PostgreSQL crate's five-second command timeout before HTTP started. A bounded 60-second override is confined to the `local` feature module; the hosted `core`/`core-worker` build is unchanged. Fresh Windows runtime proof remains required.
- Traced the live development adapter to a Docker-hosted API missing a worker. Validated scoped database dumps and original media/checksum snapshots; prepared a document-only worker for one entity, retained-container recovery and a private reproducible lifecycle descriptor. Runtime activation and original-document extraction verification remain pending acceptance.
