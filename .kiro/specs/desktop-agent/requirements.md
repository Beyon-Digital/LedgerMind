# Requirements Document

## Introduction

The desktop app's Copilot can use the person's computer (files, terminal, browser, screen) to run workflows such as bringing contacts over from other accounting software, on demand or on a schedule. The governing decisions are [ADR-0016](../../../docs/finance-os/adr/0016-machine-capable-copilot-on-desktop.md) and [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md).

## Glossary

- **Shell**: the Tauri app in `apps/desktop`.
- **Runtime**: `ledgermind-local`, the loopback server the shell starts.
- **Agent_Host**: the Node sidecar in `packages/agent-host` that executes machine tools.
- **Agent_Window**: the window bundled with the shell that shows the run and the approval cards.
- **Device**: a paired computer, with its own token and folder and site permissions.
- **Client_Call**: one machine tool call waiting on, or done by, a Device.
- **Launch_Secret**: a random value made by the Shell for one launch.

## Requirements

### Requirement 1: Local sign-in needs the launch secret

1. WHEN `POST /api/v1/local/session` arrives without the Launch_Secret THEN the Runtime SHALL answer 401 and issue no token.
2. WHEN the Shell starts the Runtime THEN the Launch_Secret SHALL travel over stdin and SHALL NOT be written to disk, an environment variable or a command line.
3. WHEN the Runtime has no parent that supplies a secret THEN it SHALL write one to `<data>/launch-secret` readable only by its owner and SHALL remove it on exit.
4. The Runtime SHALL generate the session signing key at each boot and SHALL NOT persist it.
5. WHEN a local-only route is requested with a `Host` header that is not a loopback name THEN the Runtime SHALL refuse it.
6. WHILE MCP access is off THEN the Runtime SHALL write no MCP secret and SHALL issue no MCP token.
7. An MCP token SHALL be accepted on `/mcp` and SHALL NOT be accepted on any other route.

### Requirement 2: Device pairing

1. WHEN an authenticated person with `copilot:write` pairs a Device THEN the Runtime SHALL return a token once and store only its SHA-256.
2. WHEN a Device is revoked THEN its token SHALL stop working and its open Client_Calls SHALL be refused.
3. Device routes SHALL require both the person's session and the Device's token, and SHALL only reach that person's own Device.
4. Folder and site permissions SHALL be changed only with that Device's token.

### Requirement 3: Client-executed tools

1. Machine tools SHALL be offered only to a chat run started with a valid Device proof, in `analyze` or `act` mode.
2. Machine tools SHALL NOT appear in REST `tools/invoke`, MCP, triggered runs or any run without a Device.
3. Tools that change something (write, command, click, type, key, schedule) SHALL be offered only in `act` mode.
4. WHEN the model calls a machine tool THEN the run SHALL park at `client_tool_pending` with one Client_Call naming the Device, and no later call from the same turn SHALL be dispatched.
5. WHEN the Device posts a result THEN the run SHALL continue with that result, and with the screenshot when one was returned.
6. WHEN a run is cancelled THEN its open Client_Calls SHALL be cancelled and no result for them SHALL be accepted.
7. WHEN a Client_Call is not answered before it expires THEN the run SHALL continue, told either that the device did not respond or, if the action was approved, that its outcome is unknown.

### Requirement 4: Approval per action

1. Each Client_Call SHALL be classed by the server as `free` or `ask` from the tool, its arguments and the Device's permissions.
2. WHEN a Client_Call is classed `ask` THEN the server SHALL refuse a result until the person's approval is recorded for the same arguments.
3. The request, the approval or refusal and the result SHALL each be written to `ai_action_audit`; a failed audit write SHALL block the step.
4. The Agent_Window SHALL show the exact command, diff, target or address, with hidden characters made visible, and SHALL NOT enable Approve until all of it has been in view.
5. Only the Agent_Window SHALL be able to send commands to the Agent_Host.

### Requirement 5: Files and terminal

1. The Agent_Host SHALL read and write only inside picked folders, after resolving symlinks.
2. Protected paths SHALL be refused even inside a picked folder.
3. The filesystem root and the home folder SHALL be refused as picked folders.
4. Commands SHALL run with a working directory inside a picked folder, a minimal environment holding no secrets, a time limit and an output limit.
5. WHEN the person stops a run THEN a command in progress SHALL be killed.

### Requirement 6: Browser and screen

1. The browser tools SHALL use Vercel Labs `agent-browser`; the screen tools SHALL use the Vercel AI SDK computer-use action vocabulary.
2. The browser SHALL refuse `file:`, `data:`, `javascript:`, loopback and private-network addresses.
3. Click, typing and key actions SHALL be refused on a view-only site.
4. Screen input SHALL be refused on LedgerMind, web browsers, terminals, security settings and password managers, judged by the window the input would reach.
5. Screen input SHALL be refused when that window is not the one the card named.
6. Every request of the agent's browser SHALL be refused when any address of its host is loopback, private or link-local.
7. A screenshot SHALL reach the model only from a screen capture call.

### Requirement 7: Import playbooks

1. Playbooks SHALL exist for contact exports from Tally, QuickBooks, Xero and Zoho Books, mapped to the existing party import rows.
2. A preview SHALL write nothing and SHALL show what would be created, updated, skipped as duplicate and rejected.
3. Only a person's action SHALL commit an import, through `commercial.party.import_rows`.
4. Money and dates SHALL stay text through mapping; no binary float SHALL be used.

### Requirement 8: Device schedules

1. The AI MAY draft a schedule; only a person's approval SHALL create or activate it.
2. The local Runtime SHALL start a due active schedule once, as a run bound to its Device.
3. A scheduled run SHALL NOT be offered the schedule drafting tool.
4. A person SHALL be able to pause, resume and delete a schedule.

### Requirement 9: Desktop experience

1. The Agent_Window SHALL show a live step timeline, screenshots, approval cards with one Approve and one Deny, and a Stop button while a run is live.
2. Every control SHALL carry a visible text label or an accessible name; status SHALL NOT be shown by colour alone.
3. Money SHALL NOT animate, and reduced motion SHALL be respected.
