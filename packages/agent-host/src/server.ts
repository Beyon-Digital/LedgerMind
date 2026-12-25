// Signing in to a LedgerMind server, the way a native app does (RFC 8252): the
// person signs in with the auth service in their own browser, which comes back to
// a one-shot listener on this computer. The code is bound to this app by PKCE.
// Only the refresh token is kept, in a file the person's account alone can read,
// sealed with a key from the keychain where there is one.

import { createHash, randomBytes } from "node:crypto";
import { mkdir, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { readSaved, writeSaved } from "./sealed.ts";

/** The redirect registered for the desktop client with the auth service. */
export const CALLBACK_PORT = 47615;
const SIGN_IN_WAIT_MS = 5 * 60_000;
const SCOPES =
  "openid profile email ledger:read ledger:write tax:read tax:write media:read media:write workspace:read workspace:write copilot:write";

export interface ServerConfig {
  apiBaseUrl: string;
  issuer: string;
  audience: string;
  clientId: string;
}

export interface Workspace {
  id: string;
  name: string;
}

const LOOPBACK = new Set(["127.0.0.1", "localhost", "[::1]"]);

/** An address a token may be sent to: https, or plain http on this computer. */
function safe(address: string): string {
  const url = new URL(address);
  const local = url.protocol === "http:" && LOOPBACK.has(url.hostname);
  if ((url.protocol !== "https:" && !local) || url.username || url.password)
    throw new Error("The server's sign-in settings must use https.");
  return address.replace(/\/+$/, "");
}

/** What the server publishes about its sign-in; an operator's file stands in
 * when the server publishes nothing. */
export async function serverConfig(
  server: string,
  dataDir: string,
  fetchImpl: typeof fetch = fetch,
): Promise<ServerConfig> {
  type Published = {
    apiBaseUrl?: string;
    authIssuerUrl?: string;
    authAudience?: string;
    desktopClientId?: string;
  };
  const complete = (value: Published | null) =>
    value?.authIssuerUrl && value.desktopClientId ? value : null;
  const published = await fetchImpl(`${server}/runtime-config.json`, {
    redirect: "error",
    signal: AbortSignal.timeout(15_000),
  })
    .then(async (response) => (response.ok ? ((await response.json()) as Published) : null))
    .catch(() => null);
  const value =
    complete(published) ??
    complete(
      await readFile(join(dataDir, "server-auth.json"), "utf8")
        .then((raw) => JSON.parse(raw) as Published)
        .catch(() => null),
    );
  if (!value)
    throw new Error("This server does not offer sign-in for Copilot on this computer yet.");
  return {
    apiBaseUrl: safe(value.apiBaseUrl || server),
    issuer: safe(value.authIssuerUrl!),
    audience: value.authAudience ?? "",
    clientId: value.desktopClientId!,
  };
}

export class ServerSession {
  /** The runtime is not on this computer. */
  readonly local = false;
  readonly url: string;
  private readonly dataDir: string;
  private readonly key: Buffer | null;
  private readonly openBrowser: (url: string) => void;
  private readonly fetch: typeof fetch;
  private readonly port: number;
  private readonly waitMs: number;
  private config: ServerConfig | null = null;
  private access: string | null = null;
  private saved: { refresh?: string; workspace?: string } = {};

  constructor(options: {
    server: string;
    dataDir: string;
    /** Seals what is saved; without one it is a file only the person can read. */
    key?: Buffer | null;
    openBrowser: (url: string) => void;
    fetch?: typeof fetch;
    port?: number;
    waitMs?: number;
  }) {
    this.url = safe(options.server);
    this.dataDir = options.dataDir;
    this.key = options.key ?? null;
    this.openBrowser = options.openBrowser;
    this.fetch = options.fetch ?? fetch;
    this.port = options.port ?? CALLBACK_PORT;
    this.waitMs = options.waitMs ?? SIGN_IN_WAIT_MS;
  }

  /** Where the API answers. */
  get origin(): string {
    return this.config?.apiBaseUrl ?? this.url;
  }

  private get file(): string {
    return join(this.dataDir, "server-session.json");
  }

  private async keep(): Promise<void> {
    await mkdir(this.dataDir, { recursive: true });
    await writeSaved(this.file, JSON.stringify(this.saved), this.key);
  }

  /** Whether the person is still signed in from before. */
  async restore(): Promise<boolean> {
    this.config = await serverConfig(this.url, this.dataDir, this.fetch);
    const saved = await readSaved(this.file, this.key);
    this.saved = saved ? (JSON.parse(saved) as { refresh?: string; workspace?: string }) : {};
    if (!this.saved.refresh) return false;
    try {
      await this.renew();
      return true;
    } catch (error) {
      if (error instanceof SignedOut) return false;
      throw error;
    }
  }

  private async token(form: Record<string, string>): Promise<void> {
    const config = this.config!;
    const response = await this.fetch(`${config.issuer}/oauth/token`, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      redirect: "error",
      signal: AbortSignal.timeout(15_000),
      body: new URLSearchParams({
        client_id: config.clientId,
        ...(config.audience ? { resource: config.audience } : {}),
        ...form,
      }),
    });
    if (response.status === 400 || response.status === 401) {
      this.access = null;
      delete this.saved.refresh;
      await this.keep();
      throw new SignedOut();
    }
    if (!response.ok) throw new Error("The sign-in service is unavailable. Try again shortly.");
    const result = (await response.json()) as { access_token?: string; refresh_token?: string };
    if (!result.access_token) throw new Error("The sign-in service returned no access token.");
    this.access = result.access_token;
    if (result.refresh_token) this.saved.refresh = result.refresh_token;
    await this.keep();
  }

  async renew(): Promise<void> {
    if (!this.saved.refresh) throw new SignedOut();
    await this.token({ grant_type: "refresh_token", refresh_token: this.saved.refresh });
  }

  headers(): Record<string, string> {
    return {
      authorization: `Bearer ${this.access ?? ""}`,
      ...(this.saved.workspace ? { "x-tenant-id": this.saved.workspace } : {}),
    };
  }

  /** The person's own browser does the signing in. */
  async signIn(): Promise<void> {
    this.config ??= await serverConfig(this.url, this.dataDir, this.fetch);
    const config = this.config;
    const verifier = randomBytes(32).toString("base64url");
    const state = randomBytes(16).toString("base64url");
    const callback = await listen(this.port, state, this.waitMs);
    try {
      this.openBrowser(
        `${config.issuer}/oauth/authorize?${new URLSearchParams({
          response_type: "code",
          client_id: config.clientId,
          redirect_uri: callback.redirectUri,
          scope: SCOPES,
          code_challenge: createHash("sha256").update(verifier).digest("base64url"),
          code_challenge_method: "S256",
          state,
          ...(config.audience ? { resource: config.audience } : {}),
        })}`,
      );
      await this.token({
        grant_type: "authorization_code",
        code: await callback.code,
        code_verifier: verifier,
        redirect_uri: callback.redirectUri,
      });
    } finally {
      callback.close();
    }
  }

  async signOut(): Promise<void> {
    const refresh = this.saved.refresh;
    this.access = null;
    this.saved = {};
    await rm(this.file, { force: true });
    if (!refresh || !this.config) return;
    await this.fetch(`${this.config.issuer}/oauth/revoke`, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      redirect: "error",
      signal: AbortSignal.timeout(10_000),
      body: new URLSearchParams({ token: refresh, client_id: this.config.clientId }),
    }).catch(() => undefined);
  }

  /** The workspaces the person belongs to there; one is chosen. */
  async workspaces(): Promise<Workspace[]> {
    const response = await this.fetch(`${this.origin}/auth/tenants`, {
      headers: { authorization: `Bearer ${this.access ?? ""}` },
      redirect: "error",
      signal: AbortSignal.timeout(15_000),
    });
    if (!response.ok) throw new Error("The server did not list your workspaces.");
    const body = (await response.json()) as {
      tenant_mappings?: { tenant_id: string; label?: string; name?: string }[];
      active_tenant_context?: string;
    };
    const list = (body.tenant_mappings ?? [])
      .filter((m) => /^[0-9a-zA-Z-]{1,64}$/.test(m.tenant_id))
      .map((m) => ({ id: m.tenant_id, name: m.label ?? m.name ?? m.tenant_id }));
    const known = (id?: string) => list.some((w) => w.id === id);
    if (!known(this.saved.workspace)) {
      const active = body.active_tenant_context;
      this.saved.workspace = known(active) ? active : list[0]?.id;
      await this.keep();
    }
    this.listed = list;
    return list;
  }

  private listed: Workspace[] = [];

  workspace(): string | null {
    return this.saved.workspace ?? null;
  }

  async choose(id: string): Promise<void> {
    if (!this.listed.some((w) => w.id === id)) throw new Error("You are not in that workspace.");
    this.saved.workspace = id;
    await this.keep();
  }
}

