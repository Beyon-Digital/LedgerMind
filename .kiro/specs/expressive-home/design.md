# Design: visual Home and money screens (ADR-0017)

Read `/Users/jai/.agents/skills/expressive-design/SKILL.md` first.

## Expression brief

- Context: owners and accountants glancing at their money many times a day.
- Personality: lively, encouraging, sharp.
- Baseline: medium on Home and money screens; low in forms, journal, settings.
- Peaks: the Today ring; closing it; the screen's one hero chart.
- Levers: size (big ring, big figures), shape (rings, pills, rounded bars), colour
  as data, motion on arrival and on completion.
- Guardrails: see ADR-0017.

## Today is behind a button (owner, 9 December 2026)

Home must read as a serious app, not a game: the ring and streak are not on the page.
A flame button in Home's header shows the streak and opens a modal with the ring, the
checks and the last seven days. This replaces item 1 below and the hero on the phone.

## Home, in order (phone and web)

1. **Today ring** (hero). Segments or an arc showing `done / total`, the count in the
   middle, the streak beside it. Under it one row per check, each a big icon, a short
   name and its state in words; tapping a row opens the page that clears it.
   All done: a celebration (`CompletionHero` / `SuccessMark`) in place of the rows.
2. **Bank accounts**: balances, with the lines to review as a pill. The Needs-you rows
   are not repeated here: the ring's Inbox row opens them.
3. **Money owed to you** and **Bills to pay**: one rounded segmented bar each, split
   Overdue / Awaiting / Draft, with the exact figure for each segment beside its name.
4. **Profit**: this month's net as the large figure, above a 6-month bar chart on a
   zero baseline (loss bars go down, in danger colour, and say "loss").
5. **Cash in and out**: 6-month paired bars with a legend.
6. **Coming up**: dated items as a short timeline, the next tax date first with a
   "days left" ring.

## Shared logic

`packages/api-client/src/today.ts`: `todayChecks`, `todayProgress`, `recordDay`,
`liveStreak`, `moneyShare`. Both apps use it, so they agree. Streak state is stored per
workspace (phone: AsyncStorage; web: localStorage).

## Data (existing reads only)

| Picture | Read |
|---|---|
| Inbox check | needs-you count |
| Bank check | `bankAccountSummaries` → sum of `to_review_count` |
| Collect / pay checks and bars | `commercial/status_totals` for invoices and bills |
| Profit | `reporting/income_statement_monthly` |
| Cash | `reporting/cash_flow_monthly` |
| Coming up | the existing coming-up read |

## Charts

Checked colours: in a split, Overdue is danger, Not due yet is primary ink, and the
rest is the strong border (never accent beside danger). A single series is accent;
a loss goes below the zero line in danger.

One axis, zero baseline, a 2px gap between segments, rounded data ends, direct labels
on the segments that matter, a legend when there are two series, and a text
alternative that says the same figures.
