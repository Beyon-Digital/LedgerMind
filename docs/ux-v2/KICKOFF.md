# LedgerMind UX v2.0.1 — implementation kickoff

You are implementing the approved LedgerMind UX in `Beyon-Digital/LedgerMind`.

Your job is to turn the supplied design into the real web, Expo/native, tablet and supported desktop application. This is an implementation task—not another visual concept, static prototype, backend rewrite or architecture workshop.

Build the new experience on the canonical Finance OS architecture. Backend hard-cutover work is happening separately; coordinate with it rather than creating conflicting implementations.

## 1. Required inputs and source authority

Read these three supplied files completely before editing code:

1. `UX_HANDOFF.md` — product behavior, financial semantics, responsive rules, sequencing and acceptance boundaries.
2. `SCREEN_INDEX.md` — screen/state inventory, roles, coverage and exact Figma links.
3. `design-map.json` — versioned tokens, component masters, composition, surfaces, dependencies, states, fixtures and flows.

The supplied map records `design_version: 2.0.1`, `schema_version: 1.0.0` and historical repository baseline `829c832ec91ce6e9218abc8a5f44f5612eef3c71`. That SHA is NOT an instruction to implement against stale code.

These are the only required handoff attachments. The JSON mentions supporting validator scripts and QA files from a larger pack; do not assume those were supplied or claim to have run them. Use them if actually present. Otherwise parse the JSON and write the necessary checks in the repository's existing test infrastructure. An absent optional pack file is not a reason to invent a dependency or halt unrelated work.

Source authority:

- The handoff and versioned map define the target UX and safety semantics.
- The linked Figma components/screens define visual composition and interactions within their stated prototype limits.
- Current backend code and accepted hard-cutover contracts determine actual operation availability, permissions and financial results.
- Repository instructions govern implementation conventions. Preserve the accepted hard-cutover decisions.

Do not copy the old app's navigation because it is easier. Do not reinterpret prototype shortcuts as authorization or business logic. When sources genuinely conflict, record the discrepancy; resolve safety questions before enabling the affected action, and continue independent work.

## 2. Inspect the current application first

Fetch current remote state and inspect active implementation work. Record the exact frontend and backend SHAs used. Read root and applicable directory `AGENTS.md` files and the repository's current hard-cutover handoff.

Inspect actual entrypoints, routes, shared components, query providers, native wrappers, authentication/context selection, API-client exports, durable Copilot integration, tests and build configuration. Read the finance handlers and response types relevant to the first journeys—not just their documentation or module declarations.

Start from a clean dedicated branch/worktree. Do not overwrite another agent's changes or restack its branch without coordination.

Produce one implementation coverage record using the map's stable screen/component IDs. For each in-scope state record its Figma reference, code route/component, actual API dependencies, required role/capabilities, backend owner/blocker, tests and completion evidence. Logical dependency labels in the map are not endpoint names or proof of complete dependency coverage.

Classify each dependency as usable, in progress, unavailable or unclear. A missing backend contract blocks that integration—not tokens, layouts or independent journeys. Development fixtures are allowed only in clearly isolated test/demo surfaces, never as production fallback data.

Run the relevant baseline checks using the repository's actual scripts. Record existing failures separately from regressions introduced by this work.

## 3. Inspect the Figma implementation reference

Design file:
https://www.figma.com/design/ow2pqKhjHANUgc2VLe4C7g

Desktop prototype:
https://www.figma.com/proto/ow2pqKhjHANUgc2VLe4C7g?node-id=8-2&starting-point-node-id=8%3A2&scaling=scale-down

Phone prototype:
https://www.figma.com/proto/ow2pqKhjHANUgc2VLe4C7g?node-id=16-2&starting-point-node-id=16%3A2&scaling=scale-down

Inspect the actual component properties, variants, variable modes, auto-layout, constraints, source panels and prototype reactions through the available Figma tools. Use exact IDs from the map; do not guess them.

Start with “00 Start here,” then Foundations, Components, Patterns and templates, Desktop journeys, Mobile journeys, Adaptive surfaces, and Flow map and handoff.

Read representative masters and all states relevant to the current work package before composing it. Generated code or screenshots are references, not permission to bypass the shared component system. The supplied library is local/editable; published-library and Code Connect registration are not established by this handoff.

