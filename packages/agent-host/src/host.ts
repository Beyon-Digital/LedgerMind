// The agent's session with the runtime: pair, start tasks, follow them, and for
// each machine call prepare it, wait for the person where the server says so,
// do it and report back. The state it publishes is all the window draws.

import { randomUUID } from "node:crypto";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { hostname } from "node:os";
import { join } from "node:path";
import { capResult } from "./result.ts";
import { ApiError, type ClientCall, type CoreClient, type RunEvent, type Schedule } from "./api.ts";
import {
  asked,
  localSchedule,
  prepare,
  previewExport,
  type Card,
  type Environment,
  type ImportOffer,
  type Prepared,
} from "./executor.ts";
import { SOURCES, type ImportSource, type Role } from "./imports/playbooks.ts";
import { checkFolder, protectedReason, resolveReal, type PathRules } from "./policy/paths.ts";
import { DEFAULT_VIEW_ONLY, normaliseSite } from "./policy/urls.ts";
import { runErrorText } from "../../api-client/src/run-error.ts";
import type { Workspace } from "./server.ts";
import type { Browser } from "./tools/browser.ts";
import type { ScreenDriver } from "./tools/computer.ts";

export type StepStatus = "running" | "waiting" | "done" | "failed" | "denied";

export type Item =
  /** `context`: the folders Copilot could use when this was sent. */
  | { kind: "you"; id: string; text: string; context?: string[] }
  | { kind: "copilot"; id: string; text: string }
  | {
      kind: "step";
      id: string;
      tool: string;
      title: string;
      detail: string;
      status: StepStatus;
      output?: string;
      image?: string;
    }
  | { kind: "notice"; id: string; text: string; tone: "neutral" | "danger" };

export interface Snapshot {
  ready: boolean;
  error: string | null;
  folders: string[];
  sites: string[];
  viewOnly: string[];
  defaultViewOnlyCount: number;
  mcpAccess: boolean;
  /** The server this computer works for; `null` for the runtime here. */
  server: {
    url: string;
    signedIn: boolean;
    signingIn: boolean;
    workspace: string | null;
    workspaces: Workspace[];
  } | null;
  /** The AI model this computer talks to; `null` while that is not known. */
  model: { connected: boolean; name: string | null } | null;
  schedules: (Schedule & { when: string })[];
  working: boolean;
  items: Item[];
  approval: PendingApproval | null;
  importOffer: ImportOfferView | null;
}

export interface ImportOfferView {
  id: string;
  file: string;
  source: ImportSource;
  counts: Record<string, number>;
  rows: { name: string; action: string; note: string }[];
  ignored: string[];
  skipped: string[];
  state: "ready" | "importing" | "done" | "failed";
  message?: string;
}

export type PendingApproval = Card & { callId: string; tool: string };

export type ShellEvent = "attention" | "yield" | "restore";

/** A person's account on a server (see `server.ts`). */
export interface Account {
  readonly url: string;
  restore(): Promise<boolean>;
  signIn(): Promise<void>;
  signOut(): Promise<void>;
  workspaces(): Promise<Workspace[]>;
  workspace(): string | null;
  choose(id: string): Promise<void>;
}

export interface HostOptions {
  /** Set when the runtime is a server rather than this computer. */
  account?: Account;
  api: CoreClient;
  rules: PathRules;
  browser: Browser;
  screen: ScreenDriver;
  publish(snapshot: Snapshot): void;
  signal(event: ShellEvent): void;
  /** Milliseconds between polls; shortened in tests. */
  pollMs?: number;
  yieldMs?: number;
}

type Decision = "approve" | "deny" | "cancel";

const TERMINAL = new Set(["completed", "failed", "cancelled"]);
const ORDER = ["update", "create", "duplicate", "invalid"];
const MAX_ITEMS = 200;
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

interface Active {
  runId: string;
  abort: AbortController;
  after: number;
}

export class Host {
  private readonly options: HostOptions;
  private signedIn = false;
  private signingIn = false;
  private workspaces: Workspace[] = [];
  private watching = false;
  private screenGranted = false;
  /** What the person picked on this computer. A runtime cannot add to it. */
  private grants: { folders: string[]; sites: string[] } | null = null;
  private folders: string[] = [];
  private sites: string[] = [];
  private viewOnly: string[] = [];
  private mcpAccess = false;
  private model: Snapshot["model"] = null;
  private schedules: Schedule[] = [];
  private items: Item[] = [];
  private approval: PendingApproval | null = null;
  private decide: ((decision: Decision) => void) | null = null;
  private offer:
    | (ImportOffer & { id: string; state: ImportOfferView["state"]; message?: string })
    | null = null;
  private conversationId: string | null = null;
  private active: Active | null = null;
  private ready = false;
  private error: string | null = null;
  private stopped = false;
  private readonly handled = new Set<string>();

