# LedgerMind UI specification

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

- Typography is Inter for interface copy and JetBrains Mono for money, IDs,
  dates, and other tabular values. Monetary strings always retain four decimal
  places and never pass through a browser float.
- The light palette uses `#f7f9fc`, white surfaces, `#1a1f36` ink, `#697386`
  muted text, `#e3e8ee` borders, and `#635bff` for one primary action. Dark
  mode inverts the same roles rather than introducing a second visual system.
- Semantic green, amber, and red are reserved for status, attention, and
  destructive outcomes. Containers use 1px borders and small radii; shadows
  are reserved for overlays and the Copilot surface.
- Pages answer one question. A heading states the job, a short description
  supplies context, and the primary action is visible without scrolling.

## Adaptive shell

The shell uses the same URL and data model at every viewport:

| Width | Navigation | Copilot | Bounded interactions |
| --- | --- | --- | --- |
| `< 768px` | Compact top bar and five-item bottom navigation | Full-screen slide-up chat | Keyboard-safe bottom drawer |
| `768–1199px` | Icon rail with tooltips/labels on focus | Right-side overlay | Center dialog |
| `≥ 1200px` | Persistent 232px sidebar | Docked panel that reserves content width | Center dialog |

The theme bootstrap runs in `index.html` before React paints. Light, dark, and
system choices persist in local storage. All dialogs close with Escape, return
focus to the trigger, and expose a labelled `role="dialog"`.

## Navigation and task surfaces

The sidebar is grouped by business intent: Workspace, Money in, Money out, and
Control. Every route has loading, empty, failure, and permission states. Dense
desktop tables become stacked mobile records showing the entity, status, date,
and exact amount without horizontal scrolling. Full-page editors are reserved
for invoices, bills, stock receipts, and journal entries; drawers/dialogs are
for bounded choices such as customer selection, import preview, and filters.

Global search is available with `⌘K`/`Ctrl+K`. Search results can jump to a
route, open a foreign-key picker, or hand the question to Copilot.

## Foreign-key selection

`EntityPicker` is the common surface for customers, vendors, items, accounts,
and documents. It provides a focused search field, recent/current selection,
authorized active results, inactive labels, debounced remote loading, cursor
pagination without duplicate IDs, clear empty/error states, and optional
quick-create. Mobile uses a bottom drawer; larger screens use a dialog.

## Copilot interaction

Copilot is advisory by default and uses three explicit modes:

- **Ask** explains records and answers questions.
- **Analyze** shows source/tool cards and summarizes exact data.
- **Act** prepares an action proposal; nothing mutates until a person approves.

The panel exposes model selection without provider credentials, smart prompts,
attachments/context chips, a durable-looking message thread, tool progress
cards, and an approval card with reject/approve actions. Tool and approval
updates are live-region compatible and never display hidden reasoning. The
backend remains responsible for streaming, audit-before-dispatch, scope checks,
and routing ledger effects through the command gate.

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

- **Topbar** — hamburger + LedgerMind mark + page name + avatar; no bottom
  tab bar anywhere.
- **Navigation drawer** — left overlay drawer (~320px) with a workspace
  switcher at the top, grouped nav (WORKSPACE / MONEY IN / MONEY OUT /
  CONTROL) and the Copilot + Settings tail. Swipe edge or hamburger opens it.
- **Metric grid** — two-column `MetricCard` grid; values are exact
  Monetary_Strings, never JS floats.
- **Cards/lists** — `CardShell`/`DataCard`/`ListRow` mirror the web API
  (loading → skeletons, error → retry state, empty → `EmptyState`).
- **Copilot** — conversation picker sheet + thread + tool cards + approval
  card + composer; event stream over `expo/fetch` SSE with Last-Event-ID
  reconnects.
- **Sheets** — creation/edit forms use bottom `Sheet`s (contact editor,
  account/journal-entry, tax-pack enable).
- **Theme** — Light/Dark/System segmented in Settings, persisted in
  AsyncStorage under `ledgermind.theme` (non-secret prefs only; tokens live
  in SecureStore).

`ui-native` type names parallel the web kit (`NText`/`Button`/`Badge`/
`ListRow`/`MetricCard`/`DataCard`/`CashFlowCard`/`FinancialReport`/
`Copilot*` components) so screens read identically on both platforms.
