# ADR-0014: Standard accounting layout

Date: 8 December 2026.
Status: accepted by owner direction (session of 8 December 2026); implementation in progress.
Amends: the shell and Home placement rules in `.kiro/specs/ai-first-surface/requirements.md` (1.1, 2.1, 4.1, 7.x) and the navigation in `docs/ux-v2/design-map.json`. The AI rules themselves (governed writes, Needs you, Undo, the docked Copilot panel) are unchanged.

## Context

People arriving from QuickBooks, Xero or Zoho Books could not find things. The menu was Home, Copilot, Tasks, Money, Tax & rules and More tools, with about twenty tools behind the last one. The app opened on Copilot, used in-house words ("Money coming in", "Evidence", "Cash ahead", "Control tie-out"), had no global create button, and could not file a bank line to an account.

## Decision

1. **Standard menu, AI on top:** + New, Search, Copilot, Inbox, then Home, Sales, Purchases, Banking, Items, Reports, Accounting, GST, Contacts, with Settings at the bottom. The current section lists its pages. There is no "More tools" and no "Money" hub.
2. **Home is the first screen** and a fixed dashboard: Inbox, bank accounts, invoices owed to you, bills to pay, profit and loss, cash in and out, coming up. The layout is the same for everyone.
3. **Done for you moves** from Home to the Inbox as its second tab. Needs you is the first tab and still tops Home.
4. **Rarely used tools live in their section** (Settings holds AI, automations and the audit log). Nothing is hidden behind a mode switch.
5. **Standard words** replace in-house ones. The table in `.kiro/specs/standard-layout/design.md` is the source.
6. **Missing server support is added**: status-aware document lists, bank balances and review queue, categorising a bank line, recording a paid expense, monthly cash flow, payment lists, party balances and record search. Every new write goes through the same authority map and governed AI gate as existing writes.
7. **Web and mobile use the same sections, order and words.** Amended 28 December 2026 by owner direction: the app has the same sections and pages, but its bottom bar shows a name under every icon (Home, Inbox, Add, Copilot, More), More lists the sections as rows in its own order, and Home starts with one next step. See "The app's main pages" in the spec.

## Consequences

- Existing record URLs stay. Removed hubs redirect.
- Visual and component tests for the shell, Home and Tasks change.
- ADR-0012 and ADR-0013 still govern appearance and motion.