  constructor(options: HostOptions) {
    this.options = options;
  }

  /** Each server workspace pairs this computer separately. */
  private get settingsFile(): string {
    const workspace = this.options.account?.workspace()?.replace(/[^0-9a-zA-Z-]/g, "");
    const name = workspace ? `agent-device-${workspace}.json` : "agent-device.json";
    return join(this.options.rules.dataDir, name);
  }

  /** The extra view-only sites; the browser tool reads this. */
  viewOnlySites = (): readonly string[] => this.viewOnly;

  async start(): Promise<void> {
    const account = this.options.account;
    if (account) {
      try {
        this.signedIn = await account.restore();
      } catch (error) {
        this.error = message(error);
      }
      if (!this.signedIn) {
        this.emit();
        return;
      }
    }
    await this.connect();
  }

  private async connect(): Promise<void> {
    try {
      const account = this.options.account;
      if (account) this.workspaces = await account.workspaces();
      else await this.options.api.signIn();
      await this.pairOnce();
      await this.refreshSettings();
      this.ready = true;
      this.error = null;
    } catch (error) {
      this.error = message(error);
    }
    this.emit();
    if (this.ready && !this.watching) {
      this.watching = true;
      void this.watch();
    }
  }

  /** Forget what belongs to the account or workspace that was open. */
  private reset(): void {
    this.ready = false;
    this.items = [];
    this.offer = null;
    this.conversationId = null;
    this.handled.clear();
    this.grants = null;
    this.folders = [];
    this.sites = [];
    this.schedules = [];
  }

  /** Returns when the browser has come back, or with the reason in the state. */
  async signIn(): Promise<void> {
    const account = this.options.account;
    if (!account || this.signingIn) return;
    this.signingIn = true;
    this.error = null;
    this.emit();
    try {
      await account.signIn();
      this.signedIn = true;
      await this.connect();
    } catch (error) {
      this.error = message(error);
    } finally {
      this.signingIn = false;
      this.emit();
    }
  }

  async signOut(): Promise<void> {
    const account = this.options.account;
    if (!account) return;
    await this.stop();
    await account.signOut();
    this.signedIn = false;
    this.workspaces = [];
    this.error = null;
    this.reset();
    this.emit();
  }

  async chooseWorkspace(id: string): Promise<void> {
    const account = this.options.account;
    if (!account || !this.signedIn) throw new Error("Sign in first.");
    if (this.active) throw new Error("Copilot is still working. Stop it first.");
    await account.choose(id);
    this.reset();
    await this.connect();
  }

  /** Reuse this computer's pairing; pair again only when it no longer works. */
  private async pairOnce(): Promise<void> {
    const api = this.options.api;
    const saved = await readFile(this.settingsFile, "utf8")
      .then(
        (raw) =>
          JSON.parse(raw) as {
            id?: string;
            token?: string;
            viewOnly?: string[];
            folders?: string[];
            sites?: string[];
          },
      )
      .catch(() => null);
    this.viewOnly = saved?.viewOnly ?? [];
    this.grants = saved?.folders ? { folders: saved.folders, sites: saved.sites ?? [] } : null;
    if (saved?.id && saved.token) {
      api.setDevice(saved.id, saved.token);
      try {
        await api.device();
        return;
      } catch (error) {
        if (!(error instanceof ApiError && error.status === 403)) throw error;
      }
    }
    const platform =
      this.options.rules.platform === "darwin"
        ? "macos"
        : this.options.rules.platform === "win32"
          ? "windows"
          : "linux";
    const paired = await api
      .pair(hostname().slice(0, 80) || "This computer", platform)
      .catch((error: unknown) => {
        // A server from before desktop pairing has no such route.
        if (this.options.account && error instanceof ApiError && error.status === 404)
          throw new Error("This server does not support Copilot on this computer yet.");
        throw error;
      });
    api.setDevice(paired.device.id, paired.token);
    await this.save(paired.device.id, paired.token);
  }

