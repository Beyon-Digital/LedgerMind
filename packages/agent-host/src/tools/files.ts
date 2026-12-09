// File tools. Every path has already been scoped by `policy/paths`.

import { createHash, randomBytes } from "node:crypto";
import { open, readdir, readFile, rename, rm, stat } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

export const MAX_ENTRIES = 500;
/** One page of a file is what the model can be shown in one result. */
export const DEFAULT_READ_BYTES = 24_000;
export const MAX_READ_BYTES = 65_536;
/** The largest file a change can be shown for. */
const MAX_DIFF_BYTES = 400 * 1024;
const MAX_DIFF_LINES = 4_000;

function codeOf(error: unknown): string | undefined {
  return (error as NodeJS.ErrnoException | undefined)?.code;
}

export async function listFiles(path: string) {
  const entries = await readdir(path, { withFileTypes: true }).catch((error: unknown) => {
    switch (codeOf(error)) {
      case "ENOENT":
        throw new Error(
          "No folder at that path. Use machine_list_files on its parent folder to see what is there.",
        );
      case "ENOTDIR":
        throw new Error("That is a file, not a folder. Use machine_read_file to read it.");
      case "EACCES":
      case "EPERM":
        throw new Error("This computer does not let LedgerMind open that folder.");
      default:
        throw error;
    }
  });
  entries.sort((a, b) => a.name.localeCompare(b.name));
  const listed = await Promise.all(
    entries.slice(0, MAX_ENTRIES).map(async (entry) => {
      const kind = entry.isDirectory() ? "folder" : entry.isSymbolicLink() ? "link" : "file";
      const size =
        kind === "file" ? (await stat(join(path, entry.name)).catch(() => null))?.size : undefined;
      return { name: entry.name, kind, ...(size === undefined ? {} : { bytes: size }) };
    }),
  );
  return {
    folder: path,
    entries: listed,
    truncated: entries.length > MAX_ENTRIES,
    total_entries: entries.length,
  };
}

/** Text only: a file with NUL bytes (after a UTF-16 BOM is honoured) is refused. */
export function decodeText(bytes: Buffer): string | null {
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe)
    return bytes.subarray(2).toString("utf16le");
  if (bytes.length >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) {
    const units = Buffer.from(bytes.subarray(2, 2 + ((bytes.length - 2) & ~1)));
    return units.swap16().toString("utf16le");
  }
  if (bytes.includes(0)) return null;
  return bytes.toString("utf8").replace(/^\uFEFF/, "");
}

export interface ReadPage {
  path: string;
  /** Where this page really starts: a request inside a character moves to the next whole one. */
  offset: number;
  bytes_read: number;
  size: number;
  truncated: boolean;
  /** Present when more of the file remains: ask for this offset next. */
  next_offset?: number;
  content: string;
}

const isContinuation = (byte: number) => (byte & 0xc0) === 0x80;

function binaryError(path: string, size: number): Error {
  return new Error(
    `${basename(path)} (${size.toLocaleString("en-US")} bytes) looks like a binary file, not text ` +
      "- for example a dBase .DBF/.DBT file, an image or an archive - so it cannot be read as text. " +
      "machine_run_command can inspect it after the person approves, for example `file <path>`, " +
      "`xxd -l 256 <path>` or a short python3 script.",
  );
}

/** Mostly control characters: a binary file that happens to have no zero byte. */
function looksBinary(bytes: Buffer): boolean {
  if (bytes.length === 0) return false;
  let odd = 0;
  for (const byte of bytes) {
    if (
      byte === 0 ||
      (byte < 0x20 &&
        byte !== 0x09 &&
        byte !== 0x0a &&
        byte !== 0x0d &&
        byte !== 0x0c &&
        byte !== 0x1b)
    )
      odd++;
  }
  return odd > 0 && (bytes.includes(0) || odd / bytes.length > 0.1);
}

/** One page of a text file. A page never starts or ends inside a character,
 * whatever the file's size, and a file that is not text is refused in words
 * that say what to do instead. */
