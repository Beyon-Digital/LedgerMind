// The agent's browser: Vercel Labs `agent-browser`, driven through its CLI in a
// session of its own. It never reuses the person's browser profile, never reads
// their agent-browser configuration, and every address is checked again after
// navigation, because a page can redirect.

import { execFile } from "node:child_process";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { checkUrl, isViewOnly } from "../policy/urls.ts";
import { commandEnv } from "./terminal.ts";

// A daemon of this process's own, so none left over from an earlier launch (and
// its settings) is ever reused.
const SESSION = [
  "--namespace",
  `ledgermind-${process.pid}`,
  "--session",
  "agent",
  "--idle-timeout",
  "10m",
];
const MAX_SNAPSHOT_CHARS = 24_000;
const REF = /^@?e\d{1,6}$/;
const KEY = /^[A-Za-z0-9+_][A-Za-z0-9+_-]{0,39}$/;

export type Exec = (args: string[]) => Promise<{ stdout: string; stderr: string; code: number }>;

export function cliExec(
  binary: string,
  workDir: string,
  source: NodeJS.ProcessEnv = process.env,
): Exec {
  const config = join(workDir, "agent-browser.json");
  return async (args) => {
    await mkdir(workDir, { recursive: true });
    await writeFile(config, "{}", { mode: 0o600 });
    // No AGENT_BROWSER_* from the person's shell: profiles, extensions, proxies
    // and plugins there must not shape what the agent drives.
    const env = { ...commandEnv(source, process.platform), AGENT_BROWSER_CONFIG: config };
    return new Promise((done) => {
      execFile(
        binary,
        args,
        { cwd: workDir, env, timeout: 90_000, maxBuffer: 8 * 1024 * 1024, windowsHide: true },
        (error, stdout, stderr) => {
          const code = error ? (typeof error.code === "number" ? error.code : 1) : 0;
          done({ stdout, stderr: stderr || (error?.message ?? ""), code });
        },
      );
    });
  };
}

interface Reply {
  success?: boolean;
  data?: unknown;
  error?: unknown;
}

/** The CLI's last line of `--json` output, or null when it is not JSON. */
function parseReply(stdout: string): Reply | null {
  try {
    return JSON.parse(stdout.trim().split("\n").pop() ?? "") as Reply;
  } catch {
    return null;
  }
}

export interface PageElement {
  ref: string;
  label: string;
}

export class Browser {
  private refs = new Map<string, string>();
  private started = false;
  private readonly exec: Exec;
  private readonly workDir: string;
  private readonly viewOnly: () => readonly string[];
  private readonly proxy: (() => Promise<string>) | null;

  constructor(
    exec: Exec,
    workDir: string,
    viewOnly: () => readonly string[],
    proxy: (() => Promise<string>) | null = null,
  ) {
    this.exec = exec;
    this.workDir = workDir;
    this.viewOnly = viewOnly;
    this.proxy = proxy;
  }

  /** `words` is the command and its fixed arguments. `value`, which may come
   * from the model, goes after `--`: before it, the CLI reads anything starting
   * with `--` as one of its own global options. */
  private async run(words: string[], value?: string): Promise<Record<string, unknown>> {
    // Loopback is not exempt from the proxy, so it is refused like the rest.
    const proxy = this.proxy
      ? ["--proxy", await this.proxy(), "--proxy-bypass", "<-loopback>"]
      : [];
    const args = [
      ...SESSION,
      ...proxy,
      "--headed",
      "--json",
      ...words,
      ...(value === undefined ? [] : ["--", value]),
    ];
    const { stdout, stderr, code } = await this.exec(args);
    const parsed = parseReply(stdout);
    if (code !== 0 || !parsed || parsed.success === false) {
      const reason =
        typeof parsed?.error === "string" ? parsed.error : stderr.trim() || stdout.trim();
      throw new Error(`The browser could not do that: ${reason.slice(0, 400) || `exit ${code}`}`);
    }
    return (parsed.data ?? {}) as Record<string, unknown>;
  }

  async currentUrl(): Promise<string> {
    const data = await this.run(["get", "url"]);
    return typeof data.url === "string" ? data.url : "";
  }

