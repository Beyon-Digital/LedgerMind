# LedgerMind UX and design implementation handoff

## 1. Product direction

Build an accounting operating system whose everyday interface asks for intent and decisions rather than accounting terminology. The four persistent destinations are Home, Tasks, Money and Ask. The backend owns authorization, books, amounts, periods, posting, idempotency and evidence. A friendly interface must not weaken those controls.

“Simple” means the common path needs little prior knowledge, not that the user cannot ever make a mistake. The product should prevent invalid operations, disclose consequences and preserve recoverable drafts. It must also admit uncertainty: a stale bank feed is not current cash, an unknown payment is not a failure, and an AI guess is not a source fact.

LedgerMind and India/INR are provisional name/sample defaults, not restrictions on the underlying organization/currency model. All named companies, contacts, people, emails, documents and balances in the prototype are fictional.

## 2. Information architecture

### Home

Answer three questions: what money is visible, what needs a decision, and what can I do next? A bank balance carries freshness. Expected incoming/outgoing amounts are distinguished from available cash. The attention list links directly to a decision rather than making the user choose a module first.

Desktop can show attention and upcoming money side by side. Phone starts with one prominent cash summary, compact incoming/outgoing amounts, quick actions and tasks. Do not replicate a dense analytics dashboard at phone scale.

### Tasks

Use the universal WorkItem concept. Each item has a plain-language title, relevant source/entity, due date, amount when applicable, why it matters, status and an allowed next action. Bill approval, bank matching, expense review and period blockers can use the same task list while retaining different domain-specific detail panels.

A task becoming complete must reflect a verified command result, not a click. The active role filters actions. Not showing an action is good UX but not authorization; the server must also enforce it.

### Money

Separate cash, money customers owe, and money owed to suppliers. Entry actions distinguish “record money already received” from “prepare a payment.” A report, a bank balance, a receivable and a forecast are different concepts with source/freshness labels.

### Ask

Use a dedicated conversational workspace, not a narrow dashboard widget. Keep the composer obvious, source context inspectable and operational activity visible. Desktop can show source/activity context beside the conversation. Phone stacks the core exchange and puts settings/history behind secondary navigation.

Ask and Analyze are read-only. Act can prepare a reviewable proposal. Do not expose an unavailable tool, fake a model selector, show fabricated progress, or turn an action suggestion into immediate financial execution.

### Expert tools

More tools exposes accounting, close, reports, procurement, expenses, inventory, projects, assets, tax, treasury, group reporting, automations and audit. These are role-appropriate destinations, not 15 new mandatory primary menu entries. Interface depth and authority remain separate. Choosing Expert does not grant posting rights.

The advanced workbenches in this delivery demonstrate the shared template, metrics, source rows and next steps. Their full creation/edit/import/configuration lifecycles need further domain-specific work before being claimed complete.

## 3. Key journeys and financial truth

### Invoice → receipt → bank match

Ask who, what, how much and when. Reuse verified party/country defaults but show resulting tax and total in a review. The sample invoice is ₹80,000 before illustrative configured tax, ₹14,400 tax and ₹94,400 total.

“Issue and send” means issue the receivable and queue document delivery. It does not mean collect cash or guarantee email delivery. The issued view identifies delivery as queued. Recording an existing ₹40,000 receipt leaves ₹54,400 outstanding. Matching bank reference NST-040 to receipt REC-040 creates the reconciliation link, not another receipt or another payment.

The prototype has an explicit part-paid invoice frame. In implementation the remaining balance must always come from authoritative allocation data; do not derive it from optimistic client subtraction. The fixed Figma Home snapshot does not mutate after every scenario.

### Supplier source → duplicate review → bill approval

Capture a source, identify uncertain fields and detect likely duplicates before posting. The sample PPS-208 from Paperplane Studio is ₹18,450. A new upload with the same supplier/reference/amount is compared with the existing bill rather than silently creating a duplicate.

Bill approval records that this bill is approved. It does not send money. A source revision changing while the user reviews invalidates the old preview even when the amount has not changed. “Leave for later” abandons the current review without falsely claiming rejection or an executed correction.

### Payment preparation → independent approval → release → settlement

Maya prepares the sample request. Priya reviews the same amount, destination, entity and bill as an independent approver. Release is a separate action. The prototype role change is explicit and illustrative; actual separation of duties is enforced server-side.

After provider acceptance, say submitted/sent, not paid. Only confirmed settlement permits a settled result. The unknown-outcome view checks the original PAY-208 receipt/execution rather than creating a second transfer. There is deliberately no “Send again” action.

Live transfers remain disabled until the provider, policy and activation process actually supports them. The normal unavailable state should still permit preparation or recording already completed payments where authorized. An unavailable capability is not a failed transfer.

### AI: intent → safe reads → evidence → proposal → result

The user can ask what needs attention. The assistant reads allowed task/bill/bank sources, presents the resulting three decisions and links the evidence. The single automatically advancing prototype state is a staged read-only check.

