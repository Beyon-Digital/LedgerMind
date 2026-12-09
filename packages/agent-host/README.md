# @finops/agent-host

The sidecar that does the machine work for the desktop Copilot
([ADR-0016](../../docs/finance-os/adr/0016-machine-capable-copilot-on-desktop.md)).
The model loop stays in `apps/core`; this process is a client of the local
runtime that runs one approved machine tool call at a time.

- Started by the Tauri shell. First stdin line:
  `{"type":"start","origin","launchSecret","dataDir","agentBrowser"}`, then
  `{"id","method","params"}` requests; replies and `{"event":...}` on stdout.
- `src/policy/` path and address rules; `src/tools/` files, terminal,
  [`agent-browser`](https://github.com/vercel-labs/agent-browser) and the
  Vercel AI SDK computer-use tool; `src/imports/` the Tally, QuickBooks, Xero
  and Zoho Books contact playbooks.

```bash
npm -w @finops/agent-host test
```

```bash
npm -w @finops/agent-host run build
```
