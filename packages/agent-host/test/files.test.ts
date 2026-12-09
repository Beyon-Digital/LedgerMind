import assert from "node:assert/strict";
import { mkdir, mkdtemp, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { prepare, type Environment } from "../src/executor.ts";
import {
  DEFAULT_READ_BYTES,
  listFiles,
  MAX_ENTRIES,
  MAX_READ_BYTES,
  readTextFile,
} from "../src/tools/files.ts";

async function world() {
  const root = await realpath(await mkdtemp(join(tmpdir(), "lm-files-")));
  const home = join(root, "home");
  const books = join(home, "Books");
  const outside = join(home, "Private");
  await mkdir(books, { recursive: true });
  await mkdir(outside, { recursive: true });
  await mkdir(join(home, "data"));
  await writeFile(join(outside, "secret.txt"), "private");
  await symlink(outside, join(books, "escape"));
  await symlink(join(outside, "secret.txt"), join(books, "link.txt"));
  const env = {
    folders: () => [books],
    rules: { home, dataDir: join(home, "data"), platform: process.platform },
  } as unknown as Environment;
  return { root, books, outside, env, done: () => rm(root, { recursive: true, force: true }) };
}

/** What the model is handed for one read, through the same path the app uses. */
async function readThroughTool(env: Environment, args: Record<string, unknown>) {
  const prepared = await prepare(env, "machine_read_file", args);
  return (await prepared.run(new AbortController().signal)).result as Record<string, unknown>;
}

test("the paging limits are what the model can be shown", () => {
  assert.equal(DEFAULT_READ_BYTES, 24_000);
  assert.equal(MAX_READ_BYTES, 65_536);
});

test("a small file is read whole, with where it ends", async (t) => {
  const w = await world();
  t.after(w.done);
  const file = join(w.books, "a.txt");
  await writeFile(file, "hello\nworld\n");
  const read = await readTextFile(file);
  assert.deepEqual(read, {
    path: file,
    offset: 0,
    bytes_read: 12,
    size: 12,
    truncated: false,
    content: "hello\nworld\n",
  });
  assert.equal("next_offset" in read, false);
});

test("an empty file reads as empty text", async (t) => {
  const w = await world();
  t.after(w.done);
  const file = join(w.books, "empty.txt");
  await writeFile(file, "");
  const read = await readTextFile(file);
  assert.equal(read.content, "");
  assert.equal(read.size, 0);
  assert.equal(read.truncated, false);
});

test("a big file is read in pages that join back into the file", async (t) => {
  const w = await world();
  t.after(w.done);
  const file = join(w.books, "big.txt");
  // 3 MB of lines with two- and three-byte characters, so pages meet characters mid-way.
  const line = "Zoho invoice № 1234 — Müller & Söhne, ₹5,00,000 → 日本語のテスト\n";
  const original = line.repeat(Math.ceil((3 * 1024 * 1024) / Buffer.byteLength(line)));
  await writeFile(file, original);
  const size = Buffer.byteLength(original);
  assert.ok(size > 3 * 1024 * 1024);

  let text = "";
  let offset = 0;
  let pages = 0;
  for (;;) {
    const page = await readTextFile(file, { offset, length: 50_001 });
    assert.equal(page.offset, offset, "a page starts where it was asked to");
    assert.equal(page.size, size);
    assert.ok(!page.content.includes("�"), "no character is split between pages");
    assert.equal(page.bytes_read, Buffer.byteLength(page.content));
    text += page.content;
    pages++;
    if (page.next_offset === undefined) {
      assert.equal(page.truncated, false);
      break;
    }
    assert.equal(page.truncated, true);
    assert.equal(page.next_offset, offset + page.bytes_read);
    assert.ok(page.next_offset > offset, "every page moves forward");
    offset = page.next_offset;
    assert.ok(pages < 1000);
  }
  assert.equal(text, original);
  assert.ok(pages > 50);
});

test("the first page is the default size and a longer request is clamped", async (t) => {
  const w = await world();
  t.after(w.done);
  const file = join(w.books, "lines.txt");
  await writeFile(file, "x".repeat(200_000));
  const first = await readTextFile(file);
  assert.equal(first.bytes_read, DEFAULT_READ_BYTES);
  assert.equal(first.next_offset, DEFAULT_READ_BYTES);
  const clamped = await readTextFile(file, { length: 10_000_000 });
  assert.equal(clamped.bytes_read, MAX_READ_BYTES);
  const tiny = await readTextFile(file, { offset: 199_990, length: 1_000 });
  assert.equal(tiny.bytes_read, 10);
  assert.equal(tiny.truncated, false);
  const past = await readTextFile(file, { offset: 5_000_000 });
  assert.equal(past.content, "");
  assert.equal(past.truncated, false);
});

test("a request that lands inside a character starts at the next whole one", async (t) => {
  const w = await world();
  t.after(w.done);
  const file = join(w.books, "yen.txt");
  await writeFile(file, "a₹b₹c");
  const read = await readTextFile(file, { offset: 2 });
  assert.equal(read.content, "b₹c");
  assert.equal(read.offset, 4, "it says where it really started");
});

test("UTF-16 files with a byte-order mark are read in whole units", async (t) => {
  const w = await world();
  t.after(w.done);
  const text = "Ledger — ₹ 😀 total\n".repeat(40);
  const le = join(w.books, "le.txt");
  await writeFile(le, Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(text, "utf16le")]));
  assert.equal((await readTextFile(le)).content, text);
  let joined = "";
  let offset = 0;
  for (;;) {
    const page = await readTextFile(le, { offset, length: 101 });
    assert.ok(!page.content.includes("�"));
    joined += page.content;
    if (page.next_offset === undefined) break;
    offset = page.next_offset;
  }
  assert.equal(joined, text, "pages of a UTF-16 file join back too");

  const be = join(w.books, "be.txt");
  await writeFile(
    be,
    Buffer.concat([Buffer.from([0xfe, 0xff]), Buffer.from(text, "utf16le").swap16()]),
  );
  assert.equal((await readTextFile(be)).content, text);
});