If Figma access fails, report the actual error and continue only work supported by the attachments. Do not claim visually verified parity without inspecting the designs. Do not redesign, detach or republish the Figma library as part of this task.

## 4. Implement the agreed experience, not another skin

Keep four primary destinations: Home, Tasks, Money, Ask.

Home prioritizes sourced cash, freshness, incoming/outgoing obligations and actionable exceptions. Tasks uses shared WorkItems with plain-language reasons and allowed next actions. Money distinguishes balances, receivables, payables, recorded receipts and payment execution. Ask is a dedicated conversational workspace with inspectable context and evidence—not a small dashboard chatbot.

Put role-appropriate expert tools behind More tools/secondary navigation. Simple/Expert changes information density, not authority. Screen roles in the fixtures are scenario personas, not an exhaustive access-control policy; authorization comes from the actual backend.

Users should not need accounting terminology to complete common tasks. Keep the next action obvious and explain consequences before committing. Do not promise that users can never make a mistake; prevent invalid operations and preserve recovery paths.

The inventory contains 69 desktop frames, 69 phone frames and 34 adaptive examples. These are states, not 172 independent routes or duplicated implementations. Use shared route/stateful feature components. Theme entrypoints are not separate production applications.

Advanced entries marked `representative-workbench-not-complete-module-crud` establish workbench patterns, not complete creation/edit/import/configuration flows. Implement their supported represented behavior, identify missing full-flow designs, and do not claim an entire module finished from one summary screen.

## 5. Build shared foundations before screens

Inspect and reuse the existing packages identified by the map, including `packages/design-tokens`, `packages/icons`, `packages/ui`, `packages/ui-native` and `packages/api-client`. Verify their current paths and exports. Reuse anchors are not guaranteed implementation symbols.

Preserve this hierarchy:

Tokens → atoms → molecules → organisms → responsive templates → feature screens.

Update the shared token source and its consumers together. In v2.0.1, Light `action/default` aliases violet/600, `action/pressed` aliases violet/700, and `border/strong` aliases neutral/500 in both modes. Use the complete semantic map rather than independently approximating colors.

Retain Inter body 16/24, 48px primary controls, the specified spacing/radius scales, and semantic Light/Dark modes. Reserve JetBrains Mono for technical identifiers. Do not patch colors, radii or typography in feature screens to compensate for an incorrect shared primitive.

Implement the mapped interaction states: loading, disabled, focus, pressed, validation errors, statuses and appropriate pointer hover. Share evidence rows, amount presentation, task rows, action-review panels, outcomes and agent activity patterns. Introduce domain-specific components only for genuinely different interactions.

Validate foundations in both themes, long text and small widths before composing the app. Avoid a new component library/framework or app-local clones of shared components. Preserve separate web/native renderers where required while sharing semantics, tokens and contracts.

## 6. Sequence work with explicit dependency gates

Use one integration owner for shared contracts, tokens, navigation, authentication/scope, dependency versions and lockfiles. As a default execution arrangement, allow up to three feature workers after the shared gates pass. Workers own disjoint feature paths and tests; changes to shared contracts go through the integration owner.

| Phase | Work and exit gate | Parallelism |
|---|---|---|
| 0 — Baseline | Verify current code, inventory, contracts and backend ownership; record the implementation plan. | Read-only discovery and baseline checks may run independently. No speculative feature writes. |
| 1 — Foundations | Shared tokens, web/native atoms and component states pass theme/small-width checks. | Web/native adapters can run separately after the common property/token contract is locked. |
| 2 — Shell and state | Four destinations, secondary navigation, scoped context, task/evidence patterns and typed recovery states work. | Independent harness/accessibility work may proceed; navigation/auth remains single-owner. |
| 3 — Everyday journeys | Invoice/receipt, bill/document/expense and read-only Ask work against accepted contracts. | Three independent lanes after Phases 1–2. Each owns both web/native parity for its feature. |
| 4 — Dependent actions | Reconciliation, payment preparation/approval/release and Act proposals use real preview/receipt contracts. | Reconciliation waits for allocation/matching readiness; payments wait for execution/approval readiness; Act waits for the shared action-review contract and durable runtime. |
| 5 — Expert surfaces | Implement represented close, reports, audit and other workbenches at verified backend maturity. | Disjoint accepted modules may proceed; unresolved full-flow designs remain explicit gaps. |
| 6 — Acceptance and retirement | Client journeys, negative paths, visual/native checks and changed builds pass; replace obsolete UI callers safely. | Independent QA is useful; final integration and cleanup remain single-owner. |

