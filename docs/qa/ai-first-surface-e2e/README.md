# AI-first surface: journal-path scenario in a browser (slice 3n)

Run on 20 November 2026 against a local stack, for requirement 10.5 of
`.kiro/specs/ai-first-surface/requirements.md`. The supplier-bill upload
scenario is not run: it needs ai-operator 2c-5, 2c-11, `design-2b.md` T16 and an
owner-approved preset that can allow a draft (task 48), and none of those is on
this branch. Until then the same flow is proven on the journal path, here in a
browser and in `tests-container/tests/ai_first_surface.rs`
(`the_routine_scenario_runs_on_the_journal_path`) against real PostgreSQL.

## What was proven

A workspace on Routine on its own with a cap of 1000 USD:

1. A REST-invoked journal of 250.0000 USD (`POST /api/v1/copilot/tools/invoke`,
   tool `submit_journal_entry`) posted with no person's click. It appears in
   Done for you as "Done", with the rule in words ("Done on its own: Post
   journals up to 1000.0000 USD in an open period"), the channel ("By a tool
   call over REST") and Undo, Correct, "Looks right" and Open.
2. A second journal of 2500.0000 USD was held. It appears in Needs you on Home
   and Tasks with the reason in words ("Held: outside what Routine on its own
   does without a person"), "Approving here would not run it", **Reject** and
   **Ask Copilot to do it**, and no Approve. The bell showed "1" and listed it
   as New. Ask Copilot to do it opened the docked Copilot panel at 1280px with
   the held change as a removable context chip.
3. Undo on the posted journal opened a dialog saying what it will do (a
   reversing journal, the original stays), the open periods and an optional
   date. Confirming posted one reversing journal. Done for you then read
   "Undone", "Undone by you, just now" and "Open the reversal", and the Undo
   button was gone. The ledger confirmed it: Cash and Sales revenue read
   `250.0000` and `-250.0000` after the first journal and `0.0000` after the
   reversal, and Recent postings listed "Reversal of journal 1".
4. Reject on the held journal removed it from Needs you ("Nothing is waiting on
   you."), and the AI activity log lists both writes (held, undone).

## Screenshots

| File                                                              | What it shows                                                                                                                 |
| ----------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `01-ai-settings-review-everything-1280-light.jpg`                 | AI settings on the default preset, what always needs a person and what Copilot can never do                                   |
| `02-routine-confirmation-1280-light.jpg`                          | The confirmation before Routine on its own starts, with what changes and what does not                                        |
| `03-routine-is-on-1280-light.jpg`                                 | "Routine on its own is on. Copilot posts journals up to USD 1000.0000 on its own."                                            |
| `04-home-held-and-done-1280-light.jpg`                            | Home: the held 2500.0000 USD journal in Needs you (Reject, Ask Copilot to do it) and the 250.0000 USD journal in Done for you |
| `05-bell-lists-the-held-journal-1280-light.jpg`                   | The bell with a count of 1 listing the held journal as New                                                                    |
| `06-ask-copilot-to-do-it-docked-1280-light.jpg`                   | Ask Copilot to do it: docked panel with the held change as a record chip                                                      |
| `07-undo-dialog-1280-light.jpg`                                   | The Undo dialog                                                                                                               |
| `08-undo-refused-book-unresolved-before-fix-1280-light.jpg`       | The defect this run found: Undo refused before the fix (see below)                                                            |
| `09-tasks-readable-change-1280-light.jpg`                         | Tasks: the held journal as a readable change (before and after, accounts, tax effect)                                         |
| `10-undone-after-fix-1280-light.jpg`                              | Done for you after Undo, with the fix                                                                                         |
| `11-ai-activity-1280-light.jpg`                                   | AI activity: the held and the undone write                                                                                    |
| `12-home-375-light.jpg`, `13-home-375-dark.jpg`                   | Home at 375px, light and dark                                                                                                 |
| `14-home-1280-dark.jpg`, `15-held-journal-rejected-1280-dark.jpg` | Home at 1280px in dark, before and after Reject                                                                               |

The pane's screenshots are 800 by 500 for the 1280px captures (scaled) and
native size for the 375px captures. Not captured: Tasks at 375px, AI settings
and AI activity in dark, and every native screen (see below).

## Defects found and fixed

1. **Undo from the web (and the same code on native) was refused with
   `book_unresolved`.** `agent.activity.undo` runs the write's compensator (a
   reversing journal, a draft discard, a dispute resolution) against a book, and
   the server binds a book only from the `x-book-id` request header
   (`api/v2/wire.rs`, `resolve`). The Undo mutation sent none, so the dialog
   ended on "Undo did not go through. Nothing was changed." The container tests
   missed it because they call the command with a context that already carries
   a book. Fix: `useUndo` on web (`apps/web/src/lib/done-for-you-hooks.ts`) and
   native (`apps/mobile/src/lib/done-for-you-hooks.ts`) names the primary book in
   `x-book-id` (read from the cached primary-book query). Tests: the web Undo
   test asserts the header on the request, and the native one asserts it on the
   call.
2. **Coming up kept a rejected approval until a reload.** Home listed "Post a
   journal of 2500.0000 USD ... This approval lapses unless someone decides it"
   after the person rejected it, because a decision invalidated Needs you and
   the bell but not Coming up. `dropNeed` (web and native `needs-you-hooks.ts`)
   now also invalidates Coming up. Test: `needs-you-hooks.test.ts`.

Both are client changes; no Rust, migration or command changed.

## Observed, not changed

- The AI activity log's badge for a rejection reads "Rejected by A team member"
  when the person who rejected it is the signed-in viewer and their membership
  has no label (the dev user has none). That sentence comes from the server's
  `outcome_words`, which falls back to "A team member" for an unnamed member;
  Done for you says "you" because the client maps the viewer. With a named
  member the log names them. Left as a follow-up for the owner: whether the log
  should say "you" for the viewer as Done for you does.
- The Undo date field is a native date input and shows `dd/mm/yyyy` while empty;
  empty means the server's default date (the original's, when its period is
  open).

## The stack

No Docker or auth service was used.

- PostgreSQL 16 (Homebrew binaries) in a private cluster with
  `max_locks_per_transaction=2048`, databases `global_catalog` and
  `tenant_pool`.
- The hosted `core` binary (`target/debug/core`, built from this branch's Rust at
  an earlier commit than the last one; every migration through `000171` applied)
  with `CORE_DEV_AUTH=1`, `COPILOT_LM_PROVIDER=mock`, local media storage and a
  `JWT_SIGNING_SECRET`. `core` binds `0.0.0.0:8000` with no override; port 8000
  was in use on the machine, so a throwaway `DYLD_INSERT_LIBRARIES` library that
  rewrites that one `bind` to another port was used. Nothing in the repository
  changed for this. It listens on all interfaces while it runs, with a
  development token issuer, so it was stopped when the run ended.
- No worker was needed; the journal path commits inside the request.
- `npx vite --port 5198` in `apps/web` with `VITE_API_URL` set to the core's
  address. Sign-in used the development email seam (any email, any six digits).
  Onboarding created "Aster Studio" (United States, USD) through the real
  `provision-company` flow.
- The journals were posted with `curl` as the signed-in dev user, which is the
  REST channel the scenario names. The autonomy change, Undo and Reject were
  done in the browser.

## What was not run

- Native screens: the tool session cannot reach CoreSimulatorService, so no
  simulator screenshots at 375pt in light or dark exist for slices 3l, 3m or this
  one. The native Undo fix is covered by jest only. Run `npx expo run:ios` on a
  375pt iPhone in each appearance and look at Home, Tasks, the Undo sheet, AI
  settings and AI activity.
- The supplier-bill upload scenario (task 48).
- A chat run against a real model: the stack used the mock provider, which has
  an empty script, so "Ask Copilot to do it" was checked up to the panel opening
  with the record chip and no message was sent.
- The shared review of held AI writes (slice 3G) is gated on `design-2b.md` T16
  and was not built; a held AI approval can only be rejected or handed back to
  Copilot.
- The full counted suite (`scripts/run-suite-counted.py`) and the container
  suite; the lead runs those.