/** The person has to sign in again. */
export class SignedOut extends Error {
  constructor() {
    super("Sign in to the server again.");
  }
}

/** Wait on this computer for the browser to come back with the code. */
async function listen(
  port: number,
  state: string,
  waitMs: number,
): Promise<{ redirectUri: string; code: Promise<string>; close: () => void }> {
  let resolve!: (code: string) => void;
  let reject!: (error: Error) => void;
  const code = new Promise<string>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  // Observed by whoever awaits it; this only keeps an early failure handled.
  code.catch(() => undefined);
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? "/", "http://127.0.0.1");
    // Anything that is not this sign-in's answer is ignored, not trusted.
    if (url.pathname !== "/callback" || url.searchParams.get("state") !== state) {
      response.writeHead(404).end();
      return;
    }
    const value = url.searchParams.get("code");
    response.writeHead(200, { "content-type": "text/plain; charset=utf-8" });
    response.end(
      value
        ? "Signed in. You can close this tab and return to LedgerMind."
        : "Sign-in did not finish. Return to LedgerMind and try again.",
    );
    if (value) resolve(value);
    else reject(new Error("Sign-in was not finished."));
  });
  await new Promise<void>((done, fail) => {
    server.once("error", () =>
      fail(new Error("Another sign-in is already waiting. Close it and try again.")),
    );
    server.listen(port, "127.0.0.1", done);
  });
  const timer = setTimeout(() => reject(new Error("Sign-in was not finished.")), waitMs);
  return {
    redirectUri: `http://127.0.0.1:${(server.address() as AddressInfo).port}/callback`,
    code,
    close: () => {
      clearTimeout(timer);
      server.close();
      server.closeAllConnections();
    },
  };
}
