// The desktop shell's sidecar. The first line on stdin starts it (origin, launch
// secret, data directory); then one JSON request per line, answered on stdout,
// with state published as it changes. The secret is never in argv or env, so
// nothing the agent spawns can inherit it.

import { createInterface } from "node:readline";
import { homedir } from "node:os";
import { join } from "node:path";
import { CoreClient } from "./api.ts";
import { Host } from "./host.ts";
import { Browser, cliExec } from "./tools/browser.ts";
import { startGuardProxy, type Guard } from "./tools/proxy.ts";
import { driverFor } from "./tools/computer.ts";
import { dispatch, parseStart } from "./protocol.ts";

const write = (value: unknown) => process.stdout.write(`${JSON.stringify(value)}\n`);

let host: Host | null = null;
const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });

lines.on("line", (line) => {
  if (!host) {
    try {
      host = boot(line);
    } catch (error) {
      write({ event: "fatal", data: error instanceof Error ? error.message : String(error) });
      process.exit(2);
    }
    return;
  }
  void dispatch(host, line).then((reply) => reply && write(reply));
});

// The shell closed the pipe: it is quitting.
lines.on("close", () => {
  void (host?.dispose() ?? Promise.resolve()).finally(() => process.exit(0));
});

function boot(line: string): Host {
  const start = parseStart(line);
  const workDir = join(start.dataDir, "agent-work");
  const rules = { home: homedir(), dataDir: start.dataDir, platform: process.platform };
  let current: Host | null = null;
  let guard: Promise<Guard> | null = null;
  const browser = new Browser(
    cliExec(start.agentBrowser, workDir),
    workDir,
    () => current?.viewOnlySites() ?? [],
    async () => (await (guard ??= startGuardProxy())).url,
  );
  const created = new Host({
    api: new CoreClient(start.origin, start.launchSecret),
    rules,
    browser,
    screen: driverFor(process.platform, workDir),
    publish: (snapshot) => write({ event: "state", data: snapshot }),
    signal: (event) => write({ event }),
  });
  current = created;
  void created.start();
  return created;
}