  private async save(id?: string, token?: string): Promise<void> {
    const previous = await readFile(this.settingsFile, "utf8")
      .then((raw) => JSON.parse(raw) as Record<string, unknown>)
      .catch(() => ({}));
    await mkdir(this.options.rules.dataDir, { recursive: true });
    await rm(this.settingsFile, { force: true });
    await writeFile(
      this.settingsFile,
      JSON.stringify({
        ...previous,
        ...(id ? { id, token } : {}),
        ...this.grants,
        viewOnly: this.viewOnly,
      }),
      { mode: 0o600 },
    );
  }

  private async refreshSettings(): Promise<void> {
    const device = await this.options.api.device();
    // The runtime on this computer is trusted to remember an earlier pairing's
    // choices; a server's word for them is never taken.
    this.grants ??= this.options.account
      ? { folders: [], sites: [] }
      : { folders: device.allowed_folders, sites: device.allowed_sites };
    this.folders = this.grants.folders;
    this.sites = this.grants.sites;
    await this.save();
    // The runtime tells the model which folders there are: keep it truthful.
    const same = (a: string[], b: string[]) => a.join("\n") === b.join("\n");
    if (!same(device.allowed_folders, this.folders) || !same(device.allowed_sites, this.sites))
      await this.options.api.setPermissions(this.folders, this.sites);
    this.schedules = await this.options.api.schedules();
    await this.refreshStatus();
  }

  private async refreshStatus(): Promise<void> {
    const status = await this.options.api.status().catch(() => null);
    this.mcpAccess = status?.mcp_access ?? false;
    const cloud = status?.cloud;
    this.model = cloud
      ? { connected: !!cloud.connected, name: cloud.connected ? (cloud.model ?? null) : null }
      : null;
  }

  async connectModel(baseUrl: string, model: string, key: string): Promise<void> {
    const url = baseUrl.trim();
    // A model running on this computer asks for no key.
    const onThisComputer = /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?(\/|$)/.test(url);
    const token = key.trim() || (onThisComputer ? "local" : "");
    if (!token) throw new Error("Enter the API key.");
    await this.options.api.connectModel({ base_url: url, model: model.trim(), token });
    await this.refreshStatus();
    this.emit();
  }

  async disconnectModel(): Promise<void> {
    await this.options.api.disconnectModel();
    await this.refreshStatus();
    this.emit();
  }

  snapshot(): Snapshot {
    return {
      ready: this.ready,
      error: this.error,
      folders: this.folders,
      sites: this.sites,
      viewOnly: this.viewOnly,
      defaultViewOnlyCount: DEFAULT_VIEW_ONLY.length,
      mcpAccess: this.mcpAccess,
      server: this.options.account
        ? {
            url: this.options.account.url,
            signedIn: this.signedIn,
            signingIn: this.signingIn,
            workspace: this.options.account.workspace(),
            workspaces: this.workspaces,
          }
        : null,
      model: this.model,
      schedules: this.schedules.map((s) => ({
        ...s,
        when: localSchedule(s.hour_utc, s.minute_utc, s.weekdays),
      })),
      working: this.active !== null,
      items: this.items,
      approval: this.approval,
      importOffer: this.offer && {
        id: this.offer.id,
        file: this.offer.file,
        source: this.offer.source,
        counts: this.offer.preview.counts,
        // Everything that will be written is listed, overwrites first.
        rows: [...this.offer.preview.items]
          .sort((a, b) => ORDER.indexOf(a.action) - ORDER.indexOf(b.action))
          .map((item) => ({
            name: item.name,
            action: item.action,
            note:
              item.errors[0] ??
              [
                item.action === "update" && item.changes.length
                  ? `Changes ${item.changes.join(", ").replaceAll("_", " ")}`
                  : "",
                item.warnings[0] ?? item.matched_name ?? "",
              ]
                .filter(Boolean)
                .join(". "),
          })),
        ignored: this.offer.ignored,
        skipped: this.offer.skipped,
        state: this.offer.state,
        message: this.offer.message,
      },
    };
  }

  private emit(): void {
    this.options.publish(this.snapshot());
  }

  private push(item: Item): void {
    this.items = [...this.items, item].slice(-MAX_ITEMS);
    this.emit();
  }

  private patch(
    id: string,
    patch: Partial<Extract<Item, { kind: "step" }>> | { text: string },
  ): void {
    this.items = this.items.map((item) =>
      item.id === id ? ({ ...item, ...patch } as Item) : item,
    );
    this.emit();
  }

  private notice(text: string, tone: "neutral" | "danger" = "neutral"): void {
    this.push({ kind: "notice", id: randomUUID(), text, tone });
  }