test("a binary file is refused with words the model can act on", async (t) => {
  const w = await world();
  t.after(w.done);
  const file = join(w.books, "AS22AVAT.DBT");
  await writeFile(
    file,
    Buffer.concat([Buffer.from([0x03, 0x7e, 0x0c, 0x09, 0x00, 0x01]), Buffer.alloc(5_000)]),
  );
  const failure = readTextFile(file);
  await assert.rejects(failure, (error: Error) => {
    assert.match(error.message, /AS22AVAT\.DBT/);
    assert.match(error.message, /5,006 bytes|5006 bytes/);
    assert.match(error.message, /binary/i);
    assert.match(error.message, /machine_run_command/);
    assert.match(error.message, /xxd|file |python3/);
    return true;
  });
});

test("a missing file, a folder and a bad request each say what to do", async (t) => {
  const w = await world();
  t.after(w.done);
  await assert.rejects(
    readTextFile(join(w.books, "nope.txt")),
    /No file at that path.*machine_list_files/,
  );
  await assert.rejects(readTextFile(w.books), /folder.*machine_list_files/i);
  await assert.rejects(listFiles(join(w.books, "nope")), /No folder at that path/);
  await writeFile(join(w.books, "f.txt"), "x");
  await assert.rejects(listFiles(join(w.books, "f.txt")), /file, not a folder.*machine_read_file/i);
});

test("listing says when it cut the list and how many there were", async (t) => {
  const w = await world();
  t.after(w.done);
  const many = join(w.books, "many");
  await mkdir(many);
  await Promise.all(
    Array.from({ length: MAX_ENTRIES + 20 }, (_, i) => writeFile(join(many, `f${i}.txt`), "")),
  );
  const listed = await listFiles(many);
  assert.equal(listed.entries.length, MAX_ENTRIES);
  assert.equal(listed.truncated, true);
  assert.equal(listed.total_entries, MAX_ENTRIES + 20);
  const small = await listFiles(w.books);
  assert.equal(small.truncated, false);
  assert.equal(small.total_entries, small.entries.length);
});

test("reads outside the picked folders, through ..  or a symlink, are refused", async (t) => {
  const w = await world();
  t.after(w.done);
  await writeFile(join(w.books, "ok.txt"), "fine");
  const ok = await readThroughTool(w.env, { path: join(w.books, "ok.txt") });
  assert.equal(ok.untrusted_file_content, "fine");
  for (const path of [
    join(w.outside, "secret.txt"),
    join(w.books, "..", "Private", "secret.txt"),
    join(w.books, "escape", "secret.txt"),
    join(w.books, "link.txt"),
    "/etc/passwd",
  ]) {
    await assert.rejects(readThroughTool(w.env, { path }), /outside the folders you picked/, path);
  }
  await assert.rejects(
    prepare(w.env, "machine_list_files", { path: join(w.books, "escape") }),
    /outside the folders you picked/,
  );
});

test("the tool result keeps where the page is before the text, and bad paging is refused", async (t) => {
  const w = await world();
  t.after(w.done);
  const file = join(w.books, "p.txt");
  await writeFile(file, "0123456789".repeat(5_000));
  const result = await readThroughTool(w.env, { path: file, offset: 100, length: 1_000 });
  assert.deepEqual(Object.keys(result), [
    "path",
    "offset",
    "bytes_read",
    "size",
    "truncated",
    "next_offset",
    "untrusted_file_content",
  ]);
  assert.equal(result.offset, 100);
  assert.equal(result.next_offset, 1_100);
  for (const bad of [
    { offset: -1 },
    { offset: 1.5 },
    { length: 0 },
    { length: "9" },
    { offset: "0" },
  ]) {
    await assert.rejects(
      readThroughTool(w.env, { path: file, ...bad }),
      /offset|length/,
      JSON.stringify(bad),
    );
  }
});
