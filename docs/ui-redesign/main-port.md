# UI-only main port · 26 October 2026

Cloud update: the user subsequently requested rebasing this port onto current
main `553b44c95dc20979defc60c77010af32091aed4b`, the PR #139 merge. That rebase
is complete. The original port description below records its earlier scope;
upstream durable extraction, auth completion and offline onboarding are retained
in the rebased tree. Real HTTP/browser verification additionally identified
fresh-company accounting bootstrap and extraction-review idempotency defects
that require scoped backend fixes. No unrelated backend branch was merged by
this task and no published branch history was rewritten.

This checkout starts at `bd5981d3b5fc39526674c0b093bd59829c25602e` on
`Beyon-Digital/LedgerMind` main. The redesign was originally implemented against
`6fbf3b1`, which contains the still-unmerged document-extraction PR #139.
That feature branch is not part of this port's history.

## Deliberate scope

The task-owned web shell, home, Copilot, settings, auth presentation, exact-amount
layout, shared accessible components, custom icons and artwork are ported here.
No `apps/core`, `apps/mobile`, migration, Cargo, package lockfile, Compose,
workflow or committed runtime binary changes are included.

Twelve patch conflicts were resolved against main rather than importing the
feature branch. Full authored artwork and presentation replacements were
retained where they supersede the previous screen. Money's existing reads and
open-item counting remain intact; the task's corrected total-assets label and
exact-amount rendering were applied independently.

Minimal new artwork support consists of:

- `packages/icons/src/index.ts`: custom glyph selection and illustration types.
- `packages/ui/src/components/illustration.tsx`: accessible SVG renderer.
- `packages/ui/src/index.ts`: public renderer/type exports.
- `packages/ui/src/components/rows.tsx`: optional illustration in an empty state;
  the existing icon fallback remains the default.

The web/Vitest aliases and TypeScript paths resolve this checkout's own shared
sources, including when local dependency installations are reused through ignored
symlinks. No dependency versions changed.

## Main auth and backend behavior

`lib/auth.ts` retains main's token exchange, cloud connect/disconnect, scopes,
identity-provider endpoints and local bearer contract. Its only task change is
the bounded local-session startup request already present in the reviewed UI
patch. `lib/email-auth.ts` is unchanged.

The redesigned auth markup calls main's existing `consumeCallback`,
`consumeAuthIntent`, `exchangeCallback` and `completeCloudConnect` functions. A
private shared callback promise prevents a StrictMode remount from exchanging
the same one-use code twice. A cloud callback still leaves the local API bearer
untouched and returns to Settings. Normal sign-in uses the existing
`ledgermind.after_sign_in` storage and onboarding fallback. Preview controls are
labelled as development-only and the UI does not probe them in production or
local runtime mode; transport code itself is unchanged. The Cloud AI card turns main’s null status result into an explicit unavailable/retry state and confirms disconnection before showing success.

Main's existing provisioning request, idempotency key and polling behavior are
preserved verbatim beneath the new onboarding presentation. The old feature
branch's additional offline provisioning state and auth helper APIs are not
imported. The UI-only port therefore does not claim the feature branch's
extraction jobs, supported formats, structured fields, extraction routes or
native/mobile changes. Those remain outside this task.

## Verification checkpoint

This is a source-ready port, not validation evidence. Three source-added callback regression cases cover StrictMode one-use exchange, cloud-intent bearer separation and incomplete callbacks; they have not been executed. Build, typecheck, lint,
regression and browser checks must run against this exact checkout after the
shared Mac has headroom. The earlier QA files are explicitly marked as historical
evidence from the original redesign checkout. No Rust check or build has run on
the Mac, and no push, PR, merge or Actions run is part of this source checkpoint.