export async function readTextFile(
  path: string,
  page: { offset?: number; length?: number } = {},
): Promise<ReadPage> {
  const length = Math.min(
    Math.max(Math.floor(page.length ?? DEFAULT_READ_BYTES), 1),
    MAX_READ_BYTES,
  );
  const asked = Math.max(Math.floor(page.offset ?? 0), 0);
  const handle = await open(path, "r").catch((error: unknown) => {
    switch (codeOf(error)) {
      case "ENOENT":
        throw new Error(
          "No file at that path. Use machine_list_files on its folder to see what is there.",
        );
      case "EACCES":
      case "EPERM":
        throw new Error("This computer does not let LedgerMind open that file.");
      default:
        throw error;
    }
  });
  try {
    const info = await handle.stat();
    if (info.isDirectory())
      throw new Error(
        "That is a folder, not a file. Use machine_list_files to see what is inside.",
      );
    if (!info.isFile()) throw new Error("That is not a file.");
    const size = info.size;
    const head = Buffer.alloc(Math.min(2, size));
    await handle.read(head, 0, head.length, 0);
    const bom = head.length === 2 ? (head[0]! << 8) | head[1]! : 0;
    const wide = bom === 0xfffe ? "le" : bom === 0xfeff ? "be" : null;
    return wide
      ? await readWide(handle, path, size, asked, length, wide)
      : await readNarrow(handle, path, size, asked, length);
  } finally {
    await handle.close();
  }
}

type Handle = Awaited<ReturnType<typeof open>>;

async function readNarrow(
  handle: Handle,
  path: string,
  size: number,
  asked: number,
  length: number,
): Promise<ReadPage> {
  if (asked >= size) {
    return { path, offset: size, bytes_read: 0, size, truncated: false, content: "" };
  }
  // Four extra bytes either side let the page move to whole characters.
  const lead = Math.min(asked, 3);
  const from = asked - lead;
  const want = lead + length + 4;
  const buffer = Buffer.alloc(Math.min(want, size - from));
  const { bytesRead } = await handle.read(buffer, 0, buffer.length, from);
  const bytes = buffer.subarray(0, bytesRead);
  let start = lead;
  if (asked > 0)
    while (start < bytes.length && start < lead + 3 && isContinuation(bytes[start]!)) start++;
  // A request inside a character starts at the next whole one.
  let end = Math.min(start + length, bytes.length);
  if (from + end < size) {
    const more = () => end < bytes.length && isContinuation(bytes[end]!);
    while (end > start && more()) end--;
    // A page too short to hold one character still moves forward by one.
    if (end === start) {
      end = Math.min(start + 1, bytes.length);
      while (end < bytes.length && isContinuation(bytes[end]!)) end++;
    }
  }
  const slice = bytes.subarray(start, end);
  if (looksBinary(slice)) throw binaryError(path, size);
  const text = slice.toString("utf8");
  const at = from + start;
  const next = at + slice.length;
  return {
    path,
    offset: at,
    bytes_read: slice.length,
    size,
    truncated: next < size,
    ...(next < size ? { next_offset: next } : {}),
    content: at === 0 ? text.replace(/^\uFEFF/, "") : text,
  };
}

async function readWide(
  handle: Handle,
  path: string,
  size: number,
  asked: number,
  length: number,
  order: "le" | "be",
): Promise<ReadPage> {
  // Two bytes to a unit, after the two-byte mark.
  let start = Math.max(asked + (asked % 2), 2);
  if (start >= size) {
    return {
      path,
      offset: Math.min(start, size),
      bytes_read: 0,
      size,
      truncated: false,
      content: "",
    };
  }
  const buffer = Buffer.alloc(Math.min(length - (length % 2) + 4, size - start));
  const { bytesRead } = await handle.read(buffer, 0, buffer.length, start);
  const units = Buffer.from(buffer.subarray(0, bytesRead - (bytesRead % 2)));
  if (order === "be") units.swap16();
  const unit = (i: number) => units.readUInt16LE(i);
  let from = 0;
  // A page cannot begin on the second half of a pair.
  if (start > 2 && units.length >= 2 && unit(0) >= 0xdc00 && unit(0) <= 0xdfff) from = 2;
  let to = Math.min(from + Math.max(length - (length % 2), 2), units.length);
  if (start + to < size && to - from >= 4 && unit(to - 2) >= 0xd800 && unit(to - 2) <= 0xdbff)
    to -= 2;
  start += from;
  const slice = units.subarray(from, to);
  const next = start + slice.length;
  return {
    path,
    offset: start,
    bytes_read: slice.length,
    size,
    truncated: next < size,
    ...(next < size ? { next_offset: next } : {}),
    content: slice.toString("utf16le"),
  };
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
  const text = current.length > MAX_DIFF_BYTES ? null : decodeText(current);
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