An Act request shows the exact proposed bill approval, its source and consequences. Approve, reject and cancel are distinct. Only a confirmed authoritative result permits the success view. Model narration must not replace the execution receipt. On real interruption/reconnect, replay durable ordered events and show the actual run/effect state.

Private AI preferences have their own inspect/forget flow. Removing a preference does not delete source documents or change posted transactions. Business evidence is not private model memory; both need provenance, scope, retention and permissions appropriate to their purpose.

### Closing and corrections

The regular close screen shows three actual sample blockers. Its next action resolves a blocker; it cannot simply jump to a close confirmation. The separately named all-clear prototype fixture starts after all checks pass, then requires a fresh close preview before locking October.

Locked-period changes use a reviewed correction/reopen path according to policy. Posted history is not silently rewritten. The sample negative path preserves a draft and routes the user to an accountant/open-period draft rather than suggesting a bypass.

## 4. Atomic system and composition

The hierarchy is tokens → icon/control atoms → field/row/status/evidence molecules → navigation/review/document/agent organisms → responsive templates → screens.

Use the actual master/set node IDs in design-map.json. They are not screenshots or loose inline mockups. The new file includes editable SVG icon masters, 24 button style/state variants, input and checkbox states, named role/status patterns, semantic Light/Dark bindings and layout templates.

Reuse existing shared packages instead of making independent app-level copies. Text/icon properties support content changes without detaching the component. Any unavoidable domain-specific component must represent a genuine interaction difference, not a color or spacing preference.

The existing brand primitives remain. Version 2.0.1 introduces stronger action-fill semantics: light primary actions use violet/600 rather than violet/500; pressed actions use violet/700. Input strong borders use neutral/500 in both modes. This preserves brand color for accents while improving the selected text/control contrast pairs. Update the token source and regenerate consumers; do not patch colors in individual screens.

Body typography is Inter 16/24, primary controls 48px high. Compact secondary/helper text is smaller; expert density must not make touch actions too small. Money values use tabular-friendly presentation where the implementation supports it and exact decimal/string transport. JetBrains Mono is reserved for technical/source identifiers, not primary prose.

Light and Dark use semantic aliases, not per-screen duplicated styling. Home and Ask have explicit dark entrypoints. Other frames can adopt the same mode; the fixed prototype does not persist a global theme through every navigation.

## 5. Responsive and native rules

| Surface          | Reference | Behavior                                                                                                          |
| ---------------- | --------- | ----------------------------------------------------------------------------------------------------------------- |
| Desktop web      | 1440×960  | 232px sidebar, scoped context header, bounded scroll body, split review/source when legible                       |
| Phone native     | 390×852   | Platform status/safe area, clear workspace context, single-column content, bottom navigation on workspace screens |
| Android          | 412×892   | Same semantics with Android status treatment; system back and insets handled by native implementation             |
| Mobile web       | 390×900   | Browser chrome example; no assumptions that the browser viewport equals the native safe area                      |
| Tablet portrait  | 1024×1366 | 88px rail; readable two-pane review where space permits                                                           |
| Tablet landscape | 1194×834  | Same rail and proportional split; vertical body scrolling                                                         |
| Native desktop   | 1280×832  | Shared app body under minimal window chrome; keyboard/window behavior belongs to implementation                   |

On focus/decision screens, phone navigation gives way to a back action and a sticky bottom primary decision button. Evidence/form content scrolls above it. Footer sizing must include safe-area insets and keyboard avoidance. Do not pin content under a button or scale desktop text down to fit.

Reset inherited flex-grow when changing row layouts into columns. Retain intrinsic text height and wrapping. Source documents can collapse behind a source link on phone; the evidence destination retains the source representation. Scroll state, focus restoration and contextual return should be implemented deliberately rather than inferred from fixed Figma frames.

Adaptive examples demonstrate these rules, but are not copies of all 69 scenarios. Outside their local set, prototype links explicitly open the complete phone/desktop journey. Use the two primary prototypes for end-to-end evaluations.

## 6. Required application contracts

These are logical requirements, not a claim that every endpoint exists today:

- Context: authenticated principal, entity, book, currency, role and data freshness.
- Work item: source references, due/priority, assignment, reason, allowed next actions and completion evidence.
- Action preview: exact version/hash, consequences, amount/currency, affected entity/book, required approval, stale/expired/blocked reason.
- Execution: stable identity, status, result receipt, audit/evidence references and known-versus-unknown outcome.
- Evidence: authorized source node, original revision, transformation/extraction provenance, related accounting/result references.
- Agent: capability-filtered tools, role-constrained modes, structured events, resumable sequence, cancellation disposition, explicit approval proposal.
- Recovery: validation/conflict/forbidden/unavailable/offline/provider-unknown are distinct typed states.

Do not place a second domain state machine in web or native clients. Revalidate every preview after source changes. Keep exact money as strings/Decimal, not floating-point arithmetic in UI calculations. Never cache data under a key that omits required user/entity/book scope.

