# Implementation Tasks

- [x] 1. ADR-0016 and this spec
- [x] 2. Local sign-in: launch secret, per-boot signing key, MCP access, host check, updated scripts (Req 1)
- [x] 3. Devices: migration, pairing, permissions, device proof (Req 2)
- [x] 4. Client-executed tools: classifier, parking, decision, result, resume, cancel, expiry, audit (Req 3, 4)
- [x] 5. `packages/agent-host`: scope rules, files, terminal, browser, computer, previews, session loop (Req 5, 6)
- [x] 6. Shell and Agent_Window (Req 4.4, 4.5, 9)
- [x] 7. Import playbooks (Req 7)
- [x] 8. Device schedules (Req 8)
- [ ] 9. Tauri dev build end to end and dry-run import (see log: clicking through the window is not yet done)
- [ ] 10. Not started: Windows and Linux screen drivers; packaged (release) build with the pinned Node runtime; a person clicking through the window; a run with a real model

## Progress Log

- 2026-12-08: spec written from the owner's brief.
- 2026-12-08: tasks 2 to 8 implemented. Core suite and `desktop_agent_db` pass on a private Postgres; agent-host tests pass.
- 2026-12-08: independent security review; fixed: approve disabled until all content is read, hidden characters shown, screen input bound to the target window and refused on browsers/terminals/security apps, no picture without a capture grant, guard proxy for the agent browser, element re-check, protected paths, abort on outside cancel, import preview lists every write, resume bound to its call, signing key not inherited by PostgreSQL. Also fixed: `agent-browser` reads values starting `--` as its options.
- 2026-12-08: end to end on macOS with `scripts/desktop-agent-e2e.mjs` (real runtime, agent host, `agent-browser`, scripted model): list a picked folder, one approved command, open example.com, dry-run Zoho import (3 new, 1 invalid, nothing written): PASS. Debug `.app` bundle built and launched: both sign-ins used the launch secret, a due schedule ran, the approval window opened and its shell commands were allowed. Not done: clicking through that window (nobody at the machine to grant screen control).
- Fix made on the way: durable Copilot runs in local mode did not use the connected cloud account.
- 2026-12-09: a chat on the server failed after a read-file call because a model turn with several calls was replayed with its results out of order (rows written in one transaction shared a timestamp). Fixed by timestamping each row, regrouping on replay and inserting skipped calls before their results. Added paged file reads, in-task trimming of the transcript, larger device budgets, and `scripts/desktop-agent-e2e-tools.mjs` (parallel calls, paging, a binary file, commands that fail or are refused, schedules, a 35-page task) which fails on the previous runtime and passes on this one.
