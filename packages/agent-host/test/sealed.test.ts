import assert from "node:assert/strict";
import { copyFile, mkdtemp, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { type TestContext } from "node:test";
import { parseStart } from "../src/protocol.ts";
import { parseKey, readSaved, writeSaved } from "../src/sealed.ts";

const key = Buffer.alloc(32, 1);
const saved = '{"refresh":"a-refresh-value"}';

async function folder(t: TestContext): Promise<string> {
  const dir = await mkdtemp(join(tmpdir(), "lm-sealed-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

test("a sealed sign-in opens with its key, under its own name only", async (t) => {
  const dir = await folder(t);
  const file = join(dir, "server-session.json");
  await writeSaved(file, saved, key);
  assert.ok(!(await readFile(file, "utf8")).includes("a-refresh-value"));
  assert.equal((await stat(file)).mode & 0o777, 0o600);
  assert.equal(await readSaved(file, key), saved);
  assert.equal(await readSaved(file, Buffer.alloc(32, 2)), null);
  assert.equal(await readSaved(file, null), null);
  await copyFile(file, join(dir, "other.json"));
  assert.equal(await readSaved(join(dir, "other.json"), key), null);
  assert.equal(await readSaved(join(dir, "missing.json"), key), null);
});

test("an earlier version's file is sealed when it is first read", async (t) => {
  const file = join(await folder(t), "server-session.json");
  await writeFile(file, saved);
  assert.equal(await readSaved(file, null), saved);
  assert.equal(await readFile(file, "utf8"), saved, "no key, no change");
  assert.equal(await readSaved(file, key), saved);
  const first = await readFile(file, "utf8");
  assert.ok(!first.includes("a-refresh-value"));
  assert.equal(await readSaved(file, key), saved);
  assert.equal(await readFile(file, "utf8"), first, "moved once");
  assert.deepEqual(await readdir(join(file, "..")), ["server-session.json"]);
});

test("a damaged file is no sign-in, not a failure", async (t) => {
  const file = join(await folder(t), "server-session.json");
  for (const text of ["", "{", '{"sealed":1}', '{"sealed":1,"nonce":"AA==","data":"AA=="}']) {
    await writeFile(file, text);
    assert.equal(await readSaved(file, key), null, text);
  }
});

test("the shell's first line carries the key, or none", () => {
  const start = (sessionKey: unknown) =>
    parseStart(
      JSON.stringify({
        ...{ type: "start", dataDir: "/d", agentBrowser: "/b", server: "https://a.example" },
        sessionKey,
      }),
    ).sessionKey;
  assert.deepEqual(start(key.toString("base64")), key);
  assert.equal(start(null), null);
  assert.equal(start("c2hvcnQ="), null);
  assert.equal(parseKey(undefined), null);
});
