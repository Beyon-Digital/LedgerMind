import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, truncate, writeFile, open } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import { allowed, BadBackup, unpack, verify, Writer } from "../archive.ts";
import { inspect } from "../backup.ts";

let dir = "";
beforeEach(async () => {
  dir = await mkdtemp(join(tmpdir(), "lm-archive-"));
});
afterEach(() => rm(dir, { recursive: true, force: true }));

const long = `media/${"folder-with-a-long-name/".repeat(8)}ünïcode bill.pdf`;

async function sample(about: object = { hello: 1 }): Promise<string> {
  const file = join(dir, "sample.lmbackup");
  await writeFile(join(dir, "bill"), Buffer.alloc(1_500_000, 7));
  const writer = await Writer.create(file);
  await writer.text("about.json", JSON.stringify(about));
  await writer.text("books/global_catalog.dump", "catalog");
  await writer.text("books/tenant_pool.dump", "");
  await writer.copy(long, join(dir, "bill"));
  await writer.finish();
  return file;
}

test("what goes in comes out, long names and all", async () => {
  const file = await sample();
  const { about, contents } = await verify(file);
  assert.deepEqual(about, { hello: 1 });
  await unpack(file, join(dir, "out"), contents);
  assert.deepEqual(await readFile(join(dir, "out", long)), Buffer.alloc(1_500_000, 7));
  assert.equal(await readFile(join(dir, "out/books/tenant_pool.dump"), "utf8"), "");
});

test("any tar program opens it", async () => {
  const listed = execFileSync("tar", ["-tf", await sample()], {
    env: { ...process.env, LC_ALL: "en_US.UTF-8" },
  });
  assert.equal(listed.toString().trim().split("\n").length, 5);
});

test("a cut, changed or foreign file is refused", async () => {
  const file = await sample();
  const whole = (await readFile(file)).length;
  for (const size of [whole - 1024, whole - 4000, 900_000, 512]) {
    const cut = join(dir, `cut-${size}`);
    await writeFile(cut, await readFile(file));
    await truncate(cut, size);
    await assert.rejects(verify(cut), BadBackup, String(size));
  }
  const handle = await open(file, "r+");
  await handle.write(Buffer.from([8]), 0, 1, 1_000_000);
  await handle.close();
  await assert.rejects(verify(file), /damaged/);

  const other = join(dir, "other");
  await writeFile(other, Buffer.alloc(4096, 65));
  await assert.rejects(verify(other), /not a LedgerMind backup/);
  await writeFile(other, "");
  await assert.rejects(verify(other), /not a LedgerMind backup/);
});

test("a file swapped after it was checked is refused", async () => {
  const file = await sample();
  const { contents } = await verify(file);
  await rm(file);
  await sample({ hello: 2 });
  await assert.rejects(unpack(file, join(dir, "out"), contents), /damaged/);
});

test("entries stay inside the folder", () => {
  for (const good of ["about.json", "ai-records-key", "media/a/b.pdf", "books/tenant_pool.dump"])
    assert.ok(allowed(good), good);
  for (const bad of [
    "../x",
    "media/../../x",
    "/media/x",
    "media//x",
    "media/..\\x",
    "media/C:x",
    "media/x.",
    "books/other.dump",
    "pg/data/postgresql.conf",
    "media/",
    "",
  ])
    assert.ok(!allowed(bad), bad);
});

test("a tar holding a link or another name is refused", async () => {
  const foreign = join(dir, "foreign.tar");
  await writeFile(join(dir, "evil"), "x");
  execFileSync("tar", ["--format=ustar", "-cf", foreign, "-C", dir, "evil"]);
  await assert.rejects(verify(foreign), /not a LedgerMind backup/);
});

test("a backup from a newer app, or without books, is refused in words", async () => {
  const about = {
    format: 1,
    app: "0.1.0",
    made_at: "2026-12-25T00:00:00Z",
    workspace: "Shop",
    postgres: 18,
    ai_records_key: "none",
    ai_records_key_id: null,
  };
  assert.equal((await inspect(await sample(about), "0.1.0")).about.workspace, "Shop");
  for (const [change, words] of [
    [{ app: "0.2.0" }, /newer LedgerMind/],
    [{ format: 2 }, /newer LedgerMind/],
    [{ ai_records_key: "included" }, /damaged/],
    [{ made_at: "soon" }, /not a LedgerMind backup/],
  ] as const) {
    await rm(join(dir, "sample.lmbackup"));
    await assert.rejects(inspect(await sample({ ...about, ...change }), "0.1.9"), words);
  }
});
