# LedgerMind UI specification

> **Visual language superseded (18 November 2026).** The shared design
> specification (`/Users/jai/.agents/DESIGN.md`) now governs colour, type,
> components, elevation and empty states, as decided in
> [ADR-0012](finance-os/adr/0012-shared-design-system-migration.md). Where this
> document and that specification disagree on appearance, the specification
> wins.
>
> **Shell, navigation and Copilot sections retired (20 November 2026).** The
> adaptive shell, the navigation and task surfaces, the Copilot interaction and
> the mobile navigation and Copilot bullets are replaced by the AI-first surface
> spec at [`.kiro/specs/ai-first-surface/`](../.kiro/specs/ai-first-surface/)
> (requirements 1 to 9 and owner decisions 6 and 7 in its `design.md`), which is
> built and verified for Home, Tasks, Copilot, AI settings and AI activity on
> web and native. Each retired section below keeps only a pointer. The remaining
> sections (exact money, foreign-key selection, accessibility, onboarding and
> the recovery states) stay in force.

LedgerMind is a calm, exact accounting workspace for small businesses. The
web app is a Vite React SPA backed by the Rust core. The interface hides ledger
complexity behind task language: money in, money out, banking, stock, reports,
documents, and a human-approved Copilot.

## Current web design · Ledger studio (25 October 2026)

The web product revision is documented in
[`ui-redesign/ledger-studio.md`](ui-redesign/ledger-studio.md). It supersedes the
older web palette and shell descriptions below: cool pearl backgrounds, iris
primary actions, Avenir Next/Inter/system typography, a persistent financial
sidebar at tablet/desktop widths, and a compact four-item bottom bar. Native
platform token contracts remain compatible. Exact money, canonical finance
routes, tenant isolation, human approval and accessible recovery states remain
requirements for every visual revision.

## Visual language

- Typography is Inter for interface copy and financial figures, with tabular
  numerals for money and dates. JetBrains Mono is reserved for technical IDs
  and source references. Monetary strings always retain four decimal places
  and never pass through a browser float.
- The light palette uses `#f7f9fc`, white surfaces, `#1a1f36` ink, `#697386`
  muted text, `#e3e8ee` borders, and `#635bff` for one primary action. Dark
  mode inverts the same roles rather than introducing a second visual system.
- Semantic green, amber, and red are reserved for status, attention, and
  destructive outcomes. Containers use 1px borders and small radii; shadows
  are reserved for overlays and the Copilot surface.
- Pages answer one question. A heading states the job, a short description
  supplies context, and the primary action is visible without scrolling.

## Shell, navigation and task surfaces (retired)

Replaced by the AI-first surface spec. Where to read what the old text said:

- **Docked Copilot, full page below, the header Copilot control, the add menu**:
  requirements 7.1 to 7.9. At 1280px and wider Copilot is a docked, resizable
  panel that stays open across navigation. Below 1280px, including 768 to 1279,
  it is the full page at `/app/ask`. The old overlay at 768 to 1199px no longer
  exists (owner decision 7). Copilot is "present on every screen" as a labelled
  secondary control, not a second filled primary button (owner decision 6).
- **Primary navigation**: Home, Copilot, Tasks, Money and Tax & rules on web
  (`apps/web/src/app/nav.ts`); Home, Tasks, Money and Ask tabs plus a drawer for
  secondary entries on native, with the unseen Needs-you count as a number on
  Tasks (requirements 8 and 9). Home is three lists: Needs you, Done for you and
  Coming up (requirements 1, 2 and 4). Tasks is the full Needs you, and its page
  heading is "Needs you".
- **Notifications**: a bell with the count of Needs-you items that arrived since
  the person last looked, in-app only (requirement 8).
- **Every list and panel states** loading, empty, error and permission, and is
  usable by keyboard with visible focus (requirement 10.2). Status is always a
  word as well as a colour or icon (10.3).

