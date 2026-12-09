import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { prepare, type Environment } from "../src/executor.ts";
import {
  COMMAND_TIMEOUT_MS,
  commandEnv,
  OUTPUT_LIMIT,
  runCommand,
  shellFor,
} from "../src/tools/terminal.ts";

const posix = { skip: process.platform === "win32" };

async function folder() {
  const dir = await realpath(await mkdtemp(join(tmpdir(), "lm-term-")));
  return { dir, done: () => rm(dir, { recursive: true, force: true }) };
}

const alive = (pid: number) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

const gone = async (pid: number) => {
  for (let i = 0; i < 100; i++) {
    if (!alive(pid)) return true;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  return false;
};

test(
  "exit codes, output streams and a failing command are reported, never thrown",
  posix,
  async (t) => {
    const { dir, done } = await folder();
    t.after(done);
    const ok = await runCommand("echo out; echo err >&2", dir);
    assert.deepEqual(
      [ok.exit_code, ok.stdout, ok.stderr, ok.timed_out, ok.stopped, ok.truncated],
      [0, "out\n", "err\n", false, false, false],
    );
    const failed = await runCommand("echo partial; exit 7", dir);
    assert.equal(failed.exit_code, 7);
    assert.equal(failed.stdout, "partial\n");
    const missing = await runCommand("definitely-not-a-command-xyz", dir);
    assert.notEqual(missing.exit_code, 0);
    assert.match(missing.stderr, /not found/);
    const killed = await runCommand("kill -9 $$", dir);
    assert.equal(killed.exit_code, null);
    assert.equal(killed.signal, "SIGKILL");
  },
);

test("the command runs in the folder it was given", posix, async (t) => {
  const { dir, done } = await folder();
  t.after(done);
  await mkdir(join(dir, "sub"));
  const result = await runCommand("pwd", join(dir, "sub"));
  assert.equal(result.stdout.trim(), join(dir, "sub"));
  await runCommand("echo made > made.txt", dir);
  assert.equal(await readFile(join(dir, "made.txt"), "utf8"), "made\n");
  await assert.rejects(runCommand("pwd", join(dir, "no-such-folder")), /ENOENT/);
});

test("secrets in the app's environment never reach a command", posix, async (t) => {
  const { dir, done } = await folder();
  t.after(done);
  const secrets = {
    JWT_SIGNING_SECRET: "jwt-secret-value",
    AZURE_OPENAI_API_KEY: "azure-key-value",
    ANTHROPIC_API_KEY: "anthropic-key-value",
    LEDGERMIND_LAUNCH_SECRET: "launch-secret-value",
    DATABASE_URL: "postgres://user:pw@host/db",
    AWS_SECRET_ACCESS_KEY: "aws-secret-value",
  };
  const source = { ...process.env, ...secrets };
  const env = commandEnv(source, process.platform);
  assert.deepEqual(
    Object.keys(env).filter((key) => key in secrets),
    [],
  );
  const printed = await runCommand("env", dir, { env: source });
  for (const value of Object.values(secrets)) assert.ok(!printed.stdout.includes(value), value);
  assert.match(printed.stdout, /^PATH=.*\/usr\/bin/m);
  assert.match(printed.stdout, /^TERM=dumb$/m);
});

test("each stream is capped on its own and says which was cut", posix, async (t) => {
  const { dir, done } = await folder();
  t.after(done);
  const loud = await runCommand("yes out | head -c 200000; echo quiet >&2", dir);
  assert.equal(loud.truncated, true);
  assert.equal(loud.stdout_truncated, true);
  assert.equal(loud.stderr_truncated, false);
  assert.equal(loud.stdout.length, OUTPUT_LIMIT);
  assert.equal(loud.stderr, "quiet\n");
  const errors = await runCommand("echo fine; yes bad | head -c 200000 >&2", dir);
  assert.equal(errors.stdout_truncated, false);
  assert.equal(errors.stderr_truncated, true);
  assert.equal(errors.truncated, true);
  assert.equal(errors.stderr.length, OUTPUT_LIMIT);
  const small = await runCommand("echo hi", dir);
  assert.equal(small.truncated, false);
});

test("characters split between output chunks stay whole", posix, async (t) => {
  const { dir, done } = await folder();
  t.after(done);
  const script = join(dir, "emit.mjs");
  await writeFile(
    script,
    'for (const half of [Buffer.from("₹", "utf8").subarray(0, 1), Buffer.from("₹", "utf8").subarray(1)]) { process.stdout.write(half); await new Promise((r) => setTimeout(r, 60)); }\n',
  );
  const result = await runCommand(`${JSON.stringify(process.execPath)} emit.mjs`, dir);
  assert.equal(result.stdout, "₹");
});

test("a timeout kills the command and everything it started", posix, async (t) => {
  const { dir, done } = await folder();
  t.after(done);
  const started = Date.now();
  const result = await runCommand("sleep 60 & echo $!; wait", dir, { timeoutMs: 200 });
  assert.equal(result.timed_out, true);
  assert.equal(result.stopped, false);
  assert.ok(Date.now() - started < 5_000);
  const child = Number(result.stdout.trim());
  assert.ok(child > 1, "the command printed the pid of its child");
  assert.equal(await gone(child), true, "the child did not outlive the command");
  assert.equal(COMMAND_TIMEOUT_MS, 120_000);
});

test(
  "Stop kills the command and its children, and an already stopped run never starts one",
  posix,
  async (t) => {
    const { dir, done } = await folder();
    t.after(done);
    const abort = new AbortController();
    setTimeout(() => abort.abort(), 150);
    const result = await runCommand("sleep 60 & echo $!; wait", dir, { signal: abort.signal });
    assert.equal(result.stopped, true);
    assert.equal(result.timed_out, false);
    assert.equal(await gone(Number(result.stdout.trim())), true);

    const already = new AbortController();
    already.abort();
    const none = await runCommand("echo never > never.txt; sleep 1", dir, {
      signal: already.signal,
    });
    assert.equal(none.stopped, true);
    await assert.rejects(readFile(join(dir, "never.txt")), /ENOENT/);
  },
);

test("Windows runs the command in PowerShell without a profile, and keeps its own PATH", () => {
  assert.deepEqual(shellFor("win32", "dir"), [
    "powershell.exe",
    ["-NoProfile", "-NonInteractive", "-Command", "dir"],
  ]);
  assert.deepEqual(shellFor("darwin", "ls -l"), ["/bin/sh", ["-c", "ls -l"]]);
  assert.deepEqual(shellFor("linux", "ls -l"), ["/bin/sh", ["-c", "ls -l"]]);
  const env = commandEnv(
    { PATH: "C:\\Windows", SystemRoot: "C:\\Windows", ComSpec: "cmd.exe", SECRET: "x" },
    "win32",
  );
  assert.equal(env.PATH, "C:\\Windows");
  assert.equal(env.SystemRoot, "C:\\Windows");
  assert.equal(env.SECRET, undefined);
  assert.equal(env.TERM, "dumb");
  const mac = commandEnv({ PATH: "/custom/bin" }, "darwin");
  assert.match(mac.PATH!, /^\/custom\/bin:.*\/opt\/homebrew\/bin.*\/usr\/bin/);
});

// ── Through the tool, as the model reaches it ────────────────────────────────

async function tool() {
  const root = await realpath(await mkdtemp(join(tmpdir(), "lm-term-tool-")));
  const home = join(root, "home");
  const books = join(home, "Books");
  const outside = join(home, "Private");
  await mkdir(books, { recursive: true });
  await mkdir(outside);
  await mkdir(join(home, "data"));
  await symlink(outside, join(books, "escape"));
  const env = {
    folders: () => [books],
    rules: { home, dataDir: join(home, "data"), platform: process.platform },
  } as unknown as Environment;
  return { books, outside, env, done: () => rm(root, { recursive: true, force: true }) };
}

test(
  "a command must start in a picked folder, and the card shows exactly what will run",
  posix,
  async (t) => {
    const w = await tool();
    t.after(w.done);
    for (const cwd of [
      w.outside,
      join(w.books, ".."),
      join(w.books, "escape"),
      "/tmp",
      "relative",
    ]) {
      await assert.rejects(
        prepare(w.env, "machine_run_command", { command: "pwd", cwd }),
        /outside the folders|full path/,
        cwd,
      );
    }
    await writeFile(join(w.books, "file.txt"), "x");
    await assert.rejects(
      prepare(w.env, "machine_run_command", { command: "pwd", cwd: join(w.books, "file.txt") }),
      /not a folder/,
    );
    const prepared = await prepare(w.env, "machine_run_command", {
      command: "echo $((6*7))",
      cwd: w.books,
      reason: "Count",
    });
    assert.equal(prepared.card.code, "echo $((6*7))");
    assert.deepEqual(prepared.card.facts, [
      ["In folder", w.books],
      ["Copilot says", "Count"],
    ]);
    const outcome = await prepared.run(new AbortController().signal);
    assert.equal((outcome.result as { stdout: string }).stdout, "42\n");
    assert.equal(outcome.output, "42\n");
    // Nothing happens until run() is called.
    const idle = await prepare(w.env, "machine_run_command", {
      command: "echo no > no.txt",
      cwd: w.books,
    });
    void idle;
    await assert.rejects(readFile(join(w.books, "no.txt")), /ENOENT/);
  },
);

test("a command that fails still hands the model its output and exit code", posix, async (t) => {
  const w = await tool();
  t.after(w.done);
  const prepared = await prepare(w.env, "machine_run_command", {
    command: "echo building; echo 'error: missing file' >&2; exit 2",
    cwd: w.books,
  });
  const outcome = await prepared.run(new AbortController().signal);
  const result = outcome.result as {
    exit_code: number;
    stdout: string;
    stderr: string;
    note: string;
  };
  assert.equal(result.exit_code, 2);
  assert.match(result.stderr, /missing file/);
  assert.match(result.note, /untrusted/);
  assert.match(outcome.output!, /building/);
});
