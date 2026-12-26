// The workspace's own Postgres: the one the local runtime keeps in the data
// folder. When the runtime is running its server is used as it is; when it is
// not, the server is started for the job and stopped after it.

import { execFile, spawn } from "node:child_process";
import { readdir, readFile, stat } from "node:fs/promises";
import { createServer, type AddressInfo } from "node:net";
import { join } from "node:path";
import { guarded } from "./giveup.ts";

export const DATABASES = ["global_catalog", "tenant_pool"] as const;

export interface Server {
  bin: string;
  port: number;
  user: string;
  password: string;
}

const exists = (path: string) =>
  stat(path).then(
    () => true,
    () => false,
  );
const program = (bin: string, name: string) =>
  join(bin, process.platform === "win32" ? `${name}.exe` : name);

/** The programs of the newest installed version. */
export async function programs(dataDir: string): Promise<string> {
  const install = join(dataDir, "pg", "install");
  const versions = (await readdir(install).catch(() => []))
    .filter((name) => /^\d+(\.\d+)*$/.test(name))
    .sort((a, b) => a.localeCompare(b, "en", { numeric: true }));
  for (const version of versions.reverse()) {
    const bin = join(install, version, "bin");
    if (await exists(program(bin, "pg_ctl"))) {
      // The archive a developer build downloads has the server and nothing else.
      if (!(await exists(program(bin, "pg_dump"))))
        throw new Error("This build of LedgerMind has no backup tools.");
      return bin;
    }
  }
  throw new Error("There are no books in this workspace yet.");
}

/** Run one of the programs. The password goes in its environment, never on a
 * command line that other programs can read. */
export function run(
  server: Pick<Server, "bin"> & Partial<Server>,
  name: string,
  args: string[],
): Promise<string> {
  return new Promise((resolve, reject) => {
    execFile(
      program(server.bin, name),
      args,
      {
        maxBuffer: 64 << 20,
        windowsHide: true,
        env: {
          ...process.env,
          PGPASSWORD: server.password ?? "",
          PGUSER: server.user ?? "",
          PGHOST: "127.0.0.1",
          PGPORT: String(server.port ?? ""),
          PGCONNECT_TIMEOUT: "15",
          LC_ALL: "C",
          PGCLIENTENCODING: "UTF8",
        },
      },
      (error, stdout, stderr) => {
        if (!error) resolve(stdout);
        else reject(new Error(`${name}: ${stderr.trim().slice(-2000) || error.message}`));
      },
    );
  });
}

export const query = (server: Server, database: string, sql: string) =>
  run(server, "psql", ["-X", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-d", database, "-c", sql]).then(
    (text) => text.trim(),
  );

const alive = (pid: number) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
};

/** The port of the server that is running on this data folder, if one is. */
export async function runningPort(dataDir: string): Promise<number | null> {
  const lines = (
    await readFile(join(dataDir, "pg", "data", "postmaster.pid"), "utf8").catch(() => "")
  ).split(/\r?\n/);
  const pid = Number(lines[0]);
  const port = Number(lines[3]);
  return pid > 0 && port > 0 && alive(pid) ? port : null;
}

async function credentials(dataDir: string): Promise<{ user: string; password: string }> {
  const raw = await readFile(join(dataDir, "pg-credentials.json"), "utf8");
  const { username, password } = JSON.parse(raw) as {
    username: string;
    password: string;
  };
  return { user: username, password };
}

export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const probe = createServer();
    probe.once("error", reject);
    probe.listen(0, "127.0.0.1", () => {
      const { port } = probe.address() as AddressInfo;
      probe.close(() => resolve(port));
    });
  });
}

/** `pg_ctl`, whose server outlives it: nothing may wait on the pipes it keeps. */
function control(bin: string, args: string[]): Promise<boolean> {
  return new Promise((resolve) => {
    spawn(program(bin, "pg_ctl"), args, {
      stdio: "ignore",
      windowsHide: true,
      // An app opened from the Dock has no locale, and some builds of the server
      // do not start without one. The books keep the locale they were made with.
      env: { ...process.env, LC_ALL: "C" },
    })
      .on("error", () => resolve(false))
      .on("exit", (code) => resolve(code === 0));
  });
}

export async function withServer<T>(
  dataDir: string,
  work: (server: Server) => Promise<T>,
): Promise<T> {
  const bin = await programs(dataDir);
  const { user, password } = await credentials(dataDir);
  const running = await runningPort(dataDir);
  if (running) return work({ bin, user, password, port: running });

  const data = join(dataDir, "pg", "data");
  const log = join(dataDir, "pg", "books.log");
  const port = await freePort();
  // A workspace has hundreds of tables, and one dump holds a lock on each.
  const options = [
    `-p ${port}`,
    "-c listen_addresses=127.0.0.1",
    "-c unix_socket_directories=",
    "-c max_locks_per_transaction=2048",
  ].join(" ");
  let starting: Promise<boolean> | null = null;
  const stop = async () => {
    // Asked to stop while it is still starting: only a server that is up can be.
    if (starting && (await starting))
      await control(bin, ["stop", "-w", "-t", "60", "-D", data, "-m", "fast"]);
  };
  return guarded(stop, async () => {
    starting = control(bin, [
      ...["start", "-w", "-t", "60", "-D", data],
      ...["-l", log, "-o", options],
    ]);
    if (!(await starting)) {
      const tail = (await readFile(log, "utf8").catch(() => "")).trim().split("\n").slice(-3);
      throw new Error(`The books could not be opened. ${tail.join(" ")}`.trim());
    }
    try {
      return await work({ bin, user, password, port });
    } finally {
      await stop();
    }
  });
}

/** The major version of a program, such as 18. */
export async function major(bin: string): Promise<number> {
  const text = await run({ bin }, "pg_dump", ["--version"]);
  return Number(/(\d+)(?:\.\d+)?/.exec(text)?.[1] ?? 0);
}
