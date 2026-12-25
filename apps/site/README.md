# @finops/site

The LedgerMind marketing site: a fully pre-rendered Astro site, served at
`ledgerminds.site`. The app itself lives at `app.ledgerminds.site`.

## Expression brief

- **Context:** a marketing site for accounting firms that keep books for many
  client companies. Visitors are partners and senior staff weighing whether to
  trust it with client ledgers; most will read it once or twice.
- **Personality:** calm, exact, confident.
- **Baseline:** low to medium. Money and trust are at stake, so the pages read
  like a well-set statement: warm neutrals, one terracotta accent, borders
  instead of shadows.
- **Peaks:**
  1. The home hero. The serif headline carries the promise and the one filled
     button is the primary action.
  2. The firm's view of its clients (the workspace switcher picture). It shows
     the shape of the product for a firm at a glance.
  3. The approval moment (a Copilot proposal that a person approves). It
     shows the control that makes the Copilot safe to use.
- **Quiet zones:** everything else. Feature lists, the controls list, the tax
  packs, pricing, contact and the legal pages are plain type on rules.
- **Levers:** type (Source Serif 4 for display against Inter for text, with a
  wide step between them), size (one headline per page), containment (bordered
  24px cards, ruled rows), and motion for the peaks only (a `lively` arrival on
  first paint, the approval picture playing once in view, rows arriving in the
  switcher). Colour does one job: the accent marks the primary action and the
  approved state.
- **Guardrails:** every action has a text label; one filled button per view;
  status is an icon and a word, never colour alone; money never animates;
  reduced motion shows each picture finished; no gradients, glow, parallax,
  hover lift or looping decoration (ADR-0013); contrast holds in both themes.

Design sources: ADR-0012, ADR-0013 and ADR-0017 under `docs/finance-os/adr/`,
`docs/design/motion-and-feedback.md`, and the tokens in
`packages/design-tokens`. Colours come only from those tokens: `spec.css` for
light, and the same package's dark palette applied under
`prefers-color-scheme` (`src/lib/tokens.ts`). The brand mark is read from
`apps/web/public/brand/ledger-mark.svg`; the site keeps no copy.

## Commands

Run from `apps/site`, or through Turbo with `--filter=@finops/site`.

| Command               | What it does                     |
| --------------------- | -------------------------------- |
| `npm run dev`         | Local server with reload         |
| `npm run build`       | Static site into `dist/`         |
| `npm run check:links` | Internal link check over `dist/` |
| `npm run typecheck`   | `astro check`                    |
| `npm run lint`        | ESLint, `--max-warnings=0`       |
| `npm run format`      | Prettier check                   |

The build asks GitHub for the newest `desktop-v*` release to fill the download
page. With no release, no network or `SITE_OFFLINE=1`, the page shows "Coming
soon" and the build still succeeds.

## Where things are

- `src/config.ts`: the app sign-in address, contact mailbox and repository.
  Every "Sign in" and "Create workspace" link reads `APP_SIGN_IN_URL`.
- `src/data/pages.ts`: each page's address, title, description and whether it
  may be indexed. The header, sitemap and Open Graph images are built from it.
- `src/data/coming.ts`: features that are being built. Pages show them with a
  "Coming" label; move a line into the page copy when it ships.
- `src/components/ApprovalCard.astro`, `ClientSwitcher.astro`: the two product
  pictures. Their names and figures are sample data.

## Before launch

- Privacy and Terms are placeholders: `noindex`, and left out of the sitemap.
  When the text arrives, replace `Placeholder` in `src/pages/privacy.astro` and
  `terms.astro` and set `indexable: true` in `src/data/pages.ts`.
- Confirm the mailbox in `CONTACT_EMAIL`.
- The pricing page shows the shape of the plans only. Add figures when they
  are decided.