  // ── Tasks ─────────────────────────────────────────────────────────────────

  async send(text: string): Promise<void> {
    const task = text.trim();
    if (!task) return;
    if (this.options.account && !this.ready) throw new Error("Sign in to the server first.");
    if (this.active) throw new Error("Copilot is still working. Stop it first.");
    this.conversationId ??= await this.options.api.createConversation(task.slice(0, 80));
    this.push({ kind: "you", id: randomUUID(), text: task, context: [...this.folders] });
    const run = await this.options.api.startRun(this.conversationId, task);
    void this.follow(run.id);
  }

  newTask(): void {
    if (this.active) throw new Error("Copilot is still working. Stop it first.");
    this.conversationId = null;
    this.items = [];
    this.offer = null;
    this.emit();
  }

  async stop(): Promise<void> {
    const active = this.active;
    if (!active) return;
    active.abort.abort();
    this.decide?.("cancel");
    await this.options.api
      .cancel(active.runId)
      .catch((error) => this.notice(message(error), "danger"));
  }

  approve(callId: string): void {
    if (this.approval?.callId === callId) this.decide?.("approve");
  }

  deny(callId: string): void {
    if (this.approval?.callId === callId) this.decide?.("deny");
  }

  async dispose(): Promise<void> {
    this.stopped = true;
    this.active?.abort.abort();
    this.decide?.("cancel");
    await this.options.browser.close();
  }

  /** Follow one run until it ends. */
  async follow(runId: string, after = 0): Promise<void> {
    const active: Active = { runId, abort: new AbortController(), after };
    this.active = active;
    this.screenGranted = false;
    this.emit();
    const api = this.options.api;
    let failures = 0;
    let reviewNoted = false;
    try {
      while (!this.stopped && this.active === active) {
        try {
          for (const event of await api.events(runId, active.after)) this.apply(event, active);
          const run = await api.run(runId);
          if (run.status === "client_tool_pending") {
            for (const call of await api.openCalls()) {
              if (call.run_id === runId && !this.handled.has(call.id))
                await this.handle(call, active);
            }
          }
          if (run.status === "awaiting_approval" && !reviewNoted) {
            reviewNoted = true;
            this.notice(
              "A change to your books is waiting for you. Review it in LedgerMind, under Inbox.",
            );
            this.options.signal("attention");
          }
          if (TERMINAL.has(run.status)) {
            for (const event of await api.events(runId, active.after)) this.apply(event, active);
            break;
          }
          failures = 0;
        } catch (error) {
          if (++failures >= 5) {
            this.notice(`Lost contact with LedgerMind: ${message(error)}`, "danger");
            break;
          }
        }
        await sleep(this.options.pollMs ?? 500);
      }
    } finally {
      if (this.active === active) this.active = null;
      this.approval = null;
      this.emit();
    }
  }

  private apply(event: RunEvent, active: Active): void {
    active.after = Math.max(active.after, event.sequence);
    const data = event.data;
    switch (event.event_type) {
      case "message.delta": {
        const id = `${active.runId}:${String(data.turn)}`;
        const existing = this.items.find((item) => item.id === id);
        if (existing?.kind === "copilot")
          this.patch(id, { text: existing.text + String(data.delta) });
        else this.push({ kind: "copilot", id, text: String(data.delta) });
        break;
      }
      case "run.failed":
        this.notice(runErrorText(data), "danger");
        break;
      case "run.cancelled":
        this.notice("Stopped. Nothing else will run.");
        break;
      default:
        break;
    }
  }

