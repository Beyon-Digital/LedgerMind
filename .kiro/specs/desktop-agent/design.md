# Design Document

## Overview

```
Agent_Window (bundled UI) ──Tauri IPC── Shell ──JSON lines on stdio── Agent_Host ──┐
                                                                                    │ HTTP + SSE
Main window (web app from the Runtime) ─────────────────────────────── Runtime ◄────┘
```

The model loop stays in `apps/core`. The Agent_Host is a client of the Runtime that does the machine work.

## Local sign-in (`apps/core/src/local`)

| Piece | Design |
|---|---|
| Launch secret source | `LEDGERMIND_LAUNCH_STDIN=1`: first stdin line (the same pipe whose EOF stops the runtime). Otherwise generate and write `<data>/launch-secret` (0600). |
| `POST /api/v1/local/session` | header `x-ledgermind-launch`, compared in constant time; 401 otherwise. |
| `POST /api/v1/local/mcp-session` | same header with the MCP secret; only while MCP access is on. Signs with a separate per-boot key that only `/mcp` verifies. |
| `POST /api/v1/local/mcp-access` | session bearer; `{"enabled": bool}` writes or removes `<data>/mcp-secret`. |
| Signing key | random per boot (`JWT_SIGNING_SECRET` still wins when set, for tests). An old `local-signing-secret` file is removed. |
| Host check | local routes accept only `127.0.0.1`, `localhost`, `[::1]`. |

The Shell creates the main window only after the Runtime reports its origin, with an initialization script that adds the header to `/api/v1/local/session` on exactly that origin. The web app is unchanged.

## Data (tenant migration)

- `ai_devices(id, owner_user_id, name, platform, token_sha256, allowed_folders, allowed_sites, paired_at, last_seen_at, revoked_at)`
- `ai_runs.device_id`, `ai_runs.device_schedule_id`
- `ai_client_calls(id, run_id, tool_call_id, device_id, tool, arguments, args_digest, approval, state, preview, decided_by_user_id, decided_at, result, image, image_type, expires_at, created_at, updated_at)`; `state` is `pending | approved | denied | completed | failed | expired | cancelled`
- `ai_device_schedules(id, owner_user_id, device_id, name, instruction, hour_utc, minute_utc, weekdays, state, next_due_at, last_run_id, activated_by_user_id, created_at, updated_at)`; `state` is `ACTIVE | PAUSED`

## Run loop

New run status `client_tool_pending`, live and cancellable. In the tool dispatch, a machine tool (matched only when the run carries a device) is parked like a write proposal: one transaction moves the run, writes the assistant tool call, the Client_Call and the events `client_tool.requested` and `run.client_tool_pending`, and records skipped rows for the rest of the turn. The audit row is written before that transaction.

A result resumes the run (`client_tool_pending → running`), stores the tool result and gives the run a new segment deadline. The latest screenshot of the run is replayed to the model as an image in a user turn that says it is data, not instructions. Device runs get larger step and tool-call budgets.

## Tools (`apps/core/src/copilot/machine.rs`)

| Tool | Mode | Approval |
|---|---|---|
| `machine_list_files`, `machine_read_file` | analyze, act | free |
| `machine_preview_import` | analyze, act | free |
| `machine_browser_snapshot` | analyze, act | free |
| `machine_browser_open` | analyze, act | free for allowed sites, else ask |
| `machine_computer` `screenshot`, `zoom` | analyze, act (vision providers) | ask once per run |
| `machine_computer` `cursor_position`, `wait` | act | free |
| `machine_computer` other actions | act | ask |
| `machine_write_file`, `machine_run_command`, `machine_browser_click`, `machine_browser_fill`, `machine_browser_press` | act | ask |
| `machine_draft_schedule` | act, not in scheduled runs | ask; approval creates the schedule |

The classifier is a pure function and is property-tested. The Agent_Host may refuse more, never less.

### Using the tools over a long task

- `machine_read_file` returns up to 24,000 bytes at a time (at most 32,768) with the file's size and, while more remains, `next_offset`; the model continues from there. A file that is not text is refused with its size and the advice to inspect it with an approved command.
- A tool result is shown to the model whole up to 40,000 characters for machine tools. Past that the long text inside it is cut and the rest of the result (path, exit code, `next_offset`) stays, with `shown_cut: true`.
- A transcript is regrouped on replay (`conversations/transcript.rs`) so one assistant turn's calls are answered together by the next turn, whatever order the rows came back in. A call the model made beside one that waited for the computer is set aside and answered "skipped"; messages are timestamped with `clock_timestamp()` so rows written in one transaction keep their order.
- Within one task the transcript is kept under about 240,000 characters: old tool output becomes a note, old file contents in calls are cut, then the oldest whole steps are dropped. The question, the person's words and the newest steps are never touched. This is a trim, not a model-written summary; the model is told when something was left out and re-reads it if needed.
- A run on a computer gets 64 steps, 64 tool calls and 600,000 tokens (a chat run keeps 24, 20 and 200,000), since each step sends the transcript again.

