# Ledger studio UI verification

> Historical evidence from the original redesign checkout based on `6fbf3b1`.
> The UI-only port starts at main `bd5981d3` and needs separate verification.
> See [main-port.md](../ui-redesign/main-port.md). These results do not establish
> acceptance of the port or of main’s backend.


25 October 2026. The redesign and frontend verification are complete. Browser
flows use synthetic API interception. Live LedgerMind backend persistence,
identity-provider delivery and integrated AI dispatch remain unverified for the
runtime reasons below; they are not implied by the frontend passes.

## Source and preservation

- Isolated checkout: `<local-task-root>/LedgerMind`.
- Branch: `codex/ledger-studio-redesign`.
- Base: `6fbf3b153ab6dc28bd2f7c812885aebec7a5eca1`.
- The original checkout and integration worktree were inspected before edits.
  The original checkout's only dirty file, `.DS_Store`, remains untouched.
- Installed Node dependencies were reused through ignored local cache links.
  Vite/Vitest resolve this checkout's shared source packages explicitly.
- No Rust source or dependencies changed. No Rust checks, tests, formatting or
  compilation ran. No hosted CI, push, PR, merge, deployment or new dependency
  installation occurred.

## Completed frontend gate

All commands completed sequentially with exit 0 after the final UI source changes.
Raw logs and timings are in
`out/sessions/2026-10-25/verification-refinements/`.

| Check | Outcome |
| --- | --- |
| Web TypeScript | Passed, 12.74 s |
| Web ESLint | Passed, 6.14 s |
| Shared UI ESLint | Passed, 1.28 s |
| Prettier | Passed, 4.31 s |
| Vitest | **196/196 tests in 25 files**, 42.94 s |
| Production Vite build | Passed, 5.39 s |
| Free guard offline safety tests | **8/8**, deterministic fixtures |

Regression tests include exact positive/negative/large monetary strings, startup
deadlines, model-catalog submission gating, dialog focus across rerenders and
explicit pointer openers, empty conversation scroll position and exact-amount
inspection. No floating-point amount conversion was introduced.

The final build emits 99.99 KB CSS (17.75 KB gzip) and 936.50 KB JavaScript
(265.43 KB gzip). Vite's advisory for a JavaScript chunk over 500 KB remains;
route splitting is a performance follow-up.

## Browser flows and resolved findings

`scripts/ui-redesign-e2e.cjs` uses an isolated sequential Chromium context at
1440×1000 and 390×844. All API/auth responses are synthetic, external data
requests are blocked, and unknown mutations fail rather than silently succeed.
Reports retain the raw outcomes; earlier failures are not relabelled as passes.

| Evidence directory under `out/sessions/2026-10-25/` | Raw outcome | Interpretation |
| --- | --- | --- |
| `ui-redesign-2026-10-25T15-53-25-648Z` | **20/21 passed**, zero page errors | Broad app flows passed; pointer-opened dialog returned focus to BODY on macOS |
| `ui-redesign-2026-10-25T16-28-42-158Z` | **5/6 passed**, zero page errors | Pointer/keyboard focus and mobile fixes passed; one harness query expected a technical name hidden inside a closed disclosure |
| `ui-redesign-2026-10-25T16-42-23-618Z` | **2/2 passed**, zero page errors | Corrected assertion verifies the visible human label, opens “View tool details,” and verifies the actual technical name |

Covered rendered journeys: production auth-unavailable gate, synthetic onboarding
and welcome, workspace switching and tenant headers, overview/source navigation,
accounting search/filter and failure recovery, upload failure/retry, Copilot model
loading/error/reconnection, retained-draft retry, results/tools/sources,
settings save and theme persistence, mobile navigation and exact money, and
keyboard Tab/Escape/focus return. Real OTP/PKCE delivery was not exercised.

Product findings fixed and rechecked:

- Recent activity already contained grouped exact monetary strings. Passing them
  through a raw-money validator showed a dash; Home and Money now preserve the
  rollup value directly. Positive, negative and maximum-precision regressions pass.
