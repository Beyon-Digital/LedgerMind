import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { chmod, mkdir, mkdtemp, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import { EARLIER, forgetEarlier, INCOMING, recover, remove, swap } from "../swap.ts";

let dir = "";
beforeEach(async () => {
  dir = await mkdtemp(join(tmpdir(), "lm-swap-"));
});
afterEach(() => rm(dir, { recursive: true, force: true }));

async function books(folder: string, mark: string, key: boolean): Promise<void> {
  await mkdir(join(folder, "pg", "data"), { recursive: true });
  await mkdir(join(folder, "media"), { recursive: true });
  await writeFile(join(folder, "pg", "data", "mark"), mark);
  await writeFile(join(folder, "media", "bill"), mark);
  await writeFile(join(folder, "pg-credentials.json"), mark);
  if (key) await writeFile(join(folder, "ai-records-key"), mark);
}

/** Which books a folder holds; throws when they are mixed. */
async function which(folder: string): Promise<string> {
  const marks = await Promise.all(
    ["pg/data/mark", "media/bill", "pg-credentials.json", "ai-records-key"].map((path) =>
      readFile(join(folder, path), "utf8").catch(() => null),
    ),
  );
  const [first, ...rest] = marks;
  assert.ok(first && rest.slice(0, 2).every((mark) => mark === first), `mixed: ${marks}`);
  assert.ok(marks[3] === null || marks[3] === first, `another key: ${marks}`);
  return first;
}

test("the restored books take the place, and the earlier ones are kept", async () => {
  await books(dir, "old", true);
  await books(join(dir, INCOMING), "new", true);
  await writeFile(join(dir, "workspaces.json"), "{}");
  await swap(dir, INCOMING);
  assert.equal(await which(dir), "new");
  assert.equal(await which(join(dir, EARLIER)), "old");
  assert.ok(!existsSync(join(dir, INCOMING)));

  // And back again, with nothing lost.
  await swap(dir, EARLIER);
  assert.equal(await which(dir), "old");
  assert.equal(await which(join(dir, EARLIER)), "new");
  await forgetEarlier(dir);
  assert.deepEqual((await readdir(dir)).sort(), [
    "ai-records-key",
    "media",
    "pg",
    "pg-credentials.json",
    "workspaces.json",
  ]);
});

test("a restore into an empty workspace leaves no earlier books", async () => {
  await books(join(dir, INCOMING), "new", true);
  await swap(dir, INCOMING);
  assert.equal(await which(dir), "new");
  assert.ok(!existsSync(join(dir, EARLIER)));
});

test("a stop or a failure at any step leaves one whole set of books", async () => {
  const seen = new Set<string>();
  for (const [oldKey, newKey] of [
    [true, true],
    [false, true],
    [true, false],
  ] as const) {
    const set = async (at: string) => {
      await books(at, "old", oldKey);
      await books(join(at, INCOMING), "new", newKey);
      await books(join(at, EARLIER), "older", true);
    };
    const steps: string[] = [];
    const whole = join(dir, `whole-${oldKey}-${newKey}`);
    await set(whole);
    await swap(whole, INCOMING, (step) => steps.push(step));
    assert.ok(steps.length >= 9, String(steps));

    for (const stop of steps)
      for (const how of ["stops", "fails"]) {
        const name = `${how} at ${stop}, key ${oldKey} to ${newKey}`;
        const at = join(dir, name.replace(/\W+/g, "-"));
        await set(at);
        await new Promise<void>((resolve) => {
          const step = (step: string) => {
            if (step !== stop) return undefined;
            if (how === "fails") throw new Error("disk full");
            resolve();
            // The power goes: this never comes back, and nothing after it runs.
            return new Promise(() => undefined);
          };
          swap(at, INCOMING, step).catch(() => resolve());
        });
        await recover(at);
        const swapped = stop === "tidy";
        assert.equal(await which(at), swapped ? "new" : "old", name);
        assert.equal(await which(join(at, EARLIER)), swapped ? "old" : "older", name);
        assert.ok(!existsSync(join(at, "books-swap.json")), name);
        assert.ok(!existsSync(join(at, "leaving-books")), name);
        assert.equal(await recover(at), "nothing");
        seen.add(name);
      }
  }
  assert.ok(seen.size >= 54, String(seen.size));
});

test("a power cut in the middle is put back from the journal alone", async () => {
  // What is on disk after `pg` left and nothing else moved.
  await books(dir, "old", false);
  await books(join(dir, INCOMING), "new", true);
  await mkdir(join(dir, "leaving-books"));
  const { rename } = await import("node:fs/promises");
  for (const part of ["pg", "media", "pg-credentials.json"])
    await rename(join(dir, part), join(dir, "leaving-books", part));
  await rename(join(dir, INCOMING, "pg"), join(dir, "pg"));
  await rename(join(dir, INCOMING, "ai-records-key"), join(dir, "ai-records-key"));
  await writeFile(
    join(dir, "books-swap.json"),
    JSON.stringify({
      stage: "moving",
      from: INCOMING,
      had: ["pg", "media", "pg-credentials.json"],
    }),
  );
  assert.equal(await recover(dir), "put_back");
  assert.equal(await which(dir), "old");
  assert.ok(!existsSync(join(dir, "ai-records-key")), "the other books' key went with them");
});

test("leftovers that cannot be deleted spoil neither the swap nor the next start", async () => {
  await books(dir, "old", true);
  await books(join(dir, INCOMING), "new", true);
  await books(join(dir, EARLIER), "older", true);
  const stuck = join(dir, EARLIER, "media");
  await chmod(stuck, 0o500);
  try {
    await swap(dir, INCOMING);
    assert.equal(await which(dir), "new");
    assert.equal(await recover(dir, true), "untidy");
    assert.equal(await which(dir), "new");
    // The replaced books wait there: another swap may not begin over them.
    await books(join(dir, INCOMING), "newest", true);
    await assert.rejects(swap(dir, INCOMING));
    assert.equal(await which(join(dir, "leaving-books")), "old");
    assert.equal(await which(dir), "new");
  } finally {
    await chmod(stuck, 0o700).catch(() => undefined);
  }
  assert.equal(await recover(dir, true), "finished");
  assert.equal(await which(join(dir, EARLIER)), "old");
});

test("a stop after a put back was tidied keeps the books it replaced", async () => {
  await books(dir, "current", true);
  await books(join(dir, EARLIER), "older", true);
  await swap(dir, EARLIER);
  // All done but deleting the journal.
  await writeFile(
    join(dir, "books-swap.json"),
    JSON.stringify({ stage: "moved", from: EARLIER, had: ["pg", "media"] }),
  );
  assert.equal(await recover(dir, true), "finished");
  assert.equal(await which(dir), "older");
  assert.equal(await which(join(dir, EARLIER)), "current");
});

test("a removal that cannot finish leaves no books to open, and the next one does", async () => {
  const other = join(dir, "workspaces", "local-1");
  for (const [at, first] of [
    [dir, true],
    [other, false],
  ] as const) {
    await books(at, "old", true);
    await mkdir(join(at, "media", "2026"));
    await writeFile(join(at, "media", "2026", "bill"), "old");
    await chmod(join(at, "media", "2026"), 0o500);
    await assert.rejects(remove(at, first));
    assert.ok(!existsSync(join(at, "pg")));
    assert.ok(!existsSync(join(at, "media")));
    // New books begun in the meantime belong to nobody's removal.
    const around = first ? dir : join(dir, "workspaces");
    const [left] = (await readdir(around)).filter((name) => name.startsWith("removing-"));
    await chmod(join(around, left!, "media", "2026"), 0o700);
    await books(at, "again", true);
    await remove(at, first);
    assert.ok(!(await readdir(around)).some((name) => name.startsWith("removing-")));
  }
});

test("open books are never moved or deleted", async () => {
  await books(dir, "old", true);
  await books(join(dir, INCOMING), "new", true);
  await writeFile(join(dir, "pg/data/postmaster.pid"), `${process.pid}\n${dir}/pg/data\n1\n5555\n`);
  await assert.rejects(swap(dir, INCOMING), /Close the books/);
  await assert.rejects(remove(dir, true), /Close the books/);
  assert.equal(await which(dir), "old");
});

test("removing takes the workspace and nothing of the app's", async () => {
  await books(dir, "old", true);
  const other = join(dir, "workspaces", "local-1");
  await books(other, "other", true);
  for (const name of ["workspaces.json", "cloud-session.json", "agent-device.json", "notes.txt"])
    await writeFile(join(dir, name), "{}");
  await remove(dir, true);
  assert.deepEqual((await readdir(dir)).sort(), ["notes.txt", "workspaces", "workspaces.json"]);
  assert.equal(await which(other), "other");

  await assert.rejects(remove(dir, false), /not a workspace folder/);
  await remove(other, false);
  assert.deepEqual(await readdir(join(dir, "workspaces")), []);
});