What the old sections said that is not about Copilot or navigation still holds:
the theme bootstrap runs in `index.html` before React paints, light, dark and
system choices persist in local storage, and every dialog closes with Escape,
returns focus to its trigger and exposes a labelled `role="dialog"`. Dense
desktop tables become stacked mobile records showing the entity, status, date
and exact amount without horizontal scrolling. Full-page editors are for
invoices, bills, stock receipts and journal entries; dialogs and drawers are for
bounded choices. Global search is `Cmd+K` or `Ctrl+K` and can hand a question to
Copilot.

## Foreign-key selection

`EntityPicker` is the common surface for customers, vendors, items, accounts,
and documents. It provides a focused search field, recent/current selection,
authorized active results, inactive labels, debounced remote loading, cursor
pagination without duplicate IDs, clear empty/error states, and optional
quick-create. Mobile uses a bottom drawer; larger screens use a dialog.

## Copilot interaction (retired)

Replaced by the AI-first surface spec and ADR-0011. The "advisory by default,
nothing mutates until a person approves" wording is no longer accurate: a
workspace's autonomy preset decides what Copilot may do on its own, and every AI
write is judged by the workspace policy and recorded before anything is
forwarded (ADR-0011, `AGENTS.md`).

- **Modes**: Ask and Analyze only read. Act stages a proposal. What may run
  without a person is set under Autonomy, not by the mode.
