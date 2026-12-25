// A backup is a plain tar file, so it can be opened without LedgerMind. It
// starts with `about.json` and ends with `contents.json`, which lists every
// file with its size and SHA-256: a backup that was cut short or changed has no
// matching list and is refused.

import { createHash } from "node:crypto";
import { mkdir, open, type FileHandle } from "node:fs/promises";
import { dirname, join } from "node:path";

const BLOCK = 512;
const CHUNK = 1 << 20;
/** The largest size the header's octal field can hold. */
const OCTAL_LIMIT = 8 ** 11;
export const ABOUT = "about.json";
export const CONTENTS = "contents.json";

export type Contents = Record<string, { size: number; sha256: string }>;

/** The backup cannot be used; the words are shown to the person. */
export class BadBackup extends Error {}

const octal = (value: number, width: number) => value.toString(8).padStart(width - 1, "0") + "\0";

function header(name: Buffer, size: number, type: "0" | "x", time: number): Buffer {
  const block = Buffer.alloc(BLOCK);
  name.copy(block, 0, 0, 100);
  block.write(octal(0o600, 8), 100);
  block.write(octal(0, 8), 108);
  block.write(octal(0, 8), 116);
  block.write(octal(size < OCTAL_LIMIT ? size : 0, 12), 124);
  block.write(octal(time, 12), 136);
  block.write("        ", 148);
  block.write(type, 156);
  block.write("ustar\x0000", 257, "latin1");
  let sum = 0;
  for (const byte of block) sum += byte;
  block.write(`${sum.toString(8).padStart(6, "0")}\0 `, 148);
  return block;
}

/** One `length key=value` record, whose length counts itself. */
function record(key: string, value: string): string {
  const rest = Buffer.byteLength(` ${key}=${value}\n`);
  let length = rest + String(rest).length;
  if (rest + String(length).length !== length) length = rest + String(length).length;
  return `${length} ${key}=${value}\n`;
}

const padding = (size: number) => Buffer.alloc((BLOCK - (size % BLOCK)) % BLOCK);

async function writeAll(file: FileHandle, data: Buffer): Promise<void> {
  let at = 0;
  while (at < data.length) at += (await file.write(data, at)).bytesWritten;
}

export class Writer {
  private readonly file: FileHandle;
  private readonly contents: Contents = {};
  private readonly time = Math.floor(Date.now() / 1000);

  private constructor(file: FileHandle) {
    this.file = file;
  }

  /** Readable by the person alone: it holds their books. */
  static async create(path: string): Promise<Writer> {
    return new Writer(await open(path, "wx", 0o600));
  }

  private async begin(name: string, size: number): Promise<void> {
    const bytes = Buffer.from(name);
    const long = [
      ...(bytes.length > 100 || bytes.length !== name.length ? [record("path", name)] : []),
      ...(size >= OCTAL_LIMIT ? [record("size", String(size))] : []),
    ].join("");
    if (long) {
      const body = Buffer.from(long);
      await writeAll(this.file, header(Buffer.from("extended"), body.length, "x", this.time));
      await writeAll(this.file, body);
      await writeAll(this.file, padding(body.length));
    }
    await writeAll(this.file, header(bytes, size, "0", this.time));
  }

  async text(name: string, text: string): Promise<void> {
    const body = Buffer.from(text);
    await this.begin(name, body.length);
    await writeAll(this.file, body);
    await writeAll(this.file, padding(body.length));
    this.contents[name] = {
      size: body.length,
      sha256: createHash("sha256").update(body).digest("hex"),
    };
  }

  /** Copy a file in. Its size is fixed when it is opened. */
  async copy(name: string, path: string): Promise<number> {
    const source = await open(path, "r");
    try {
      const { size } = await source.stat();
      await this.begin(name, size);
      const hash = createHash("sha256");
      const buffer = Buffer.allocUnsafe(CHUNK);
      let left = size;
      while (left > 0) {
        const { bytesRead } = await source.read(buffer, 0, Math.min(CHUNK, left));
        if (!bytesRead) throw new Error("A file changed while it was being backed up. Try again.");
        const part = buffer.subarray(0, bytesRead);
        hash.update(part);
        await writeAll(this.file, part);
        left -= bytesRead;
      }
      await writeAll(this.file, padding(size));
      this.contents[name] = { size, sha256: hash.digest("hex") };
      return size;
    } finally {
      await source.close();
    }
  }

  /** Write the list, and make sure all of it is on the disk. */
  async finish(): Promise<void> {
    await this.text(CONTENTS, JSON.stringify({ files: this.contents }));
    await writeAll(this.file, Buffer.alloc(2 * BLOCK));
    await this.file.sync();
    await this.file.close();
  }

  async abandon(): Promise<void> {
    await this.file.close().catch(() => undefined);
  }
}

export interface Entry {
  name: string;
  size: number;
  chunks: () => AsyncGenerator<Buffer>;
}

const damaged = () => new BadBackup("This backup is damaged or incomplete.");
const foreign = () => new BadBackup("This is not a LedgerMind backup.");

async function readExactly(file: FileHandle, position: number, size: number): Promise<Buffer> {
  const buffer = Buffer.alloc(size);
  let at = 0;
  while (at < size) {
    const { bytesRead } = await file.read(buffer, at, size - at, position + at);
    if (!bytesRead) throw damaged();
    at += bytesRead;
  }
  return buffer;
}

const number = (field: Buffer) => {
  const text = field
    .toString("latin1")
    .replace(/[\0 ]+$/, "")
    .trim();
  if (!/^[0-7]*$/.test(text)) throw damaged();
  return text ? parseInt(text, 8) : 0;
};

