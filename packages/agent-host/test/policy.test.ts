import assert from "node:assert/strict";
import { mkdir, mkdtemp, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { checkFolder, checkPath, type PathRules } from "../src/policy/paths.ts";
import { checkUrl, isViewOnly, normaliseSite } from "../src/policy/urls.ts";

async function world() {
  const root = await realpath(await mkdtemp(join(tmpdir(), "lm-agent-")));
  const home = join(root, "home");
  const books = join(home, "Books");
  const outside = join(home, "Private");
  const dataDir = join(home, "data");
  for (const dir of [books, outside, dataDir, join(books, ".ssh"), join(books, "sub")])
    await mkdir(dir, { recursive: true });
  await writeFile(join(books, "a.csv"), "x");
  await writeFile(join(outside, "secret.txt"), "x");
  await writeFile(join(books, ".env"), "x");
  await symlink(outside, join(books, "escape"));
  await symlink(join(outside, "secret.txt"), join(books, "link.txt"));
  const rules: PathRules = { home, dataDir, platform: process.platform };
  return {
    root,
    home,
    books,
    outside,
    dataDir,
    rules,
    done: () => rm(root, { recursive: true, force: true }),
  };
}

test("only real paths inside picked folders are allowed", async (t) => {
  const w = await world();
  t.after(w.done);
  const allowed = (path: string) => checkPath(path, [w.books], w.rules).then((c) => c.ok);
  for (const path of [
    w.books,
    join(w.books, "a.csv"),
    join(w.books, "sub", "new.txt"),
    "~/Books/a.csv",
  ]) {
    assert.equal(await allowed(path), true, path);
  }
  for (const path of [
    w.outside,
    join(w.books, "..", "Private", "secret.txt"),
    join(w.books, "escape", "secret.txt"),
    join(w.books, "escape", "new.txt"),
    join(w.books, "link.txt"),
    join(w.books, ".env"),
    join(w.books, ".ssh", "config"),
    join(w.dataDir, "agent-device.json"),
    `${w.books}-sibling/x`,
    "relative/path",
    "/etc/passwd",
    "a\0b",
  ]) {
    assert.equal(await allowed(path), false, path);
  }
});

test("the disk, the home folder and the app data cannot be shared", async (t) => {
  const w = await world();
  t.after(w.done);
  for (const folder of [
    "/",
    w.home,
    w.root,
    w.dataDir,
    join(w.books, ".ssh"),
    join(w.books, "a.csv"),
    join(w.home, "missing"),
  ]) {
    assert.equal((await checkFolder(folder, w.rules)).ok, false, folder);
  }
  assert.deepEqual(await checkFolder(w.books, w.rules), { ok: true, path: w.books });
});

test("app settings folders and more credential files are protected", async (t) => {
  const w = await world();
  t.after(w.done);
  for (const name of ["Library", ".config", ".cargo", "AppData"]) {
    await mkdir(join(w.home, name), { recursive: true });
    assert.equal((await checkFolder(join(w.home, name), w.rules)).ok, false, name);
  }
  for (const file of ["credentials", "credentials.json", ".pgpass", "prod.tfstate", ".env.local"]) {
    assert.equal((await checkPath(join(w.books, file), [w.books], w.rules)).ok, false, file);
  }
});

test("local, file and credentialled addresses are refused", () => {
  for (const url of [
    "file:///etc/passwd",
    "javascript:alert(1)",
    "data:text/html,x",
    "chrome://settings",
    "http://127.0.0.1:8480",
    "http://localhost:8480",
    "http://[::1]/",
    "http://[::ffff:127.0.0.1]/",
    "http://0x7f.0.0.1/",
    "http://2130706433/",
    "http://192.168.0.1",
    "http://10.1.1.1",
    "http://169.254.169.254",
    "http://printer.local",
    "http://router",
    "https://user:pw@example.com",
    "nonsense",
  ]) {
    assert.equal(checkUrl(url).ok, false, url);
  }
  assert.deepEqual(checkUrl("https://Example.com./path"), { ok: true, host: "example.com" });
});

test("tax and bank sites are view-only, with subdomains and additions", () => {
  assert.equal(isViewOnly("services.gst.gov.in", []), true);
  assert.equal(isViewOnly("netbanking.hdfcbank.com", []), true);
  assert.equal(isViewOnly("notgst.gov.in.example.com", []), false);
  assert.equal(isViewOnly("portal.mybank.test", ["mybank.test"]), true);
  assert.equal(normaliseSite(" HTTPS://Books.Example.com/x "), "books.example.com");
  for (const bad of ["com", "localhost", "10.0.0.1", "", "file:///x"])
    assert.equal(normaliseSite(bad), null, bad);
});