- Dialogs capture the actual opener even when a macOS pointer click does not
  focus its button. Pointer and keyboard opening, Tab containment, Escape and
  focus restoration pass. Parent rerenders no longer steal input focus.
- Mobile accounting headings, actions and search fit the viewport. Dense tables
  become labelled records. Payment preparation stays above the bottom navigation
  and its action opens the intended route.
- An empty Copilot conversation starts below its context bar. Tool/source rows
  have readable labels, a keyboard-accessible details disclosure and useful
  follow-up guidance. Real result/source/disclosure rendering passes.
- Giant values group digits at exact string boundaries and expose the full raw
  value plus canonical currency context for selection; no digits or precision are
  discarded.

Earlier startup fixtures used `access_token` instead of the local `{token}`
contract; that harness defect was corrected. Initial component/browser attempts
were canceled under severe host pressure (peak load 540 on an 8 GB Mac). Those
canceled/failed runs are retained and do not count as passing. Only task-owned
jobs were stopped; later validation was serialized with the other task.

## Visual and contrast evidence

The final composite contact sheet combines broad stable views with the latest
affected-flow replacements:

- `out/sessions/2026-10-25/ui-redesign-2026-10-25T16-42-23-618Z/contact-sheet.jpg`.
- Cloud-reviewable Library item **`libfile_81ba515228f081918161a2af23ec7706`**,
  **version 3**, `LedgerMind-studio-desktop-review-synthetic.jpg`.
- Custom glyph/illustration review:
  `out/sessions/2026-10-25/assets-214500/asset-sheet-compact.svg.png`.

All displayed app data in these captures is synthetic. The final affected views
were visually reviewed. Thirty-four bespoke glyph masters and seven themed
vector plates were inspected in both light and dark themes.

Source color calculations are recorded in `contrast-review/ratios.json` under
the same session root. Secondary text is 5.95:1 light / 8.39:1 dark; tertiary
text is 5.78:1 / 7.00:1; selected tertiary text is 4.62:1 / 5.19:1; tool/source
actions are 6.94:1 / 8.59:1. Functional borders are 3.52:1 / 3.81:1.
Browser computed-style samples separately confirmed field text **15.233:1**,
field border **3.515:1**, navigation text **5.952:1** and overview date
**5.255:1**. This is sampled contrast verification, not an exhaustive WCAG audit.

## Live AI and runtime boundaries

Three actual OpenRouter inference calls returned HTTP 200 and provider-reported
cost 0. The exact model/provider route was revalidated against current zero-price
metadata before every call; paid fallback was disabled. The authorized Nyay key
passed directly from its protected local environment to process memory and the
issuing OpenRouter HTTPS API. It was never returned to the assistant, logged,
persistently duplicated or committed. The model requested and consumed a local
synthetic function fixture. **This does not prove LedgerMind tool dispatch.**
The safe receipts are `../studio-runtime/evidence/live-ai.json` from the checkout.

The [runtime audit](ledger-studio-runtime-audit.md) records exact provenance and
blockers. The verified existing macOS artifact `12276775650` has matching native
runtime inputs, but its app and bundled PostgreSQL require macOS 15.0; the host
is 13.7.8. Read-only mounting, hash/signature verification and compatibility
inspection completed, and the image was detached. No native app was launched.

The separate trusted Linux-artifact attempt used a fresh isolated DB/media.
Its internal Docker network did not expose the requested loopback core port.
Automatic approval review **denied, without execution**
`docker network connect bridge ledgermind-studio-core` because it broadens core
network access. No retry/workaround occurred. Both task containers are stopped;
the database remains internal. A prior full-environment inspection was also
denied without execution and was replaced by static provenance review.

Real backend health, database persistence, upload processing, durable Copilot
dispatch and browser-to-provider behavior remain unverified. Native Tauri,
Safari, Expo/device and physical soft-keyboard coverage is unrun. No existing
shared database, auth, Nyay or Veil service was changed. Task previews, browsers,
the temporary AI gateway and validation jobs are closed; ports 4317 and 8879 are
released.
