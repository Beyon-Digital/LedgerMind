// The whole way round against a real Postgres. Skipped where there is none:
// name one with TEST_PG_BIN, or have `initdb` on the PATH.

import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { copyFile, mkdir, mkdtemp, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { after, before, test } from "node:test";
import { backup } from "../backup.ts";
import { exportBooks } from "../export.ts";
import { query, runningPort, withServer } from "../postgres.ts";
import { openOnce, prepare } from "../restore.ts";
import { EARLIER, INCOMING, swap } from "../swap.ts";

const bin =
  process.env.TEST_PG_BIN ??
  (process.env.PATH ?? "").split(delimiter).find((dir) => existsSync(join(dir, "initdb")));
const usable = Boolean(bin) && process.platform !== "win32";
const skip = usable ? false : "no Postgres programs here";
const runtime = join(import.meta.dirname, "fake-runtime.mjs");
const app = "0.1.0";

let root = "";
let home = "";
let kept = "";
let bare = "";

const inBooks = (dir: string, database: string, sql: string) =>
  withServer(dir, (server) => query(server, database, sql));
const mark = (dir: string) =>
  inBooks(
    dir,
    "tenant_pool",
    "SELECT string_agg(description, ',') FROM tenant_local.book_journals",
  );
const keysIn = (dir: string) =>
  inBooks(dir, "global_catalog", "SELECT count(*) FROM global_catalog.ai_record_keys");

before(async () => {
  if (!usable) return;
  process.env.TEST_PG_BIN = dirname(realpathSync(join(bin!, "pg_ctl")));
  // What the person chose for new books must not reach a restore.
  process.env.LEDGERMIND_WORKSPACE_COUNTRY = "AU";
  root = realpathSync(await mkdtemp(join(tmpdir(), "lm-books-")));
  home = join(root, "home");
  await mkdir(home);
  await openOnce(runtime, home);
  await inBooks(
    home,
    "tenant_pool",
    `SET search_path = tenant_local, public;
     INSERT INTO chart_of_accounts VALUES
       ('00000000-0000-0000-0000-000000000001', '1000', 'Bank, main'),
       ('00000000-0000-0000-0000-000000000002', '4000', 'Sales');
     INSERT INTO book_journals VALUES ('00000000-0000-0000-0000-000000000003', 1, 'Said "hello"');
     INSERT INTO book_journal_lines (journal_id, ordinal, account_id, account_number,
       accounting_date, debit_amount, credit_amount, currency, functional_debit,
       functional_credit, functional_currency)
     VALUES ('00000000-0000-0000-0000-000000000003', 1, '00000000-0000-0000-0000-000000000001',
       '1000', '2026-12-25', 123456789012345678901234.5678, 0, 'INR',
       123456789012345678901234.5678, 0, 'INR'),
      ('00000000-0000-0000-0000-000000000003', 2, '00000000-0000-0000-0000-000000000002',
       '4000', '2026-12-25', 0, 123456789012345678901234.5678, 'INR',
       0, 123456789012345678901234.5678, 'INR');
     INSERT INTO bank_details VALUES (1, 'Main', '\\x00ff')`,
  );
  await inBooks(
    home,
    "global_catalog",
    "INSERT INTO global_catalog.ai_record_keys VALUES ('w', '\\x01')",
  );
  await mkdir(join(home, "media", "2026"), { recursive: true });
  await writeFile(join(home, "media", "2026", "bill.pdf"), "a bill");
  await writeFile(join(home, "cloud-session.json"), '{"token":"private"}');
  kept = join(root, "with-key.lmbackup");
  bare = join(root, "without-key.lmbackup");
  const make = (file: string, includeKey: boolean) =>
    backup({ dataDir: home, file, workspace: "Corner shop", app, includeKey });
  assert.equal((await make(kept, true)).about.ai_records_key, "included");
  assert.equal((await make(bare, false)).about.ai_records_key, "left_out");
});
after(() => root && rm(root, { recursive: true, force: true }));

test("a backup holds the books and documents, and no sign-in", { skip }, async () => {
  const names = execFileSync("tar", ["-tf", kept]).toString().trim().split("\n");
  assert.deepEqual(names, [
    "about.json",
    "books/global_catalog.dump",
    "books/tenant_pool.dump",
    "ai-records-key",
    "media/2026/bill.pdf",
    "contents.json",
  ]);
  const whole = await readFile(kept);
  assert.ok(!whole.includes("private"));
  const { password } = JSON.parse(await readFile(join(home, "pg-credentials.json"), "utf8")) as {
    password: string;
  };
  assert.ok(!whole.includes(password));
  assert.equal((await stat(kept)).mode & 0o777, 0o600);
  const key = (await readFile(join(home, "ai-records-key"), "utf8")).trim();
  assert.ok(whole.includes(key) && !(await readFile(bare)).includes(key));
  assert.equal(await runningPort(home), null, "the server started for it is stopped");
  assert.ok(!existsSync(join(home, "backup-work")));
  assert.ok(!(await readdir(root)).some((name) => name.endsWith(".partial")));
});

test("books that are open are backed up without closing them", { skip }, async () => {
  await openOnce(runtime, home, async () => {
    const port = await runningPort(home);
    assert.ok(port);
    await backup({
      dataDir: home,
      file: join(root, "live.lmbackup"),
      workspace: "Corner shop",
      app,
      includeKey: true,
    });
    assert.equal(await runningPort(home), port);
  });
});

test("a restore replaces the books only at the end, and keeps the old ones", { skip }, async () => {
  const dir = join(root, "second");
  await mkdir(dir);
  await openOnce(runtime, dir);
  await inBooks(
    dir,
    "tenant_pool",
    "INSERT INTO tenant_local.book_journals VALUES (uuid_generate_v4(), 1, 'mine')",
  );
  const steps: string[] = [];
  const result = await prepare({
    dataDir: dir,
    file: kept,
    runtime,
    app,
    progress: (step) => steps.push(step),
  });
  assert.equal(result.about.workspace, "Corner shop");
  assert.equal(result.records, "readable");
  assert.deepEqual(steps, ["checking", "files", "books", "checking"]);
  assert.equal(await mark(dir), "mine", "nothing changed yet");

  await swap(dir, INCOMING);
  assert.equal(await mark(dir), 'Said "hello"');
  assert.equal(await keysIn(dir), "1");
  assert.equal(await readFile(join(dir, "media/2026/bill.pdf"), "utf8"), "a bill");
  assert.equal(
    await readFile(join(dir, "ai-records-key"), "utf8"),
    await readFile(join(home, "ai-records-key"), "utf8"),
  );
  await openOnce(runtime, dir);
  await swap(dir, EARLIER);
  assert.equal(await mark(dir), "mine");
});

test("without the key the books are whole and new records can start", { skip }, async () => {
  const dir = join(root, "other-computer");
  await mkdir(dir);
  const { records } = await prepare({ dataDir: dir, file: bare, runtime, app });
  assert.equal(records, "unreadable");
  await swap(dir, INCOMING);
  assert.equal(await mark(dir), 'Said "hello"');
  assert.equal(await keysIn(dir), "0", "a key nothing opens would stop every AI call");
  assert.ok(await readFile(join(dir, "ai-records-key"), "utf8"));
});

test("on the computer that still has the key, nothing is lost", { skip }, async () => {
  const dir = join(root, "same-computer");
  await mkdir(dir);
  await copyFile(join(home, "ai-records-key"), join(dir, "ai-records-key"));
  const { records } = await prepare({ dataDir: dir, file: bare, runtime, app });
  assert.equal(records, "readable");
  await swap(dir, INCOMING);
  assert.equal(await keysIn(dir), "1");
});

test("a restore that fails leaves nothing behind and nothing changed", { skip }, async () => {
  const dir = join(root, "failing");
  await mkdir(dir);
  await openOnce(runtime, dir);
  const before = await readdir(dir);
  const broken = join(root, "broken.lmbackup");
  const { Writer } = await import("../archive.ts");
  const writer = await Writer.create(broken);
  await writer.text(
    "about.json",
    JSON.stringify({
      ...{ format: 1, app, made_at: new Date().toISOString(), workspace: "x", postgres: 1 },
      ...{ ai_records_key: "none", ai_records_key_id: null },
    }),
  );
  await writer.text("books/global_catalog.dump", "not a dump");
  await writer.text("books/tenant_pool.dump", "not a dump");
  await writer.finish();
  await assert.rejects(prepare({ dataDir: dir, file: broken, runtime, app }), /pg_restore/);
  assert.deepEqual(await readdir(dir), before);
  await assert.rejects(
    prepare({ dataDir: dir, file: kept, runtime: join(root, "missing"), app }),
    /could not be opened/,
  );
  assert.deepEqual(await readdir(dir), before);
});

test("an export opens in anything, with every digit", { skip }, async () => {
  const { folder } = await exportBooks({ dataDir: home, into: root, name: 'Corner: "shop"' });
  assert.match(folder, /Corner shop export \d{4}-\d\d-\d\d$/);
  const journal = await readFile(join(folder, "Corner shop", "Journal.csv"), "utf8");
  const [head, first, second] = journal.split("\n");
  assert.match(head!, /^Date,Entry,Line,Account number,Account,Description,Debit,Credit/);
  assert.equal(
    first,
    '2026-12-25,1,1,1000,"Bank, main","Said ""hello""",123456789012345678901234.5678,0.0000,INR,' +
      "123456789012345678901234.5678,0.0000,INR",
  );
  assert.match(second!, /Sales/);
  const bank = await readFile(join(folder, "Corner shop", "All data", "bank_details.csv"), "utf8");
  assert.equal(bank, "id,label\n1,Main\n", "sealed values are left out");
  assert.equal(await readFile(join(folder, "Documents/2026/bill.pdf"), "utf8"), "a bill");
  const again = await exportBooks({ dataDir: home, into: root, name: 'Corner: "shop"' });
  assert.match(again.folder, / \(2\)$/);
});

/** One request to the program the shell runs. `quit` closes the pipe after
 * the first progress line, as an app that goes away does. */
function ask(request: object, quit = false): Promise<{ lines: string[]; code: number | null }> {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [join(import.meta.dirname, "..", "main.ts")], {
      stdio: ["pipe", "pipe", "inherit"],
    });
    let said = "";
    child.stdout.on("data", (part: Buffer) => {
      said += part.toString();
      if (quit) child.stdin.end();
    });
    child.stdin.write(`${JSON.stringify(request)}\n`);
    child.on("exit", (code) => resolve({ lines: said.trim().split("\n"), code }));
  });
}