## Routes

All need the session bearer. `x-ledgermind-device: <device id>.<token>` is the device proof.

| Route | Proof |
|---|---|
| `POST/GET /api/v1/copilot/devices`, `DELETE /api/v1/copilot/devices/{id}` | session (`copilot:write`) |
| `GET /api/v1/copilot/device` , `PUT /api/v1/copilot/device/permissions` | device |
| `GET /api/v1/copilot/device/calls` | device |
| `POST /api/v1/copilot/device/calls/{id}/decision` | device |
| `POST /api/v1/copilot/device/calls/{id}/result` | device |
| `GET /api/v1/copilot/device/schedules`, `POST/DELETE .../schedules/{id}` | device |
| `POST /api/v1/copilot/conversations/{id}/runs`, `.../runs/{id}/retry` | optional device proof binds the run |

## Agent_Host (`packages/agent-host`)

TypeScript, bundled to one file with esbuild, run by a bundled Node binary (`externalBin`). `agent-browser`'s native binary is a second `externalBin`. First stdin line is the start config (origin, launch secret, data directory); then JSON requests from the Shell, with events and replies on stdout.

- `policy/paths`, `policy/urls`: pure scope rules.
- `tools/proxy`: the guard every browser request passes (`--proxy` with `--proxy-bypass <-loopback>`). `agent-browser` reads any argument starting `--` as its own option, so model-supplied values are always passed after `--`.
- `tools/files`, `tools/terminal`, `tools/browser` (agent-browser CLI), `tools/computer` (the AI SDK `computer_20251124` tool schema validates actions; a small per-OS driver executes them).
- `imports/`: one mapper per source into the party import rows.
- `session`: sign in, pair, start runs, follow events, preview, wait for the person, execute, report.

## Agent_Window

React, built with Vite from the web app's own AI Elements (shadcn), primitives and tokens, and laid out like the web Copilot: a thread of messages and a card for each tool call (what it was given and what came back), then the composer, which shows the picked folders as context. What needs a decision (an approval, an import) sits just above the composer where it cannot scroll away. A settings view holds folders, sites, view-only sites, schedules, imports and MCP access. The window never follows a link and never leaves its bundled page.

## Testing

- Core: unit and property tests for the classifier and local auth; database tests (private Postgres, as in `usable_core_db.rs`) for pairing, gating, parking, approval enforcement, resume, cancel, expiry and schedules.
- Agent_Host: `node --test` for scope rules, previews, mappers and the protocol.
- End to end on macOS: Tauri dev build with a scripted OpenAI-compatible model.

## Not verified by this work

Windows and Linux builds and screen drivers, signed installers, and behaviour with a hosted deployment.

## Workspaces

The Shell keeps a list of workspaces: local ones, each with its own data directory and so its own books, AI key and permissions, and LedgerMind servers. One is open at a time; changing it restarts the app. A bundled window alone edits the list. The local web app is told the list and may switch by a link the Shell intercepts; a server's page is told nothing and can only open the window. In server mode no local runtime starts, the main window has no IPC and no launch secret, and an unreachable server opens the window. Inference for locally kept data comes from the person's own provider key; there is no server inference endpoint for local workspaces.

## Copilot on this computer for a server workspace

The Agent Host signs in to the server as a native app (RFC 8252): the person's own browser, PKCE, a one-shot listener on `127.0.0.1:47615/callback`, and only the refresh token kept (0600) in that workspace's directory. The server already pairs devices, so it needs no new code. It does need two things from its operator:

1. A public PKCE client at the auth service for the desktop app, with redirect `http://127.0.0.1:47615/callback`, the scopes the web app uses without `invoice:approve`, and the API audience.
2. `/runtime-config.json` with `apiBaseUrl`, `authIssuerUrl`, `authAudience` and `desktopClientId`. A `server-auth.json` of the same shape in the workspace directory stands in where nothing is published.

A server is trusted with less than the runtime on this computer, so the Agent Host decides two things itself, for every runtime: which calls may run unasked (reading inside picked folders, previewing an import, reading the open page, opening an allowed site, and the screen after an approval in that task; anything else the runtime calls free is refused), and which folders and sites are shared (what the person picked here; a server's list is never adopted).