function extended(body: Buffer): { path?: string; size?: number } {
  const found: { path?: string; size?: number } = {};
  let at = 0;
  while (at < body.length) {
    const space = body.indexOf(0x20, at);
    const length = Number(body.subarray(at, space).toString("latin1"));
    if (space < 0 || !Number.isSafeInteger(length) || length < 5 || at + length > body.length)
      throw damaged();
    const text = body.subarray(space + 1, at + length - 1).toString("utf8");
    const equals = text.indexOf("=");
    const [key, value] = [text.slice(0, equals), text.slice(equals + 1)];
    if (key === "path") found.path = value;
    if (key === "size") {
      if (!/^\d+$/.test(value)) throw damaged();
      found.size = Number(value);
    }
    at += length;
  }
  return found;
}

/** Where an entry may go. Anything else, such as a path that climbs out of the
 * folder or a name Windows reads as something else, makes the backup foreign. */
export function allowed(name: string): boolean {
  if (
    /^(about\.json|contents\.json|ai-records-key|books\/(global_catalog|tenant_pool)\.dump)$/.test(
      name,
    )
  )
    return true;
  if (!name.startsWith("media/") || name.length > 1024) return false;
  return name.split("/").every(
    (part) =>
      part !== "" &&
      part !== "." &&
      part !== ".." &&
      // eslint-disable-next-line no-control-regex
      !/[\\:*?"<>|\0-\x1f]/.test(part) &&
      !/[. ]$/.test(part),
  );
}

/** Every entry, in order. Only plain files are allowed. */
export async function* entries(path: string): AsyncGenerator<Entry> {
  const file = await open(path, "r");
  try {
    const { size: total } = await file.stat();
    if (total < 2 * BLOCK) throw foreign();
    let at = 0;
    let next: { path?: string; size?: number } = {};
    for (;;) {
      if (at + BLOCK > total) throw damaged();
      const block = await readExactly(file, at, BLOCK);
      if (block.every((byte) => byte === 0)) return;
      if (block.toString("latin1", 257, 262) !== "ustar") throw at === 0 ? foreign() : damaged();
      const stated = number(block.subarray(148, 156));
      const sum = block.reduce((s, byte, i) => s + (i >= 148 && i < 156 ? 32 : byte), 0);
      if (stated !== sum) throw damaged();
      const type = String.fromCharCode(block[156]!);
      const size = next.size ?? number(block.subarray(124, 136));
      const start = at + BLOCK;
      if (start + size > total) throw damaged();
      at = start + size + padding(size).length;
      if (type === "x") {
        if (size > CHUNK) throw damaged();
        next = extended(await readExactly(file, start, size));
        continue;
      }
      const end = block.indexOf(0);
      const name = next.path ?? block.toString("utf8", 0, end < 0 || end > 100 ? 100 : end);
      next = {};
      if (type !== "0" || !allowed(name)) throw foreign();
      yield {
        name,
        size,
        chunks: async function* () {
          for (let done = 0; done < size; done += CHUNK)
            yield await readExactly(file, start + done, Math.min(CHUNK, size - done));
        },
      };
    }
  } finally {
    await file.close();
  }
}

/** Read the whole backup once. Returns its first file and its list, after
 * every file has matched the list and the list has matched every file. */
export async function verify(path: string): Promise<{ about: unknown; contents: Contents }> {
  const seen: Contents = {};
  let about: unknown;
  let contents: Contents | null = null;
  for await (const entry of entries(path)) {
    if (contents || Object.hasOwn(seen, entry.name)) throw damaged();
    if (!Object.keys(seen).length && entry.name !== ABOUT) throw foreign();
    const small = entry.name === ABOUT || entry.name === CONTENTS;
    if (small && entry.size > 256 * CHUNK) throw damaged();
    const hash = createHash("sha256");
    const kept: Buffer[] = [];
    for await (const chunk of entry.chunks()) {
      hash.update(chunk);
      if (small) kept.push(chunk);
    }
    if (entry.name === CONTENTS) contents = (parse(kept) as { files?: Contents }).files ?? {};
    else seen[entry.name] = { size: entry.size, sha256: hash.digest("hex") };
    if (entry.name === ABOUT) about = parse(kept);
  }
  if (!contents || Object.keys(contents).length !== Object.keys(seen).length) throw damaged();
  for (const [name, { size, sha256 }] of Object.entries(seen)) {
    const listed = Object.hasOwn(contents, name) ? contents[name] : undefined;
    if (listed?.size !== size || listed.sha256 !== sha256) throw damaged();
  }
  return { about, contents };
}

function parse(chunks: Buffer[]): unknown {
  try {
    return JSON.parse(Buffer.concat(chunks).toString("utf8")) as unknown;
  } catch {
    throw damaged();
  }
}

/** Write a verified backup's files under `folder`, checking them again on the
 * way: the file could have been swapped since it was verified. */
export async function unpack(path: string, folder: string, contents: Contents): Promise<void> {
  let count = 0;
  for await (const entry of entries(path)) {
    if (entry.name === CONTENTS) continue;
    const target = join(folder, ...entry.name.split("/"));
    await mkdir(dirname(target), { recursive: true });
    const file = await open(target, "wx", 0o600);
    const hash = createHash("sha256");
    try {
      for await (const chunk of entry.chunks()) {
        hash.update(chunk);
        await writeAll(file, chunk);
      }
      await file.sync();
    } finally {
      await file.close();
    }
    if (contents[entry.name]?.sha256 !== hash.digest("hex")) throw damaged();
    count += 1;
  }
  if (count !== Object.keys(contents).length) throw damaged();
}
