// What the desktop shell runs to back up, restore, export or remove a
// workspace's books: one JSON request on stdin, progress and one answer on
// stdout. If the shell goes away, the pipe closes and the work is given up,
// except a swap, which is quick and is finished.

import { createInterface } from "node:readline";
import { backup, inspect } from "./backup.ts";
import { exportBooks } from "./export.ts";
import { giveUp } from "./giveup.ts";
import { prepare } from "./restore.ts";
import { EARLIER, forgetEarlier, INCOMING, recover, remove, swap } from "./swap.ts";

type Request = Record<string, unknown> & { op?: string };

const write = (value: unknown) =>
  new Promise<void>((done) => process.stdout.write(`${JSON.stringify(value)}\n`, () => done()));
const progress = (step: string) => void write({ progress: step });

const text = (request: Request, key: string): string => {
  const value = request[key];
  if (typeof value !== "string" || !value) throw new Error(`${key} is required.`);
  return value;
};

const OPS: Record<string, (r: Request) => Promise<unknown>> = {
  backup: (r) =>
    backup({
      dataDir: text(r, "dataDir"),
      file: text(r, "file"),
      workspace: text(r, "workspace"),
      app: text(r, "app"),
      includeKey: r.includeKey === true,
      progress,
    }),
  inspect: async (r) => ({
    about: (await inspect(text(r, "file"), text(r, "app"))).about,
  }),
  prepare: (r) =>
    prepare({
      dataDir: text(r, "dataDir"),
      file: text(r, "file"),
      runtime: text(r, "runtime"),
      app: text(r, "app"),
      progress,
    }),
  putInPlace: (r) => swap(text(r, "dataDir"), INCOMING),
  putBack: (r) => swap(text(r, "dataDir"), EARLIER),
  recover: (r) => recover(text(r, "dataDir"), true),
  forgetEarlier: (r) => forgetEarlier(text(r, "dataDir")),
  export: (r) =>
    exportBooks({
      dataDir: text(r, "dataDir"),
      into: text(r, "into"),
      name: text(r, "workspace"),
      progress,
    }),
  remove: (r) => remove(text(r, "dataDir"), r.first === true),
};

/** Renames only: stopping halfway would leave more to do than finishing. */
const FINISHES = new Set(["putInPlace", "putBack", "recover", "forgetEarlier", "remove"]);

let busy: string | null = null;
/** Nobody is left to answer; the undoing ends the process. */
let gone = false;
const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
lines.on("line", (line) => {
  if (busy) return;
  void (async () => {
    try {
      const request = JSON.parse(line) as Request;
      const op = typeof request.op === "string" && Object.hasOwn(OPS, request.op) ? request.op : "";
      if (!op) throw new Error("Unknown request.");
      busy = op;
      await write({ ok: true, result: (await OPS[op]!(request)) ?? null });
    } catch (error) {
      await write({
        ok: false,
        error: error instanceof Error ? error.message : String(error),
      });
    }
    if (!gone) process.exit(0);
  })();
});
lines.on("close", () => {
  if (!busy || FINISHES.has(busy)) return;
  gone = true;
  void giveUp().finally(() => process.exit(1));
});
