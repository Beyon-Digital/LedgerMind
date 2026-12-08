# ADR-0016: Machine-capable Copilot on desktop

Date: 8 December 2026.
Status: accepted by owner direction (planning session of 8 December 2026); implementation in `.kiro/specs/desktop-agent/`. The choices marked "implementer's choice" are for owner review.
Builds on: [ADR-0011](0011-policy-bounded-ai-autonomy.md), which is unchanged. Machine tools never write to the books; every AI write still goes through the governed gate.

## Context

The owner asked for a desktop app whose Copilot can use the person's own machine (browser, screen, mouse and keyboard, files, terminal) to run workflows such as moving accounting data out of other software, and to run them on a schedule.

Today the desktop app is a thin Tauri shell over `ledgermind-local`. Two things make machine tools unsafe to add as things stand:

- `POST /api/v1/local/session` gives a near-full-scope token to any process that can reach the loopback port, with no check.
- Every Copilot tool runs inside the server. Nothing can ask a particular computer to do something and wait for the answer.

## Decision

### 1. The computer that acts is a paired device

- Machine actions run only in `agent-host`, a sidecar process the desktop shell starts. The server never runs them.
- A device is paired by an authenticated person. Pairing returns a random token once; the server stores its SHA-256. A device can be revoked.
- Machine tools are offered only to a run that was started with a valid device proof, by the person who owns that device. They are never offered to REST `tools/invoke`, MCP, web or mobile chat, or triggered agent runs (`agent.run`).
- A run that calls a machine tool parks at `client_tool_pending`, naming the call and the device. The device does the work and posts the result; the run then continues.

### 2. Ask per action

Runs freely:

- listing and reading files inside a folder the person picked;
- reading the page already open in the agent's browser;
- opening a site on the person's allowed list;
- mapping an export file and previewing an import (nothing is written).

Waits for the person every time:

- every shell command;
- every file write;
- every click, key press, typing, scroll or drag, in the browser or on the screen;
- opening a site that is not on the allowed list;
- activating a schedule.

Screen capture asks once per run, then is allowed for the rest of that run (implementer's choice: a capture changes nothing, and asking before each one would double every computer-use step).

A policy set cannot relax any of this. These are floor rules in code.

### 3. Approval happens where web content cannot reach it

- The approval card is drawn by a window bundled with the desktop app, not by the web app and not by any page the agent visits. Only that window can send the shell's agent commands.
- The card shows exactly what will happen: the full command and folder, the file diff, the page element or the window and point on a screenshot, the address to be opened. Hidden and text-reordering characters are shown as their code points, the model's own explanation is short and labelled as its own, and Approve stays off until every scrolling part has been read to the end.
- The action is checked again at the moment it runs: the same file content, the same page and element, the same window.
- The server accepts a result for an approval-needed call only after the approval was recorded, bound to a digest of the call's arguments.
- The agent cannot press its own Approve button: screen input is refused on the LedgerMind app, and the agent's browser cannot reach loopback addresses.

### 4. Audit first

`ai_action_audit` records the request when the run parks (before the device can see it), the person's approval or refusal, and the result. A failed audit write blocks the step.

### 5. Never allowed

- The AI approving, widening or skipping any approval, or changing folder and site permissions.
- The AI registering or activating an automation or schedule. It may draft one; a person activates it.
- The AI deciding an approval, releasing a payment or filing a tax return (ADR-0011 floor and exclusions, unchanged).
- Writing to the books through machine tools. An import is previewed by the agent and committed by a person, through the existing import command.
- Clicking or typing on a view-only site. The default list covers tax-filing portals and common payment sites, and the person can add their bank. This list cannot be complete: the per-action approval is the real control.
- Reading or writing protected paths, even inside a picked folder: the app's own data directory, SSH and GPG keys, cloud and package-manager credentials, keychains, browser profiles and `.env` files.
- Picking the filesystem root or the whole home folder.
- Opening `file:`, `data:`, `javascript:`, loopback or private-network addresses in the agent's browser. Every request the browser makes goes through a local guard that resolves the name and refuses private addresses, so redirects, subresources and public names pointing at this computer are covered too.
- Screen input (mouse and keyboard) into web browsers, terminals, system security settings or password managers. Web pages go through the browser tools, where look-only sites are enforced; commands go through the command tool, which shows them in full.
- Sending the model a picture of the screen except from a capture the person allowed. Screen input returns no picture.

### 6. Local sign-in needs a per-launch secret

- The desktop shell creates a random secret each launch and passes it to `ledgermind-local` and `agent-host` over their stdin. It is never written to disk, put in an environment variable or on a command line.
- `POST /api/v1/local/session` and the pairing flow require it. The session signing key is generated per boot and kept in memory.
- A headless `ledgermind-local` (development, CI, LAN testing) writes its secret to `<data>/launch-secret`, owner-readable only, and removes it on exit.
- MCP access is off by default in the desktop app. When the person turns it on, a separate secret is written to `<data>/mcp-secret`. Tokens from it work on `/mcp` only.

### 7. Schedules

A device schedule is an instruction, a time and a device. Only a person's approval creates or activates one. The local runtime starts due schedules as ordinary runs bound to that device, so every action in them still asks. Scheduled runs are never offered the tool that drafts schedules.

## Limits, stated plainly

- An approved shell command runs with the person's own rights and can reach anything they can. Folder scope bounds the file tools, not commands.
- File contents, page text and screenshots the agent reads are sent to the configured model provider.
- Content read from files, pages and the screen is untrusted. It can try to instruct the model. The controls above, not the model's judgement, are what stop it acting.
- Another program running as the same operating-system user can read the local database files directly. The launch secret protects the app's API, not data at rest.
- macOS requires the person to grant Screen Recording and Accessibility before screen and input tools work.

## Rejected alternatives

- **Running tools in the server process.** It cannot reach a particular person's machine in a hosted deployment, and it puts the approval and the action in the same process as the model loop.
- **A separate model loop inside the sidecar.** It would need its own provider keys and would bypass metering, budgets, audit and the gate.
- **Approving in the web app.** Web content renders model output and user data; an injection there could approve its own action.
- **One approval per task.** Rejected by the owner in favour of asking per action.

## Not authorised by this ADR

Autonomous (unattended) machine actions, payment release, tax filing, new AI write operations, and shipping signed installers.