  /** Leave a page the agent must not be on. */
  private async assertAllowedPage(): Promise<{ url: string; host: string }> {
    const url = await this.currentUrl();
    if (url === "about:blank" || url === "") throw new Error("No page is open.");
    const check = checkUrl(url);
    if (!check.ok) {
      await this.run(["open"], "about:blank").catch(() => undefined);
      throw new Error(check.reason);
    }
    return { url, host: check.host };
  }

  async open(url: string) {
    const check = checkUrl(url);
    if (!check.ok) throw new Error(check.reason);
    await this.run(["open"], url);
    this.started = true;
    this.refs.clear();
    const page = await this.assertAllowedPage();
    const title = (await this.run(["get", "title"]).catch(() => ({}) as Record<string, unknown>))
      .title;
    return {
      url: page.url,
      title: typeof title === "string" ? title : "",
      view_only: isViewOnly(page.host, this.viewOnly()),
    };
  }

  /** Re-read the page's elements and remember what each ref names. */
  private async readElements(): Promise<Record<string, unknown>> {
    const data = await this.run(["snapshot", "-i"]);
    this.refs = new Map(
      Object.entries((data.refs ?? {}) as Record<string, { role?: string; name?: string }>).map(
        ([ref, element]) => [
          ref,
          [element.role, element.name ? `"${element.name}"` : ""].filter(Boolean).join(" "),
        ],
      ),
    );
    return data;
  }

  async snapshot() {
    const page = await this.assertAllowedPage();
    const data = await this.readElements();
    const tree = typeof data.snapshot === "string" ? data.snapshot : JSON.stringify(data);
    return {
      url: page.url,
      untrusted_page_content: tree.slice(0, MAX_SNAPSHOT_CHARS),
      truncated: tree.length > MAX_SNAPSHOT_CHARS,
    };
  }

  /** What a click or fill would hit, for the approval card. Refuses view-only
   * sites and refs that no snapshot named. */
  async target(ref: string): Promise<PageElement & { url: string }> {
    if (!REF.test(ref)) throw new Error("Use an element ref from the latest snapshot.");
    const key = ref.replace(/^@/, "");
    const page = await this.assertMayType();
    const label = this.refs.get(key);
    if (label === undefined)
      throw new Error("That element is not in the latest snapshot. Take a new snapshot.");
    return { ref: `@${key}`, label, url: page.url };
  }

  async assertMayType() {
    const page = await this.assertAllowedPage();
    if (isViewOnly(page.host, this.viewOnly())) {
      throw new Error(`${page.host} is view-only for the agent. Do this step yourself.`);
    }
    return page;
  }

  /** The page must still be the one the person approved acting on. */
  private async assertSamePage(approvedUrl: string) {
    const page = await this.assertMayType();
    if (page.url !== approvedUrl)
      throw new Error("The page changed after you reviewed it. Nothing was done.");
  }

  /** The element must still be what the card named: a page can relabel or swap
   * it while the person is reading. */
  private async assertSameElement(approved: PageElement & { url: string }) {
    await this.assertSamePage(approved.url);
    await this.readElements();
    if (this.refs.get(approved.ref.replace(/^@/, "")) !== approved.label) {
      throw new Error("That element changed after you reviewed it. Nothing was done.");
    }
  }

  async click(approved: PageElement & { url: string }) {
    await this.assertSameElement(approved);
    await this.run(["click"], approved.ref);
    this.refs.clear();
    return { clicked: approved.ref, url: await this.currentUrl() };
  }

  async fill(approved: PageElement & { url: string }, text: string) {
    await this.assertSameElement(approved);
    await this.run(["fill", approved.ref], text);
    this.refs.clear();
    return { filled: approved.ref };
  }

  async press(key: string, approvedUrl: string) {
    if (!KEY.test(key)) throw new Error("That is not a key name.");
    await this.assertSamePage(approvedUrl);
    await this.run(["press"], key);
    this.refs.clear();
    return { pressed: key, url: await this.currentUrl() };
  }

  /** A PNG of the page, or null when it cannot be taken. */
  async screenshot(): Promise<Buffer | null> {
    if (!this.started) return null;
    const file = join(this.workDir, "page.png");
    try {
      await this.run(["screenshot"], file);
      return await readFile(file);
    } catch {
      return null;
    } finally {
      await rm(file, { force: true });
    }
  }

  async close(): Promise<void> {
    if (!this.started) return;
    this.started = false;
    await this.run(["close"]).catch(() => undefined);
  }
}