  private async handle(call: ClientCall, active: Active): Promise<void> {
    this.handled.add(call.id);
    const api = this.options.api;
    const step = (title: string, detail: string, status: StepStatus) =>
      this.push({ kind: "step", id: call.id, tool: call.tool, title, detail, status });
    // Approved before this process knew of it: it may already have happened.
    if (call.state === "approved") {
      step("Interrupted action", call.tool, "failed");
      await api.result(call.id, false, {
        error: "outcome_unknown",
        detail: "The app restarted. Check what happened before retrying.",
      });
      return;
    }
    // This computer decides what may happen unasked, whatever the runtime says.
    if (call.approval === "free" && !this.mayRunUnasked(call.tool, call.arguments)) {
      const { title, detail } = asked(call.tool, call.arguments);
      step(title, detail, "failed");
      this.patch(call.id, { output: "This needs your approval, and none was asked for." });
      await api.result(call.id, false, { error: "approval_required" });
      return;
    }
    let prepared: Prepared;
    try {
      prepared = await prepare(this.environment(), call.tool, call.arguments);
    } catch (error) {
      const { title, detail } = asked(call.tool, call.arguments);
      step(title, detail, "failed");
      this.patch(call.id, { output: message(error) });
      if (call.approval === "free") await api.result(call.id, false, { error: message(error) });
      else await api.decide(call, false, {}, message(error));
      return;
    }
    if (call.approval === "ask") {
      step(prepared.title, prepared.detail, "waiting");
      const decision = await this.ask(call, prepared.card);
      if (decision === "cancel" || active.abort.signal.aborted) {
        this.patch(call.id, { status: "denied" });
        return;
      }
      if (decision === "approve" && call.tool === "machine_computer")
        this.screenGranted ||= ["screenshot", "zoom"].includes(String(call.arguments.action));
      const { title, facts, code } = prepared.card;
      await api.decide(call, decision === "approve", { title, facts, code: code ?? null });
      if (decision === "deny") {
        this.patch(call.id, { status: "denied" });
        return;
      }
      // The server carries out a schedule approval itself.
      if (call.tool === "machine_draft_schedule") {
        this.schedules = await api.schedules();
        this.patch(call.id, { status: "done" });
        return;
      }
      this.patch(call.id, { status: "running" });
    } else {
      step(prepared.title, prepared.detail, "running");
    }
    let outcome;
    // A run stopped elsewhere (the main app, an expiry) stops this action too.
    const watcher = setInterval(
      () => {
        void api
          .run(active.runId)
          .then((run) => {
            if (run.status !== "client_tool_pending") active.abort.abort();
          })
          .catch(() => undefined);
      },
      (this.options.pollMs ?? 500) * 2,
    );
    try {
      if (active.abort.signal.aborted) return;
      outcome = await prepared.run(active.abort.signal);
    } catch (error) {
      this.patch(call.id, { status: "failed", output: message(error) });
      await api.result(call.id, false, { error: message(error) }).catch(this.late);
      return;
    } finally {
      clearInterval(watcher);
    }
    const picture = outcome.shown ?? outcome.image;
    this.patch(call.id, {
      status: "done",
      output: outcome.output,
      ...(picture ? { image: `data:image/png;base64,${picture.toString("base64")}` } : {}),
    });
    await api.result(call.id, true, capResult(outcome.result), outcome.image).catch(this.late);
  }

  private mayRunUnasked(tool: string, args: Record<string, unknown>): boolean {
    switch (tool) {
      case "machine_list_files":
      case "machine_read_file":
      case "machine_preview_import":
      case "machine_browser_snapshot":
        return true;
      case "machine_browser_open": {
        const host = URL.parse(String(args.url))?.hostname;
        return !!host && this.sites.some((s) => host === s || host.endsWith(`.${s}`));
      }
      case "machine_computer": {
        const action = String(args.action);
        if (action === "cursor_position" || action === "wait") return true;
        return this.screenGranted && (action === "screenshot" || action === "zoom");
      }
      default:
        return false;
    }
  }

  /** A stopped run refuses late answers; that is expected. */
  private late = (error: unknown): void => {
    if (!(error instanceof ApiError && error.status === 409)) this.notice(message(error), "danger");
  };

  private ask(call: ClientCall, card: Card): Promise<Decision> {
    return new Promise((done) => {
      this.decide = (decision) => {
        this.decide = null;
        this.approval = null;
        this.emit();
        done(decision);
      };
      this.approval = { ...card, callId: call.id, tool: call.tool };
      this.emit();
      this.options.signal("attention");
    });
  }

  private environment(): Environment {
    return {
      folders: () => this.folders,
      rules: this.options.rules,
      browser: this.options.browser,
      screen: this.options.screen,
      withScreen: async (work) => {
        this.options.signal("yield");
        try {
          await sleep(this.options.yieldMs ?? 700);
          return await work();
        } finally {
          this.options.signal("restore");
        }
      },
      previewImport: (rows) => this.options.api.previewImport(rows),
      offerImport: (offer) => {
        this.offer = { ...offer, id: randomUUID(), state: "ready" };
        this.emit();
      },
    };
  }

