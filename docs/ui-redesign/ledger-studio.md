# Ledger studio redesign · 25 October 2026

## Product direction

LedgerMind is a working accounting tool: a person should understand a balance,
follow its source, and approve a proposed change. The redesign uses that sequence
as its visual language. Folded ledger tabs, paired rules and small registration
marks join the navigation, custom icons, illustrations and Copilot context.

The earlier chat-first shell placed financial work behind a generic tool hub,
left an empty overview without a page heading, and used very similar neutral
surfaces throughout. This revision gives the overview a clear financial hierarchy,
puts Accounting, Documents, Bank activity and Reports one click away, and gives
Copilot a recognizable place beside the books.

Palette: cool pearl `#f3f4f8`, white `#ffffff`, ledger ink `#24233b`, quiet ink
`#626276`, iris `#6250d8`, folded paper `#ebe7fb`. Green, amber and red keep their
status meaning. Dark mode maps the same roles into violet ink surfaces. The web
product uses Avenir Next where installed, then Inter/system sans; no remote font
request is required. Financial figures keep tabular numerals and four decimal
places. Native design token APIs remain compatible.

```
Desktop
┌─────────────┬─────────────────────────────────────────────┐
│ LedgerMind  │ Page / workspace              Add document  │
│ Search      ├─────────────────────────────────────────────┤
│ Overview    │ Your business, in focus.                    │
│ Copilot     │ ┌─────────────────────┬───────────────────┐ │
│ Tasks       │ │ Total assets        │ Receivables       │ │
│ Money       │ │ exact amount        │ Payables          │ │
│ Tax & rules │ │ Explore accounts    │ Net income        │ │
│             │ └─────────────────────┴───────────────────┘ │
│ Workspaces  │ Decisions               Useful next actions │
│ Chats       │ Posted activity with source drill-through   │
│ Workspace   │ Copilot invitation                          │
└─────────────┴─────────────────────────────────────────────┘
```

## Implemented behavior

- The overview shows server aggregates, task loading/failure/empty states, direct
  source-linked recent activity, and actionable next steps. It does not invent a
  cash trend or silently present missing numbers as zero.
- Very large monetary strings group at exact digit boundaries and provide a
  full-value inspector with the entity's currency. Mobile tables become labelled
  records, and page actions/search wrap without hiding financial values.
- A themed, labelled startup surface appears before JavaScript finishes; runtime
  discovery and local session minting have bounded deadlines and recovery.
- The shell has direct financial workspaces, search with Cmd/Ctrl+K, workspace
  switching, focus-managed dialogs, and compact bottom navigation. All financial
  routes, tenant keys and command gates remain canonical.
- Copilot has mode-specific prompt starters, real source/tool/approval surfaces,
  preserved drafts and attachment retry, model-catalog recovery, and a visible
  approval boundary. Enter sends; Shift+Enter adds a line; Cmd/Ctrl+Enter sends.
  Completed tools expose readable human labels and an accessible details
  disclosure; an empty conversation keeps its introduction in view.
- Auth/onboarding forms retain supported email OTP/PKCE flows and resumable
  company creation. Local preview is explicitly labelled. Settings uses the
  server-returned preference version, save/discard status and conflict reload.
- Thirty-four hand-drawn icon masters retain all public aliases; seven new vector
  plates share the ledger-tab motif. No stock icons, placeholder raster images,
  fake transactions or decorative chart data were added to product screens.
- Motion is a single brief overview entrance plus user-driven transitions.
  Reduced motion removes it. Mobile layouts reserve safe area and the bottom nav.

## Verification boundaries

See [the verification report](../qa/ledger-studio-ui-verification.md) for completed
frontend gates and final screenshots. Browser API fixtures
are synthetic interception, not backend persistence or provider calls. A separate
isolated trusted-artifact runtime attempt is documented in
[`../qa/ledger-studio-runtime-audit.md`](../qa/ledger-studio-runtime-audit.md);
its health and integrated app flows remain blocked and unverified.
The free OpenRouter guard has its own offline safety tests and separately labelled
live call evidence. No Rust compilation, hosted CI, push, merge or deploy is part
of this redesign. Native Tauri/Expo rendering needs a matching existing runnable
artifact/device and is not implied by browser coverage. The verified existing
macOS artifact and its PostgreSQL require macOS 15; the current host is 13.7.8.
