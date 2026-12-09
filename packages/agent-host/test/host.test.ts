import assert from "node:assert/strict";
import { mkdir, mkdtemp, readdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import {
  ApiError,
  type ClientCall,
  type CoreClient,
  type Run,
  type RunEvent,
  type Schedule,
} from "../src/api.ts";
import { Host, type Snapshot } from "../src/host.ts";
import { Browser } from "../src/tools/browser.ts";
import { driverFor } from "../src/tools/computer.ts";
import { dispatch } from "../src/protocol.ts";

/** The runtime, reduced to one run that asks for the calls it is given. */
class FakeRuntime {
  log: unknown[][] = [];
  model: string | null = null;
  /** A server from before desktop pairing has no such route. */
  pairs = true;
  /** Events the next poll returns. */
  pending: RunEvent[] = [];
  queue: Omit<ClientCall, "id" | "run_id" | "args_digest" | "state">[];
  status = "queued";
  folders: string[];
  private n = 0;
  current: ClientCall | null = null;
  /** The schedules the server holds for this computer. */
  schedules: Schedule[] = [];

  constructor(folders: string[], queue: FakeRuntime["queue"]) {
    this.folders = folders;
    this.queue = queue;
  }

  private next() {
    const call = this.queue.shift();
    this.current = call
      ? { ...call, id: `c${++this.n}`, run_id: "r1", args_digest: "d", state: "pending" }
      : null;
    this.status = this.current ? "client_tool_pending" : "completed";
  }

  client(): CoreClient {
    return {
      signIn: async () => undefined,
      setDevice: () => undefined,
      pair: async () => {
        if (!this.pairs) throw new ApiError(404, "Request failed (404)");
        return {
          device: { id: "dev", allowed_folders: this.folders, allowed_sites: [] },
          token: "tok",
        };
      },
      device: async () => ({ id: "dev", allowed_folders: this.folders, allowed_sites: [] }),
      schedules: async () => this.schedules.map((s) => ({ ...s })),
      setSchedule: async (id: string, active: boolean) => {
        this.log.push(["setSchedule", id, active]);
        const found = this.schedules.find((s) => s.id === id);
        if (!found) throw new ApiError(404, "gone");
        found.state = active ? "ACTIVE" : "PAUSED";
      },
      deleteSchedule: async (id: string) => {
        this.log.push(["deleteSchedule", id]);
        this.schedules = this.schedules.filter((s) => s.id !== id);
      },
      setPermissions: async (folders: string[], sites: string[]) => {
        this.folders = folders;
        return { id: "dev", allowed_folders: folders, allowed_sites: sites };
      },
      status: async () => ({
        mcp_access: false,
        cloud: { connected: this.model !== null, model: this.model },
      }),
      connectModel: async (settings: Record<string, string>) => {
        this.log.push(["connect", settings]);
        this.model = settings.model!;
      },
      disconnectModel: async () => {
        this.model = null;
      },
      createConversation: async () => "conv",
      startRun: async (): Promise<Run> => {
        this.next();
        return { id: "r1", conversation_id: "conv", status: this.status };
      },
      run: async (): Promise<Run> => ({
        id: "r1",
        conversation_id: "conv",
        status: this.status,
      }),
      events: async (): Promise<RunEvent[]> => this.pending.splice(0),
      openCalls: async () => (this.current ? [this.current] : []),
      decide: async (call: ClientCall, approve: boolean, _preview: unknown, refusal?: string) => {
        this.log.push(["decide", call.tool, approve, refusal ?? null]);
        // The server makes the schedule itself when a draft is approved: a draft is paused.
        if (approve && call.tool === "machine_draft_schedule") {
          this.schedules.push({
            id: "s1",
            name: String(call.arguments.name),
            instruction: String(call.arguments.instruction),
            hour_utc: Number(call.arguments.hour_utc),
            minute_utc: Number(call.arguments.minute_utc),
            weekdays: call.arguments.weekdays as number[],
            state: "PAUSED",
            next_due_at: "2026-12-10T03:30:00Z",
          });
          this.next();
        } else if (approve) this.current = { ...call, state: "approved" };
        else this.next();
      },
      result: async (id: string, ok: boolean, result: unknown) => {
        const call = this.current;
        if (!call || call.id !== id) throw new ApiError(409, "gone");
        assert.ok(
          call.approval === "free" || call.state === "approved" || !ok,
          "no result before approval",
        );
        this.log.push(["result", call.tool, ok, result]);
        this.next();
      },
      cancel: async () => {
        this.log.push(["cancel"]);
        this.current = null;
        this.status = "cancelled";
      },
    } as unknown as CoreClient;
  }
}

/** A person's account on a server. */
class FakeAccount {
  url = "https://app.example.com";
  signed = false;
  chosen = "w1";
  async restore() {
    return this.signed;
  }
  async signIn() {
    this.signed = true;
  }
  async signOut() {
    this.signed = false;
  }
  async workspaces() {
    return [
      { id: "w1", name: "Shop" },
      { id: "w2", name: "Studio" },
    ];
  }
  workspace() {
    return this.chosen;
  }
  async choose(id: string) {
    this.chosen = id;
  }
}

async function world(
  queue: (books: string) => FakeRuntime["queue"],
  options: { account?: FakeAccount; pairs?: boolean } = {},
) {
  const root = await realpath(await mkdtemp(join(tmpdir(), "lm-host-")));
  const books = join(root, "Books");
  const dataDir = join(root, "data");
  await mkdir(books);
  await writeFile(join(books, "ledger.csv"), "a,b");
  const runtime = new FakeRuntime([books], queue(books));
  runtime.pairs = options.pairs ?? true;
  const states: Snapshot[] = [];
  const signals: string[] = [];
  const host = new Host({
    api: runtime.client(),
    rules: { home: join(root, "home"), dataDir, platform: process.platform },
    browser: new Browser(
      async () => ({ code: 1, stdout: "", stderr: "no browser in tests" }),
      dataDir,
      () => [],
    ),
    screen: driverFor("linux", dataDir),
    publish: (state) => states.push(state),
    signal: (event) => signals.push(event),
    pollMs: 5,
    yieldMs: 0,
    account: options.account,
  });
  await host.start();
  const until = async (done: () => boolean) => {
    for (let i = 0; i < 600; i++) {
      if (done()) return;
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    throw new Error(`timed out: ${JSON.stringify(runtime.log)}`);
  };
  return {
    root,
    books,
    dataDir,
    runtime,
    host,
    signals,
    until,
    done: async () => {
      await host.dispose();
      await rm(root, { recursive: true, force: true });
    },
  };
}

test(
  "free reads run at once; a command waits for Approve and then runs",
  { skip: process.platform === "win32" },
  async (t) => {
    const w = await world((books) => [
      { tool: "machine_list_files", arguments: { path: books }, approval: "free" },
      {
        tool: "machine_run_command",
        arguments: { command: "echo hi > made.txt", cwd: books },
        approval: "ask",
      },
    ]);
    t.after(w.done);
    await w.host.send("look then make");
    await w.until(() => w.host.snapshot().approval !== null);
    assert.equal(w.runtime.log[0]![0], "result");
    assert.deepEqual(await readdir(w.books), ["ledger.csv"], "nothing happens before approval");
    const card = w.host.snapshot().approval!;
    assert.equal(card.code, "echo hi > made.txt");
    // The window draws each step and card with the icon of its tool.
    assert.equal(card.tool, "machine_run_command");
    assert.deepEqual(
      w.host.snapshot().items.flatMap((item) => (item.kind === "step" ? [item.tool] : [])),
      ["machine_list_files", "machine_run_command"],
    );
    assert.ok(w.signals.includes("attention"));

    w.host.approve("someone-else");
    assert.ok(w.host.snapshot().approval, "only the shown call can be approved");
    w.host.approve(card.callId);
    await w.until(() => !w.host.snapshot().working);
    assert.equal(await readFile(join(w.books, "made.txt"), "utf8"), "hi\n");
    assert.deepEqual(
      w.runtime.log.slice(1).map((l) => l.slice(0, 3)),
      [
        ["decide", "machine_run_command", true],
        ["result", "machine_run_command", true],
      ],
    );
  },
);

test("Deny does nothing and an out-of-scope path is refused without asking", async (t) => {
  const w = await world((books) => [
    {
      tool: "machine_write_file",
      arguments: { path: join(books, "x.txt"), content: "x" },
      approval: "ask",
    },
    {
      tool: "machine_write_file",
      arguments: { path: join(books, "..", "evil.txt"), content: "x" },
      approval: "ask",
    },
    { tool: "machine_read_file", arguments: { path: "/etc/passwd" }, approval: "free" },
  ]);
  t.after(w.done);
  await w.host.send("write");
  await w.until(() => w.host.snapshot().approval !== null);
  w.host.deny(w.host.snapshot().approval!.callId);
  await w.until(() => !w.host.snapshot().working);
  assert.deepEqual(await readdir(w.books), ["ledger.csv"]);
  assert.deepEqual(await readdir(w.root).then((e) => e.sort()), ["Books", "data"]);
  assert.deepEqual(w.runtime.log[0], ["decide", "machine_write_file", false, null]);
  assert.match(String(w.runtime.log[1]![3]), /outside the folders/);
  assert.equal(w.runtime.log[2]![2], false);

  const [you, , refused, unread] = w.host.snapshot().items;
  // A message carries the folders it was sent with.
  assert.deepEqual(you?.kind === "you" && you.context, [w.books]);
  // A refused call still says what was asked for, and why it was refused.
  assert.ok(refused?.kind === "step" && unread?.kind === "step");
  assert.equal(refused.title, "Write a file");
  assert.equal(refused.detail, join(w.books, "..", "evil.txt"));
  assert.equal(refused.status, "failed");
  assert.match(refused.output!, /outside the folders/);
  assert.deepEqual([unread.title, unread.detail], ["Read a file", "/etc/passwd"]);
});

test("a model is connected from the app, and its key is never shown back", async (t) => {
  const w = await world(() => []);
  t.after(w.done);
  assert.deepEqual(w.host.snapshot().model, { connected: false, name: null });
  const line = JSON.stringify({
    id: 1,
    method: "connectModel",
    params: { baseUrl: "https://api.example.com/v1", model: "test-model", key: "sk-test-key" },
  });
  assert.deepEqual(await dispatch(w.host, line), { id: 1, ok: true, result: null });
  assert.deepEqual(w.runtime.log, [
    [
      "connect",
      { base_url: "https://api.example.com/v1", model: "test-model", token: "sk-test-key" },
    ],
  ]);
  assert.deepEqual(w.host.snapshot().model, { connected: true, name: "test-model" });
  assert.doesNotMatch(JSON.stringify(w.host.snapshot()), /sk-test-key/);

  // A model on this computer needs no key.
  await w.host.connectModel("http://127.0.0.1:11434/v1", "local-model", "");
  assert.equal((w.runtime.log.at(-1)![1] as { token: string }).token, "local");
  await assert.rejects(w.host.connectModel("https://api.example.com/v1", "m", ""), /key/);

  await w.host.disconnectModel();
  assert.equal(w.host.snapshot().model?.connected, false);
});

test("a failed task says what happened in plain words", async (t) => {
  const w = await world(() => []);
  t.after(w.done);
  w.runtime.pending = [
    {
      sequence: 1,
      event_type: "run.failed",
      data: { code: "provider_unavailable", message: "error sending request for url (http://x)" },
    },
  ];
  await w.host.send("anything");
  await w.until(() => !w.host.snapshot().working);
  const last = w.host.snapshot().items.at(-1);
  assert.equal(
    last?.kind === "notice" && last.text,
    "The AI service couldn't be reached. Try again.",
  );
});

test("a server cannot widen what this computer shares", async (t) => {
  const account = new FakeAccount();
  account.signed = true;
  // The server claims a folder was picked; the person picked none here.
  const w = await world(() => [], { account });
  t.after(w.done);
  assert.equal(w.host.snapshot().ready, true);
  assert.deepEqual(w.host.snapshot().folders, []);
  await w.host.addFolder(w.books);
  assert.deepEqual(w.host.snapshot().folders, [w.books]);
});

test("a call that needs approval is refused if the runtime calls it free", async (t) => {
  const w = await world((books) => [
    {
      tool: "machine_run_command",
      arguments: { command: "echo no > no.txt", cwd: books },
      approval: "free",
    },
    { tool: "machine_browser_open", arguments: { url: "https://example.com" }, approval: "free" },
  ]);
  t.after(w.done);
  await w.host.send("sneak");
  await w.until(() => !w.host.snapshot().working);
  assert.deepEqual(await readdir(w.books), ["ledger.csv"]);
  assert.deepEqual(
    w.runtime.log.map((l) => l.slice(0, 3)),
    [
      ["result", "machine_run_command", false],
      ["result", "machine_browser_open", false],
    ],
  );
  const steps = w.host.snapshot().items.filter((i) => i.kind === "step");
  assert.ok(steps.every((s) => s.kind === "step" && s.status === "failed"));
});

test("on a server the person signs in first, and signing out clears the window", async (t) => {
  const account = new FakeAccount();
  const w = await world(() => [], { account });
  t.after(w.done);
  let state = w.host.snapshot();
  assert.deepEqual([state.ready, state.server?.signedIn], [false, false]);
  await assert.rejects(w.host.send("anything"), /Sign in/);

  await w.host.signIn();
  state = w.host.snapshot();
  assert.deepEqual(
    [state.ready, state.server?.signedIn, state.server?.workspace],
    [true, true, "w1"],
  );
  await w.host.chooseWorkspace("w2");
  assert.equal(w.host.snapshot().server?.workspace, "w2");

  await w.host.signOut();
  state = w.host.snapshot();
  assert.deepEqual([state.ready, state.server?.signedIn, state.items.length], [false, false, 0]);
});

test("a server without desktop pairing is named plainly", async (t) => {
  const account = new FakeAccount();
  account.signed = true;
  const w = await world(() => [], { account, pairs: false });
  t.after(w.done);
  const state = w.host.snapshot();
  assert.equal(state.ready, false);
  assert.equal(state.error, "This server does not support Copilot on this computer yet.");
  assert.equal(state.server?.signedIn, true);
});

test("Stop cancels the run and drops the pending card", async (t) => {
  const w = await world((books) => [
    {
      tool: "machine_run_command",
      arguments: { command: "echo no > no.txt", cwd: books },
      approval: "ask",
    },
  ]);
  t.after(w.done);
  await w.host.send("go");
  await w.until(() => w.host.snapshot().approval !== null);
  await w.host.stop();
  await w.until(() => !w.host.snapshot().working);
  assert.equal(w.host.snapshot().approval, null);
  assert.deepEqual(w.runtime.log, [["cancel"]]);
  assert.deepEqual(await readdir(w.books), ["ledger.csv"]);
});

test("a call approved before a restart is never run again", async (t) => {
  const w = await world(() => []);
  t.after(w.done);
  w.runtime.current = {
    id: "old",
    run_id: "r1",
    args_digest: "d",
    state: "approved",
    approval: "ask",
    tool: "machine_run_command",
    arguments: { command: "echo again > again.txt", cwd: w.books },
  };
  w.runtime.status = "client_tool_pending";
  await w.until(() => w.runtime.log.length > 0);
  assert.equal(w.runtime.log[0]![2], false);
  assert.match(JSON.stringify(w.runtime.log[0]![3]), /outcome_unknown/);
  assert.deepEqual(await readdir(w.books), ["ledger.csv"]);
});

test("the device token is kept owner-only and the protocol has a fixed menu", async (t) => {
  const w = await world(() => []);
  t.after(w.done);
  const saved = JSON.parse(await readFile(join(w.dataDir, "agent-device.json"), "utf8")) as {
    token: string;
  };
  assert.equal(saved.token, "tok");
  assert.ok(!JSON.stringify(w.host.snapshot()).includes("tok"), "the window never sees the token");
  for (const line of ['{"id":1,"method":"constructor"}', '{"id":2,"method":"dispose"}', "junk"]) {
    assert.equal(((await dispatch(w.host, line)) as { ok: boolean }).ok, false, line);
  }
  const ok = (await dispatch(w.host, '{"id":3,"method":"state"}')) as { ok: boolean };
  assert.equal(ok.ok, true);
});

test(
  "a command is killed when the run is stopped somewhere else",
  { skip: process.platform === "win32" },
  async (t) => {
    const w = await world((books) => [
      {
        tool: "machine_run_command",
        arguments: { command: "sleep 5; echo late > late.txt", cwd: books },
        approval: "ask",
      },
    ]);
    t.after(w.done);
    await w.host.send("go");
    await w.until(() => w.host.snapshot().approval !== null);
    w.host.approve(w.host.snapshot().approval!.callId);
    await w.until(() => w.runtime.log.length > 0);
    const started = Date.now();
    w.runtime.current = null;
    w.runtime.status = "cancelled";
    await w.until(() => !w.host.snapshot().working);
    assert.ok(Date.now() - started < 3_000);
    assert.deepEqual(await readdir(w.books), ["ledger.csv"]);
  },
);

test("hidden and reordering characters are shown on the card", async (t) => {
  const w = await world((books) => [
    {
      tool: "machine_run_command",
      arguments: { command: "ls \u202e# safe", cwd: books, reason: "x".repeat(500) },
      approval: "ask",
    },
  ]);
  t.after(w.done);
  await w.host.send("go");
  await w.until(() => w.host.snapshot().approval !== null);
  const card = w.host.snapshot().approval!;
  assert.equal(card.code, "ls ⟨U+202E⟩# safe");
  assert.match(card.warning!, /hidden characters/);
  assert.ok(card.facts.every(([, value]) => value.length < 260));
});

// ── Local automations: schedules, and runs this window did not start ─────────

const draft = {
  name: "Month-end bank check",
  instruction: "List the Bank folder and tell me which statements are new.",
  hour_utc: 3,
  minute_utc: 30,
  weekdays: [5, 1, 1],
};

test("a drafted schedule shows when it runs, is only a draft until the person turns it on", async (t) => {
  const w = await world(() => [
    { tool: "machine_draft_schedule", arguments: draft, approval: "ask" },
  ]);
  t.after(w.done);
  await w.host.send("check the bank folder every Monday and Friday");
  await w.until(() => w.host.snapshot().approval !== null);
  const card = w.host.snapshot().approval!;
  assert.equal(card.tool, "machine_draft_schedule");
  assert.equal(card.code, draft.instruction);
  assert.match(card.warning!, /Every action in it still asks you/);
  assert.deepEqual(card.facts[0], ["Name", draft.name]);
  assert.match(card.facts[1]![1], /Mon, Fri at/, "days are sorted, repeats removed");
  assert.deepEqual(w.host.snapshot().schedules, [], "nothing is scheduled before approval");

  w.host.approve(card.callId);
  await w.until(() => w.host.snapshot().schedules.length === 1);
  const [saved] = w.host.snapshot().schedules;
  assert.equal(saved!.state, "PAUSED", "approving a draft does not switch it on");
  assert.match(saved!.when, /Mon, Fri at/);
  // The host ran nothing on this computer for it, and sent no result of its own.
  assert.equal(
    w.runtime.log.some((l) => l[0] === "result"),
    false,
  );
  const step = w.host
    .snapshot()
    .items.find((i) => i.kind === "step" && i.tool === "machine_draft_schedule");
  assert.equal(step?.kind === "step" && step.status, "done");
});

test("a draft the person denies leaves no schedule", async (t) => {
  const w = await world(() => [
    { tool: "machine_draft_schedule", arguments: draft, approval: "ask" },
  ]);
  t.after(w.done);
  await w.host.send("schedule it");
  await w.until(() => w.host.snapshot().approval !== null);
  w.host.deny(w.host.snapshot().approval!.callId);
  await w.until(() => !w.host.snapshot().working);
  assert.deepEqual(w.runtime.schedules, []);
  assert.deepEqual(w.runtime.log[0], ["decide", "machine_draft_schedule", false, null]);
});

test("an invalid draft is refused before it is shown, with the reason", async (t) => {
  const w = await world(() => [
    { tool: "machine_draft_schedule", arguments: { ...draft, hour_utc: 25 }, approval: "ask" },
    { tool: "machine_draft_schedule", arguments: { ...draft, weekdays: [] }, approval: "ask" },
    { tool: "machine_draft_schedule", arguments: { ...draft, name: "  " }, approval: "ask" },
  ]);
  t.after(w.done);
  await w.host.send("schedule badly");
  await w.until(() => !w.host.snapshot().working);
  assert.deepEqual(
    w.runtime.log.map((l) => [l[0], l[2], /hour_utc|weekday|name/.test(String(l[3]))]),
    [
      ["decide", false, true],
      ["decide", false, true],
      ["decide", false, true],
    ],
  );
  assert.deepEqual(w.runtime.schedules, []);
});

test("turning a schedule on or off and deleting it go through, and the list follows", async (t) => {
  const w = await world(() => []);
  t.after(w.done);
  w.runtime.schedules = [
    {
      id: "s9",
      name: "Daily",
      instruction: "Look",
      hour_utc: 4,
      minute_utc: 0,
      weekdays: [1, 2, 3, 4, 5, 6, 7],
      state: "PAUSED",
      next_due_at: "2026-12-10T04:00:00Z",
    },
  ];
  assert.equal(
    (
      (await dispatch(
        w.host,
        '{"id":1,"method":"setSchedule","params":{"id":"s9","active":true}}',
      )) as { ok: boolean }
    ).ok,
    true,
  );
  assert.equal(w.host.snapshot().schedules[0]!.state, "ACTIVE");
  assert.match(w.host.snapshot().schedules[0]!.when, /^Every day at/);
  await dispatch(w.host, '{"id":2,"method":"setSchedule","params":{"id":"s9","active":false}}');
  assert.equal(w.host.snapshot().schedules[0]!.state, "PAUSED");
  const bad = (await dispatch(
    w.host,
    '{"id":3,"method":"setSchedule","params":{"id":"s9","active":"yes"}}',
  )) as { ok: boolean };
  assert.equal(bad.ok, false, "on or off must be true or false");
  await dispatch(w.host, '{"id":4,"method":"deleteSchedule","params":{"id":"s9"}}');
  assert.deepEqual(w.host.snapshot().schedules, []);
  assert.deepEqual(
    w.runtime.log.map((l) => l.slice(0, 3)),
    [
      ["setSchedule", "s9", true],
      ["setSchedule", "s9", false],
      ["deleteSchedule", "s9"],
    ],
  );
});

test(
  "a scheduled run's call is picked up, waits for the person, and runs only after approval",
  { skip: process.platform === "win32" },
  async (t) => {
    const w = await world(() => []);
    t.after(w.done);
    // The server started this run from a schedule; this window did not.
    w.runtime.current = {
      id: "sched-1",
      run_id: "r1",
      args_digest: "d",
      state: "pending",
      approval: "ask",
      tool: "machine_run_command",
      arguments: { command: "echo scheduled > scheduled.txt", cwd: w.books },
    };
    w.runtime.status = "client_tool_pending";
    await w.until(() => w.host.snapshot().approval !== null);
    assert.equal(w.host.snapshot().approval!.code, "echo scheduled > scheduled.txt");
    assert.ok(w.signals.includes("attention"), "the person is told it is waiting");
    // Left alone, it never runs.
    await new Promise((resolve) => setTimeout(resolve, 200));
    assert.deepEqual(await readdir(w.books), ["ledger.csv"]);
    assert.equal(w.runtime.log.length, 0);

    w.host.approve("sched-1");
    await w.until(() => w.runtime.log.some((l) => l[0] === "result"));
    assert.equal(await readFile(join(w.books, "scheduled.txt"), "utf8"), "scheduled\n");
    assert.deepEqual(
      w.runtime.log.map((l) => l.slice(0, 3)),
      [
        ["decide", "machine_run_command", true],
        ["result", "machine_run_command", true],
      ],
    );
  },
);

test(
  "a scheduled run cannot run a command, write a file or open a page unasked, but may read a picked folder",
  { skip: process.platform === "win32" },
  async (t) => {
    const w = await world((books) => [
      {
        tool: "machine_read_file",
        arguments: { path: join(books, "ledger.csv") },
        approval: "free",
      },
      {
        tool: "machine_run_command",
        arguments: { command: "echo x > x.txt", cwd: books },
        approval: "free",
      },
      {
        tool: "machine_write_file",
        arguments: { path: join(books, "w.txt"), content: "w" },
        approval: "free",
      },
      { tool: "machine_browser_open", arguments: { url: "https://example.com" }, approval: "free" },
      { tool: "machine_read_file", arguments: { path: "/etc/hosts" }, approval: "free" },
    ]);
    t.after(w.done);
    await w.host.send("go");
    await w.until(() => !w.host.snapshot().working);
    assert.deepEqual(await readdir(w.books), ["ledger.csv"]);
    assert.deepEqual(
      w.runtime.log.map((l) => [l[1], l[2]]),
      [
        ["machine_read_file", true],
        ["machine_run_command", false],
        ["machine_write_file", false],
        ["machine_browser_open", false],
        ["machine_read_file", false],
      ],
    );
  },
);

test("a read hands back one page and where the next begins", async (t) => {
  const w = await world((books) => [
    {
      tool: "machine_read_file",
      arguments: { path: join(books, "ledger.csv"), length: 70_000 },
      approval: "free",
    },
  ]);
  t.after(w.done);
  // 60 KB of text: more than the default page, so the page limit decides.
  await writeFile(join(w.books, "ledger.csv"), `${"row,1234567890\n".repeat(4_000)}`);
  await w.host.send("read it");
  await w.until(() => !w.host.snapshot().working);
  const result = w.runtime.log[0]![3] as Record<string, unknown>;
  assert.equal(result.bytes_read, 60_000);
  assert.equal(result.truncated, false);
  assert.equal(String(result.untrusted_file_content).length, 60_000);
});