Do not start every module at once. Do not stop after Phase 2 and call the redesign complete. Continue through unblocked gates; preserve the distinction between implemented, integrated and verified.

Do not modify backend migrations, posting authority, policy or provider activation to get a screen working. Send the backend owner a concrete gap: affected screen, required contract, observed code, expected behavior and regression case. Necessary shared-client contract changes require coordination, not an independent shadow API.

## 7. Keep the financial meaning exact

Invoices and receipts:
Reuse verified customer/default data but show tax and total before issuance. Issuing and queueing delivery neither collects cash nor proves email delivery. In the test fixture, ₹94,400 less the recorded ₹40,000 receipt leaves ₹54,400. Production balances must come from authoritative allocation results—not optimistic subtraction. Matching NST-040 to REC-040 must not create another receipt.

Bills and documents:
Expose extraction uncertainty and duplicate candidates before posting. Changing a reviewed source invalidates its preview even when the amount is unchanged. “Leave for later” does not mean rejected. Approving PPS-208 does not send ₹18,450.

Payments:
Keep recording, preparation, independent approval, release, provider acceptance and settlement distinct. The prototype's role handoff must become genuinely separate authorized sessions in integration tests, not a client-side role toggle. Unknown outcomes recover the original PAY-208 execution/receipt; never create a fresh transfer because the response disappeared.

Periods:
A blocked month cannot proceed directly to close confirmation. The all-clear prototype is an independent test fixture, not a production route bypass. Obtain a current authorized close preview. Preserve drafts and source history for corrections.

Use exact monetary strings/Decimal through the shared boundary. Do not compute tax, allocation balances, FX treatments or posting rules in screen code. Backend permissions, policy and financial state remain authoritative; clients may manage presentation, drafts and request lifecycles, not a second financial engine.

## 8. Wire the real shared data layer

Preserve the approved shared REST/API-client/query architecture. Do not introduce Relay, another query cache, per-screen fetch clients or legacy financial fallback endpoints.

Map each logical requirement to current exported contracts. Keep query identity scoped by the required authenticated principal, tenant/entity, book and relevant filters. On scope/auth changes, cancel old requests and SSE subscriptions; prevent old responses from updating the new workspace. Preserve a draft under its original scope, never carry it into another entity.

Carry expected versions, preview identity, bound approval, stable idempotency identity and command receipt references through consequential actions. Disable duplicate submission while in flight, but do not mistake a disabled button for server-side deduplication. Recover timed-out operations by their existing identity.

Invalidate/update affected queries from authoritative results. Use existing bounded pagination for large lists. Avoid loading every ledger/document page or globally refreshing every module after each mutation.

Distinguish loading, genuine empty data, stale data, validation, unauthenticated/forbidden, conflict, unavailable capability, offline and unknown execution. A failed request must not become an empty list or ₹0 balance.

Fictional contacts, sample codes, tax values and canned results belong in isolated fixtures. The real Home must reflect subsequent receipts/payments; do not reproduce the Figma fixture reset behavior in production.

## 9. Make Ask genuinely operational

Use the existing durable conversation/run architecture and actual capability registry. Do not keep the old one-shot chat integration behind new visuals.

Render real operational events: reads, tools, evidence, proposals, approvals, pending work, verified outcomes and cancellation disposition. Ask/Analyze are read-only; Act requires the canonical review and approval process. Do not advertise tools or models merely because they appear in mock content.

Replay ordered SSE events from the last delivered sequence, deduplicate reconnects, stop obsolete subscriptions and reconcile with durable state. Do not use the prototype's 1.8-second timeout as production progress or force success after a delay. Cancellation during an effect must display the server's actual disposition, not claim no change when that is unproven.

