// File tools. Every path has already been scoped by `policy/paths`.

import { createHash, randomBytes } from "node:crypto";
import { open, readdir, readFile, rename, rm, stat } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

export const MAX_ENTRIES = 500;
export const MAX_READ_BYTES = 100 * 1024;
const MAX_DIFF_LINES = 4_000;

export async function listFiles(path: string) {
  const entries = await readdir(path, { withFileTypes: true });
  entries.sort((a, b) => a.name.localeCompare(b.name));
  const listed = await Promise.all(
    entries.slice(0, MAX_ENTRIES).map(async (entry) => {
      const kind = entry.isDirectory() ? "folder" : entry.isSymbolicLink() ? "link" : "file";
      const size =
        kind === "file" ? (await stat(join(path, entry.name)).catch(() => null))?.size : undefined;
      return { name: entry.name, kind, ...(size === undefined ? {} : { bytes: size }) };
    }),
  );
  return { folder: path, entries: listed, truncated: entries.length > MAX_ENTRIES };
}

/** Text only: a file with NUL bytes (after a UTF-16 BOM is honoured) is refused. */
export function decodeText(bytes: Buffer): string | null {
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe)
    return bytes.subarray(2).toString("utf16le");
  if (bytes.includes(0)) return null;
  return bytes.toString("utf8").replace(/^\uFEFF/, "");
}

export async function readTextFile(path: string) {
  const handle = await open(path, "r");
  try {
    const info = await handle.stat();
    if (!info.isFile()) throw new Error("That is not a file.");
    const buffer = Buffer.alloc(Math.min(info.size, MAX_READ_BYTES));
    const { bytesRead } = await handle.read(buffer, 0, buffer.length, 0);
    const text = decodeText(buffer.subarray(0, bytesRead));
    if (text === null) throw new Error("That file is not text.");
    return { path, content: text, truncated: info.size > MAX_READ_BYTES };
  } finally {
    await handle.close();
  }
}

export interface DiffLine {
  kind: "same" | "add" | "remove";
  text: string;
}

/** A line diff by longest common subsequence. Large files fall back to
 * "everything replaced", which is still exactly what will happen. */
export function diffLines(before: string, after: string): DiffLine[] {
  const a = before === "" ? [] : before.split("\n");
  const b = after === "" ? [] : after.split("\n");
  const replaced = (): DiffLine[] => [
    ...a.map((text): DiffLine => ({ kind: "remove", text })),
    ...b.map((text): DiffLine => ({ kind: "add", text })),
  ];
  if (a.length > MAX_DIFF_LINES || b.length > MAX_DIFF_LINES) return replaced();
  const width = b.length + 1;
  const table = new Uint16Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      table[i * width + j] =
        a[i] === b[j]
          ? table[(i + 1) * width + j + 1]! + 1
          : Math.max(table[(i + 1) * width + j]!, table[i * width + j + 1]!);
    }
  }
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      out.push({ kind: "same", text: a[i]! });
      i++;
      j++;
    } else if (
      j < b.length &&
      (i >= a.length || table[i * width + j + 1]! >= table[(i + 1) * width + j]!)
    ) {
      out.push({ kind: "add", text: b[j++]! });
    } else {
      out.push({ kind: "remove", text: a[i++]! });
    }
  }
  return out;
}

const digest = (bytes: Buffer) => createHash("sha256").update(bytes).digest("hex");

export interface WritePlan {
  path: string;
  exists: boolean;
  /** Digest of the file the person is shown, or null for a new file. */
  before: string | null;
  diff: DiffLine[];
}

export async function planWrite(path: string, content: string): Promise<WritePlan> {
  const current = await readFile(path).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (current === null) return { path, exists: false, before: null, diff: diffLines("", content) };
  const text = current.length > MAX_READ_BYTES * 4 ? null : decodeText(current);
  if (text === null)
    throw new Error(`${basename(path)} is not a text file the agent can show a change for.`);
  return { path, exists: true, before: digest(current), diff: diffLines(text, content) };
}

/** Write only if the file is still what the person was shown. */
export async function applyWrite(plan: WritePlan, content: string) {
  const current = await readFile(plan.path).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if ((current === null ? null : digest(current)) !== plan.before) {
    throw new Error("The file changed after you reviewed it. Nothing was written.");
  }
  const temporary = join(dirname(plan.path), `.ledgermind-${randomBytes(6).toString("hex")}.tmp`);
  try {
    const mode = current === null ? 0o644 : (await stat(plan.path)).mode & 0o777;
    const handle = await open(temporary, "wx", mode);
    try {
      await handle.writeFile(content, "utf8");
    } finally {
      await handle.close();
    }
    await rename(temporary, plan.path);
  } finally {
    await rm(temporary, { force: true });
  }
  return { path: plan.path, bytes: Buffer.byteLength(content), created: !plan.exists };
}