test("the shell gets progress and one answer, or words to show", { skip }, async () => {
  const good = await ask({ op: "inspect", file: kept, app });
  const { ok, result } = JSON.parse(good.lines.at(-1)!) as {
    ok: boolean;
    result: { about: { workspace: string } };
  };
  assert.ok(ok && result.about.workspace === "Corner shop");
  const bad = await ask({ op: "inspect", file: join(root, "broken.lmbackup"), app: "0.0.1" });
  assert.deepEqual(JSON.parse(bad.lines[0]!), {
    ok: false,
    error: "This backup was made by a newer LedgerMind. Update the app first.",
  });
  const odd = await ask({ op: "constructor" });
  assert.match(odd.lines[0]!, /Unknown request/);
});

test("an app that goes away leaves no half backup and no open database", { skip }, async () => {
  const file = join(root, "interrupted.lmbackup");
  const { lines, code } = await ask(
    { op: "backup", dataDir: home, file, workspace: "Corner shop", app, includeKey: true },
    true,
  );
  assert.deepEqual([lines.length, code], [1, 1], String(lines));
  assert.equal(await runningPort(home), null);
  assert.ok(!(await readdir(root)).some((name) => name.startsWith("interrupted")));
  assert.ok(!existsSync(join(home, "backup-work")));
  assert.equal(await mark(home), 'Said "hello"');
});