Keep source evidence distinct from private AI preferences. The inspect/forget flow changes scoped memory only; it must not delete financial records. Reuse existing memory/grounding infrastructure rather than creating a parallel store.

## 10. Implement adaptive behavior, not fixed pictures

Use the map's compact/medium/wide breakpoints and the handoff's reference dimensions. Test desktop 1440×960, phone 390×852, Android 412×892, mobile web 390×900, tablet portrait 1024×1366, landscape 1194×834 and supported desktop 1280×832, plus widths around layout transitions.

Use the desktop sidebar, tablet rail and phone bottom navigation as specified. Decision screens use contextual back navigation and a sticky primary action. Include actual safe-area and keyboard insets; keep the final field, error and source link reachable above the footer. Preserve wrapping, intrinsic heights, focus return, scroll restoration and system-back behavior.

The native target is Expo SDK 57. Before changing native UI/navigation, inspect installed versions and the exact SDK-specific official documentation. Reuse the existing native wrappers and approved primitives. Do not invent APIs from memory, silently substitute another SDK, or move the app to a different framework. Report any target/documentation mismatch.

System status bars, browser chrome and desktop window controls in Figma are presentation context, not app-painted replicas. Use the existing supported desktop container; do not add a new desktop technology because a frame shows window chrome.

Adaptive prototype links opening another Figma flow are review aids. Production navigation must remain in the application and adapt the same journey on that device. Never ship a button that opens the Figma prototype as its feature implementation.

## 11. Prove journeys, errors and parity

Turn all 14 `flows` entries and their surface-specific paths into an acceptance checklist: invoice, bill, document, agent, rejection, payment recovery, onboarding, workspace switching, close-all-clear, close-blocked, memory, expense, offline and period correction.

For integrated acceptance use the real application, mounted backend and appropriate database/test environment. Deterministic AI/provider adapters are acceptable and must be labeled. Do not run live transfers. Component fixtures alone cannot establish integration completion.

Explicitly verify:

- Partial receipt arithmetic and no duplicate receipt after reconciliation/retry.
- No payment from bill approval; independent authorization and settlement confirmation.
- Stale/expired previews, role denial and locked-period blocking without lost drafts.
- Unknown-outcome recovery without a new effect; interrupted/reconnected AI runs without duplicate actions.
- No cross-entity/book leakage from requests, drafts, evidence, cache or SSE.
- Genuine empty/error/loading/unavailable states and functioning forms, source links and back navigation.
- Shared components and both themes at reference and intermediate widths.
- Keyboard navigation, focus/error association, screen-reader labels, dynamic text, zoom, reduced motion and native keyboard/safe-area behavior.

Capture deterministic screenshots of implemented journeys and compare them with the mapped Figma states. Verify actual behavior as well as pixels. Run repository type/lint/unit/integration/build checks relevant to the changed clients; discover the commands rather than guessing them. Use finite timeouts and report skipped/unavailable device tests honestly.

The handoff's prototype graph and selected contrast checks are design evidence—not proof that the new code passes accessibility, runtime or usability tests.

## 12. Cleanup, delivery and stop conditions

Retire replaced frontend routes/components/callers only after replacements and useful tests are ported, with the backend cutover owner aware. Leave one supported financial UI path; do not add hidden old/new switches or resurrect legacy writers. Do not delete financial events, audit records, applied migrations or unrelated working infrastructure.

Keep one versioned design map and one implementation coverage ledger; preserve stable IDs. Record real source mappings and tests, not fabricated Code Connect registration or “done” flags based on screenshots.

Deliver code changes through the existing repository PR workflow. Report exact SHAs, files changed, completed state/flow IDs by surface, backend blockers, intentionally unexpanded expert scope, screenshot evidence, test commands/results and the remaining acceptance gates.

Do not auto-merge, deploy, activate live payments, mutate production data, publish libraries globally or change backend migration decisions. Ask only for decisions that the three files and actual code cannot resolve. Pause the affected unsafe action, not the whole project.

Start now with the input/current-code review and a brief dependency-aware plan. Then implement the foundations and proceed through the accepted gates without requesting approval for every routine component. Finish only when the implemented experience is demonstrably integrated—or report precisely what remains blocked and why.