- **Autonomy**: AI settings shows it in words and changes it by preset ("Review
  everything", "Routine on its own" with a cap) behind a confirmation, by a
  person only (requirement 5). Custom policy sets are shown read-only.
- **Proposals** are readable changes: headline, before and after, accounts
  touched, tax effect and the rule that allowed or held them, never raw JSON
  (requirement 3). Text a model wrote is quoted and labelled as written by
  Copilot.
- **Record context**: a record screen opens Copilot with a removable chip naming
  the record, and the server validates it (requirement 7.3 to 7.6).
- **Done for you, Undo and Needs you**: what the policy let through can be
  undone, corrected or marked "Looks right" by a person; a held AI approval can
  only be rejected, or handed back to Copilot with "Ask Copilot to do it"
  (requirements 1 and 2).
- **AI activity**: every governed AI write attempt, refusal and ungated tool
  call, filterable and paged (requirement 6).

The backend remains responsible for streaming, audit-before-dispatch, scope
checks and routing ledger effects through the command gate.

## Accessibility and motion

Controls have visible focus, text labels or accessible names, minimum touch
targets, and keyboard operation. Status colors are paired with text. Reduced
motion disables transitions. Live updates use non-interrupting status regions;
the Copilot composer and selection surfaces remain usable with a mobile
keyboard and safe-area insets.

## Marketing and onboarding

Public routes render without authenticated providers. The CTA stores its return
path through PKCE, returns through `/auth/callback`, and continues to a
resumable onboarding form for workspace name, country, base currency, and
service/retail defaults. The authenticated shell is not shown until runtime
configuration has loaded.

## Mobile application (apps/mobile, Expo SDK 57)

The mobile app renders the same design system through `packages/ui-native`
(NativeWind-free primitives driven by `@finops/design-tokens`):

- **Topbar** — workspace context, page name, and a labelled drawer action.
- **Navigation** — retired here; see the AI-first surface spec (requirement 9).
  Four bottom tabs (Home / Tasks / Money / Ask) with the unseen Needs-you count
  on Tasks; the left drawer holds tools, workspace, settings, AI settings, AI
  activity and expert views. Focus/decision screens use back navigation instead
  of workspace tabs.
- **Metric grid** — two-column `MetricCard` grid; values are exact
  Monetary_Strings, never JS floats.
- **Cards/lists** — `CardShell`/`DataCard`/`ListRow` mirror the web API
  (loading → skeletons, error → retry state, empty → `EmptyState`).
- **Copilot** — retired here; see the AI-first surface spec (requirements 3, 7
  and 9). Conversation picker sheet + thread + tool cards + readable proposal
  card + composer with an optional record chip; event stream over `expo/fetch`
  SSE with Last-Event-ID reconnects.
- **Sheets** — creation/edit forms use bottom `Sheet`s (contact editor,
  account/journal-entry, tax-pack enable).
- **Theme** — Light/Dark/System segmented in Settings, persisted in
  AsyncStorage under `ledgermind.theme` (non-secret prefs only; tokens live
  in SecureStore).

`ui-native` type names parallel the web kit (`NText`/`Button`/`Badge`/
`ListRow`/`MetricCard`/`DataCard`/`CashFlowCard`/`FinancialReport`/
`Copilot*` components) so screens read identically on both platforms.

## Paper studio artwork and recovery states (20 October 2026)

The shared `@finops/icons` vector source defines seven small illustrations:
`documents`, `banking`, `welcome`, `tasks`, `ask`, `success`, and `security`.
Both UI kits export `Illustration` with `name`, `width` (160px default), and
optional `label`. Web also accepts standard SVG attributes. Artwork is
one 240×180 vector plate, with folded paper, ledger lines, source cards, and a
single violet focal gesture. Surface, border, ink, and accent roles resolve
through the existing light/dark tokens; semantic status colors remain reserved
for actual status. No pictured document carries invented monetary data.

Use artwork in an empty, welcome, security, or confirmation moment. Keep dense
working lists and financial figures prominent. Artwork is decorative by default
and hidden from assistive technology when adjacent copy carries its meaning;
provide `label` only when the drawing adds information. Do not use art alone to
communicate success, permission, or extraction availability. Shared icon glyphs
use a 24px viewBox with stroke clearance and round joins, retaining all public
icon names and legacy aliases.

Shared `EmptyState` accepts an optional `illustration` name. It pairs one clear
heading with a short explanation and a real next action. Home and Tasks explain
when decisions will arrive; Money introduces posted activity with an Add a
document action; Ask explains supported questions and human approval. Skeletons
precede empty content during initial loading. Task read failures expose retry
without removing the rows that did load. A cleared task queue does not claim
that books are complete or reconciled.

Artwork stays still. Existing controls provide brief theme-driven feedback;
reduced motion also disables skeleton pulses, spinning arcs, and overlay entry
animations while retaining visible loading indicators. Keep copy within the
available column, retain touch targets, and let titles wrap at phone widths.

## Authentication and setup states (20 October 2026)

Web auth uses a single bounded layout (464px maximum), LedgerMind branding,
security artwork, a job-specific title, supporting explanation, and explicit
status/error/action areas. Phone layouts reduce artwork to 156px, scroll when
needed, and keep controls reachable above the keyboard; mobile uses the same
copy and artwork with native keyboard avoidance.

SSO is the deployed sign-in method. Only configured methods are shown. The
email-code development seam requires a successful availability probe and an
explicit disclosure that no email is sent and any six digits are accepted.
Never claim delivery or offer a simulated resend. Unconfigured deployed auth
guides the user to their workspace administrator without showing configuration
variable names. Provider cancellation and expired callbacks have dedicated
explanations and a sign-in action. Callback exchange survives StrictMode
remounts and returns only to a validated internal application route.

Onboarding uses welcome artwork and a resumable progress state. Rechecking setup
reuses the existing operation and preserves the submitted payload's idempotency
identity. Local connection recovery explains reopening the desktop connection
and provides a pending-aware retry action. Artwork and copy must never imply
that an unavailable connection or incomplete setup has succeeded.

The optional local development adapter has a separate pre-authentication page.
Its `scripts/local-preview-login.html` template uses the shared ledger artwork,
theme colors and accessible controls, with an explicit local-preview label.
It retains the existing test-password form and returns to the requested internal
app route after login. The template is installed only into local preview builds;
it is not a deployed email/SSO method or part of the production web bundle.
