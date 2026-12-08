import assert from "node:assert/strict";
import { mkdtemp, readdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { applyWrite, diffLines, listFiles, planWrite, readTextFile } from "../src/tools/files.ts";
import { commandEnv, runCommand } from "../src/tools/terminal.ts";

async function folder() {
  const dir = await realpath(await mkdtemp(join(tmpdir(), "lm-tools-")));
  return { dir, done: () => rm(dir, { recursive: true, force: true }) };
}

test("a write shows the change and refuses a file that moved on", async (t) => {
  const { dir, done } = await folder();
  t.after(done);
  const file = join(dir, "a.txt");
  await writeFile(file, "one\ntwo\nthree");
  const plan = await planWrite(file, "one\n2\nthree");
  assert.deepEqual(
    plan.diff.filter((l) => l.kind === "same").map((l) => l.text),
    ["one", "three"],
  );
  assert.deepEqual(
    plan.diff
      .filter((l) => l.kind !== "same")
      .map((l) => l.text)
      .sort(),
    ["2", "two"],
  );
  await writeFile(file, "someone else");
  await assert.rejects(applyWrite(plan, "one\n2\nthree"), /changed after you reviewed/);
  assert.equal(await readFile(file, "utf8"), "someone else");

  const fresh = await planWrite(join(dir, "new.txt"), "hello");
  assert.equal(fresh.exists, false);
  await applyWrite(fresh, "hello");
  assert.equal(await readFile(join(dir, "new.txt"), "utf8"), "hello");
  assert.deepEqual((await readdir(dir)).sort(), ["a.txt", "new.txt"], "no temporary file is left");
});

test("diff covers every line of both sides", () => {
  const diff = diffLines("a\nb\nc", "b\nc\nd");
  assert.equal(
    diff
      .filter((l) => l.kind !== "add")
      .map((l) => l.text)
      .join(),
    "a,b,c",
  );
  assert.equal(
    diff
      .filter((l) => l.kind !== "remove")
      .map((l) => l.text)
      .join(),
    "b,c,d",
  );
});

test("listing and reading stay textual", async (t) => {
  const { dir, done } = await folder();
  t.after(done);
  await writeFile(join(dir, "bin"), Buffer.from([1, 0, 2]));
  await writeFile(
    join(dir, "utf16.xml"),
    Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from("<a/>", "utf16le")]),
  );
  assert.deepEqual(
    (await listFiles(dir)).entries.map((e) => e.name),
    ["bin", "utf16.xml"],
  );
  assert.equal((await readTextFile(join(dir, "utf16.xml"))).content, "<a/>");
  await assert.rejects(readTextFile(join(dir, "bin")), /not text/);
});

test(
  "commands get no secrets, are time limited and can be stopped",
  { skip: process.platform === "win32" },
  async (t) => {
    const { dir, done } = await folder();
    t.after(done);
    const env = {
      PATH: "/usr/bin:/bin",
      HOME: dir,
      JWT_SIGNING_SECRET: "s",
      AZURE_OPENAI_API_KEY: "k",
      LEDGERMIND_LAUNCH: "l",
    };
    assert.deepEqual(Object.keys(commandEnv(env, "darwin")).sort(), ["HOME", "PATH", "TERM"]);
    const printed = await runCommand("pwd; env", dir, { env });
    assert.equal(printed.exit_code, 0);
    assert.match(printed.stdout, new RegExp(dir));
    assert.doesNotMatch(printed.stdout, /SECRET|API_KEY|LAUNCH/);

    const slow = await runCommand("sleep 5", dir, { timeoutMs: 100 });
    assert.equal(slow.timed_out, true);

    const abort = new AbortController();
    setTimeout(() => abort.abort(), 100);
    const started = Date.now();
    const stopped = await runCommand('sh -c "sleep 5" ; echo after', dir, { signal: abort.signal });
    assert.equal(stopped.stopped, true);
    assert.ok(Date.now() - started < 3_000, "the whole process group was killed");

    const noisy = await runCommand("yes | head -c 200000", dir);
    assert.equal(noisy.truncated, true);
    assert.ok(noisy.stdout.length <= 32 * 1024);
  },
);
