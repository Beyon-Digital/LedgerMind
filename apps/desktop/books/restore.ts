// Preparing a restore. All of it happens in a folder of its own, beside the
// books in use: they are not touched until the restored ones have been opened
// by the app's own runtime.

import { spawn, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import { copyFile, mkdir, readFile, rename, rm } from "node:fs/promises";
import { join } from "node:path";
import { BadBackup, unpack } from "./archive.ts";
import { inspect, keyId, KEY_FILE, type About, type Progress } from "./backup.ts";
import { guarded } from "./giveup.ts";
import { DATABASES, major, query, run, withServer, type Server } from "./postgres.ts";
import { INCOMING, recover } from "./swap.ts";

const BOOT_MS = 180_000;
const STOP_MS = 60_000;

/** What became of the records of AI calls. `unreadable`: the books are whole,
 * but nothing on this computer opens those records. */
export type Records = "readable" | "unreadable" | "none";

function exited(child: ChildProcess, ms: number): Promise<boolean> {
  if (child.exitCode !== null || child.signalCode !== null) return Promise.resolve(true);
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), ms);
    child.once("exit", () => {
      clearTimeout(timer);
      resolve(true);
    });
  });
}

/** Start the app's runtime on a folder, wait until it serves, and close it. */
export async function openOnce(
  runtime: string,
  dataDir: string,
  check: (origin: string, secret: string) => Promise<void> = () => Promise.resolve(),
): Promise<void> {
  const secret = randomBytes(32).toString("hex");
  // Not the person's sign-in, nor their choices for new books.
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([name]) =>
        !/^LEDGERMIND_(CLOUD|AUTH|GMAIL|WORKSPACE|DATA_DIR|SESSION|LOCAL_PORT)/.test(name),
    ),
  );
  const child = spawn(runtime, ["--data-dir", dataDir, "--port", "0"], {
    stdio: ["pipe", "ignore", "pipe"],
    windowsHide: true,
    env: { ...env, LEDGERMIND_PARENT_STDIN: "1", LEDGERMIND_LAUNCH_STDIN: "1" },
  });
  let said = "";
  child.stderr!.on("data", (part: Buffer) => (said = (said + part.toString()).slice(-4000)));
  child.stdin!.on("error", () => undefined);
  let missing = false;
  child.once("error", () => (missing = true));
  child.stdin!.write(`${secret}\n`);
  try {
    const until = Date.now() + BOOT_MS;
    let origin: string | null = null;
    while (!origin) {
      if (missing || child.exitCode !== null || child.signalCode !== null || Date.now() > until)
        throw new Error(`The books could not be opened. ${lastLine(said)}`.trim());
      const found = await readFile(join(dataDir, "server.json"), "utf8")
        .then((raw) => JSON.parse(raw) as { pid: number; origin: string })
        .catch(() => null);
      if (found && found.pid === child.pid) origin = found.origin;
      else await new Promise((resolve) => setTimeout(resolve, 150));
    }
    await check(origin, secret);
  } finally {
    child.stdin!.end();
    if (!(await exited(child, STOP_MS))) {
      child.kill("SIGKILL");
      await exited(child, 5_000);
    }
  }
}

const lastLine = (text: string) =>
  text
    .trim()
    .split("\n")
    .filter((line) => /failed|error/i.test(line))
    .slice(-1)
    .join("");

/** The restored books answer as the app would ask them. */
async function answers(origin: string, secret: string): Promise<void> {
  const session = await fetch(`${origin}/api/v1/local/session`, {
    method: "POST",
    headers: { "x-ledgermind-launch": secret },
    signal: AbortSignal.timeout(30_000),
  });
  const { token } = (await session.json()) as { token?: string };
  const list = await fetch(`${origin}/api/v1/local/workspaces`, {
    headers: { authorization: `Bearer ${token ?? ""}` },
    signal: AbortSignal.timeout(30_000),
  });
  const body = (await list.json().catch(() => ({}))) as {
    workspaces?: unknown[];
  };
  if (!session.ok || !list.ok || !body.workspaces?.length)
    throw new Error("The restored books did not open.");
}

async function load(server: Server, folder: string): Promise<void> {
  for (const name of DATABASES) {
    await query(server, "postgres", `DROP DATABASE IF EXISTS ${name} WITH (FORCE)`);
    await query(server, "postgres", `CREATE DATABASE ${name} TEMPLATE template0`);
    await run(server, "pg_restore", [
      "-w",
      "--exit-on-error",
      "--no-owner",
      "-d",
      name,
      join(folder, "books", `${name}.dump`),
    ]);
  }
}

/** Without its key a stored data key opens nothing, and the app refuses every AI
 * call rather than go on unrecorded. Those keys go, so new records can start;
 * the old records stay in the books, closed. */
async function dropKeys(server: Server): Promise<boolean> {
  const table = "global_catalog.ai_record_keys";
  if (!(await query(server, "global_catalog", `SELECT to_regclass('${table}')`))) return false;
  const gone = await query(
    server,
    "global_catalog",
    `WITH gone AS (DELETE FROM ${table} RETURNING 1) SELECT count(*) FROM gone`,
  );
  return Number(gone) > 0;
}

export async function prepare(options: {
  dataDir: string;
  file: string;
  runtime: string;
  app: string;
  progress?: Progress;
}): Promise<{ about: About; records: Records }> {
  const { dataDir, file, runtime, app, progress = () => undefined } = options;
  progress("checking");
  await recover(dataDir);
  const { about, contents } = await inspect(file, app);
  const incoming = join(dataDir, INCOMING);
  const unpacked = join(incoming, "unpacked");
  await rm(incoming, { recursive: true, force: true });
  await mkdir(unpacked, { recursive: true, mode: 0o700 });
  const tidy = () => rm(incoming, { recursive: true, force: true });
  return guarded(tidy, async () => {
    try {
      progress("files");
      await unpack(file, unpacked, contents);
      progress("books");
      // The runtime makes the empty database itself, so its settings, its
      // password and its version are exactly the ones it expects to find.
      await openOnce(runtime, incoming);

      let records: Records = about.ai_records_key === "none" ? "none" : "readable";
      const keys = join(incoming, KEY_FILE);
      if (about.ai_records_key === "included") {
        await rm(keys, { force: true });
        await rename(join(unpacked, KEY_FILE), keys);
      } else if (records === "readable" && (await keyId(dataDir)) === about.ai_records_key_id) {
        // Left out of the file, but this computer still has it.
        await rm(keys, { force: true });
        await copyFile(join(dataDir, KEY_FILE), keys);
      } else if (records === "readable") records = "unreadable";

      await withServer(incoming, async (server) => {
        if (about.postgres > (await major(server.bin)))
          throw new BadBackup("This backup was made by a newer LedgerMind. Update the app first.");
        await load(server, unpacked);
        if (records === "unreadable" && !(await dropKeys(server))) records = "none";
      });
      await rm(join(incoming, "media"), { recursive: true, force: true });
      await rename(join(unpacked, "media"), join(incoming, "media")).catch(
        async (error: NodeJS.ErrnoException) => {
          if (error.code !== "ENOENT") throw error;
          await mkdir(join(incoming, "media"));
        },
      );
      await rm(unpacked, { recursive: true, force: true });

      // The real test: the app opens them, bringing an older backup up to date.
      progress("checking");
      await openOnce(runtime, incoming, answers);
      return { about, records };
    } catch (error) {
      await tidy();
      throw error;
    }
  });
}