The backend hard-cutover work may change paths and contract availability after the reviewed SHA. Inspect current implementations before wiring; do not revive old writers or legacy fallback APIs to make a screen appear functional.

## 7. Accessibility and interaction quality

The local snapshot validator checks 20 selected light/dark text and boundary contrast pairs. That is not a blanket accessibility certification. Color is paired with readable state text/icons. Error explanations should be associated with fields, exposed to assistive technology and focus the first actionable issue.

Implementation must test keyboard-only navigation, focus order and return, visible focus, screen-reader labels, dynamic text size, zoom, reduced motion, safe-area/keyboard interaction and native back behavior. All meaningful statuses require non-color wording. Do not announce every streamed token; group operational updates appropriately.

Use 150ms control feedback and roughly 220ms navigation as design guidance. Reduced-motion settings should produce instant/nonessential transitions. The prototype’s 1.8-second AI progression is a fixture, not a production delay or performance promise.

## 8. Implementation sequencing and boundaries

1. Reconcile current repository capabilities with the design manifest. Lock names, primary navigation, role semantics and backend contract mappings before route work.
2. Update shared semantic tokens and shared web/native atoms. Validate both themes and small widths before composing screens.
3. Implement the application shells, task/evidence patterns, typed state rendering and scoped navigation. Do not create a second query cache or switch to Relay for this design.
4. Implement invoice/receipt and bill/document journeys against real command previews/results; these can run in parallel after shared contracts and primitives are accepted.
5. Implement bank reconciliation and payment journeys only after allocation/execution contracts are stable. Enable live release only when backend/provider policy supports it.
6. Implement dedicated Ask using the durable runtime. Connect actual available capabilities and sources; do not retain a decorative agent surface calling the old chat endpoint.
7. Add controller/expert workflows based on verified backend maturity. Expand individual advanced modules beyond the representative workbench only with an explicit full-flow design and acceptance plan.
8. Validate parity, regression states and end-to-end client journeys on web and native. Report missing capabilities as blockers; never fill them with fabricated data in production.

Shared token packages, contract exports, navigation primitives, auth scope, lockfiles and common component changes need a single integration owner. After those contracts are locked, workers can independently implement incoming-money, outgoing-money/document and read-only AI surfaces. Payment execution and reconciliation work must wait for the corresponding contract gate rather than guessing against mocks.

This delivery is design-only. It does not authorize deployment, changing financial data, installing a new framework, publishing a library globally or modifying backend migration decisions.

## 9. Definition of done for the next implementation

A screenshot match is insufficient. Verify each common path through real application code, including partial receipts, no duplicate reconciliation, independent payment approval, unknown outcomes, role denial, stale preview, locked period, offline draft and workspace switching. Server receipts and source evidence must substantiate what the UI says.

Keep a single versioned design map. Update Figma node IDs and source reuse mappings when components change. A missing screen does not justify an unreviewed inline variant. Treat successful local manifest checks, prototype graph checks, browser/native integration tests and human usability outcomes as separate evidence categories.

## 10. Implemented paper studio and auth extension — 20 October 2026

The Figma 2.0.1 snapshot above remains historical design evidence. The current
code adds a shared, token-based paper/ledger illustration family in
`@finops/icons`, rendered by `Illustration` in both UI kits. Names are
`documents`, `banking`, `welcome`, `tasks`, `ask`, `success`, and `security`;
`width` defaults to 160px. `label` is optional: artwork next to equivalent text
stays decorative. `EmptyState` accepts `illustration` with the same names.
All icon public names remain stable; the new 24px drawings retain stroke inset
and correct connected geometry at small sizes. These source-authored additions
have no new Figma node IDs and must not be represented as Figma imports.

Home, Tasks, Money, and Ask now use artwork in their empty states, concrete next
actions, task retry affordances, and initial-load placeholders. They retain the
existing REST client, tenant query keys, exact amount rendering, primary
navigation, and financial approval boundary. Graphics remain quiet around live
records, use semantic theme aliases, and contain no fictional balances.
Artwork itself does not animate. Reduced motion disables shared loading and
overlay animations without hiding loading status.

Authentication shares a bounded brand/artwork/layout on web and corresponding
scroll/keyboard-aware native composition. SSO remains the configured production
method. The optional development email-code seam is probe-gated and truthfully
labelled as sending no email. Provider cancellation and expiry, local runtime
connection failure, and onboarding progress interruption each include a real
recovery action. Callback exchange is deduplicated across StrictMode remounts;
return locations are validated application paths. Setup retry resumes the
existing operation rather than creating another workspace. See `docs/ui-spec.md`
for the artwork, accessibility, auth-state, and responsive contracts.

This extension records implementation, not a claim of a new Figma review,
production deployment, native device validation, or completed finance cutover.
Browser and package verification results belong in the implementation handoff.