  /** Pick up calls from runs this window did not start (schedules, or a
   * restart), whenever it is idle. */
  private async watch(): Promise<void> {
    while (!this.stopped) {
      await sleep((this.options.pollMs ?? 500) * 8);
      if (this.active || this.stopped || !this.ready) continue;
      try {
        const [call] = (await this.options.api.openCalls()).filter((c) => !this.handled.has(c.id));
        if (!call) continue;
        const run = await this.options.api.run(call.run_id);
        this.conversationId = run.conversation_id;
        this.notice("Continuing a task that is waiting for this computer.");
        this.options.signal("attention");
        void this.follow(run.id);
      } catch {
        /* the next tick tries again */
      }
    }
  }

  // ── Settings: only the person calls these, from the app window ─────────────

  async addFolder(path: string): Promise<void> {
    const check = await checkFolder(path, this.options.rules);
    if (!check.ok) throw new Error(check.reason);
    await this.setPermissions([...new Set([...this.folders, check.path])], this.sites);
  }

  async removeFolder(path: string): Promise<void> {
    await this.setPermissions(
      this.folders.filter((f) => f !== path),
      this.sites,
    );
  }

  async addSite(input: string): Promise<void> {
    const host = normaliseSite(input);
    if (!host) throw new Error("Enter a public site name, such as example.com.");
    await this.setPermissions(this.folders, [...new Set([...this.sites, host])]);
  }

  async removeSite(site: string): Promise<void> {
    await this.setPermissions(
      this.folders,
      this.sites.filter((s) => s !== site),
    );
  }

  private async setPermissions(folders: string[], sites: string[]): Promise<void> {
    const device = await this.options.api.setPermissions(folders, sites);
    this.folders = this.options.account ? folders : device.allowed_folders;
    this.sites = this.options.account ? sites : device.allowed_sites;
    this.grants = { folders: this.folders, sites: this.sites };
    await this.save();
    this.emit();
  }

  async addViewOnly(input: string): Promise<void> {
    const host = normaliseSite(input);
    if (!host) throw new Error("Enter a public site name, such as mybank.com.");
    this.viewOnly = [...new Set([...this.viewOnly, host])];
    await this.save();
    this.emit();
  }

  async removeViewOnly(site: string): Promise<void> {
    this.viewOnly = this.viewOnly.filter((s) => s !== site);
    await this.save();
    this.emit();
  }

  async setMcpAccess(enabled: boolean): Promise<void> {
    await this.options.api.setMcpAccess(enabled);
    this.mcpAccess = enabled;
    this.emit();
  }

  async setSchedule(id: string, active: boolean): Promise<void> {
    await this.options.api.setSchedule(id, active);
    this.schedules = await this.options.api.schedules();
    this.emit();
  }

  async deleteSchedule(id: string): Promise<void> {
    await this.options.api.deleteSchedule(id);
    this.schedules = await this.options.api.schedules();
    this.emit();
  }

  // ── Imports the person starts ─────────────────────────────────────────────

  /** `file` comes from the system file picker: the person chose it. */
  async previewImport(file: string, source: string, role: string): Promise<void> {
    if (!SOURCES.includes(source as ImportSource))
      throw new Error("Pick where the file came from.");
    const real = await resolveReal(file);
    const blocked = protectedReason(real, this.options.rules);
    if (blocked) throw new Error(blocked);
    const offer = await previewExport(
      this.environment(),
      real,
      source as ImportSource,
      role === "VENDOR" ? "VENDOR" : ("CUSTOMER" as Role),
    );
    this.environment().offerImport(offer);
  }

  /** The person pressed Import: commit what the preview marked new or changed. */
  async commitImport(offerId: string): Promise<void> {
    const offer = this.offer;
    if (!offer || offer.id !== offerId || offer.state === "importing" || offer.state === "done")
      return;
    const rows = new Map(offer.rows.map((row) => [row.row, row]));
    const chosen = offer.preview.items
      .filter((item) => item.action === "create" || item.action === "update")
      .map((item) => ({
        ...rows.get(item.row)!,
        action: item.action,
        ...(item.party_id ? { party_id: item.party_id } : {}),
        ...(item.row_version === null ? {} : { expected_version: item.row_version }),
      }));
    if (chosen.length === 0) throw new Error("There is nothing new to import.");
    offer.state = "importing";
    this.emit();
    try {
      // The key stays with the offer, so pressing again after a lost reply is safe.
      await this.options.api.importRows(chosen, `desktop-import-${offer.id}`);
      offer.state = "done";
      offer.message = `Imported ${chosen.length} ${chosen.length === 1 ? "contact" : "contacts"}.`;
    } catch (error) {
      offer.state = "failed";
      offer.message = message(error);
    }
    this.emit();
  }

  dismissImport(): void {
    this.offer = null;
    this.emit();
  }
}
