// Signing in to a server, against a stand-in for the auth service and the API.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtemp, readFile, rm, stat, writeFile } from "node:fs/promises";
import { createServer, type IncomingMessage } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { type TestContext } from "node:test";
import { CoreClient, type ClientAuth } from "../src/api.ts";
import { serverConfig, ServerSession } from "../src/server.ts";

const body = async (request: IncomingMessage) => {
  let text = "";
  for await (const chunk of request) text += chunk;
  return new URLSearchParams(text);
};

/** One server that is the web app, the auth service and the API. */
async function standIn(t: TestContext) {
  const log: string[] = [];
  let challenge = "";
  let refresh = 0;
  let valid = new Set<string>();
  let origin = "";
  const server = createServer((request, response) => {
    void (async () => {
      const url = new URL(request.url!, origin);
      const json = (status: number, value: unknown) => {
        response.writeHead(status, { "content-type": "application/json" });
        response.end(JSON.stringify(value));
      };
      if (url.pathname === "/runtime-config.json") {
        return json(200, {
          apiBaseUrl: "",
          authIssuerUrl: origin,
          authAudience: "ledgermind-api",
          desktopClientId: "ledgermind-desktop",
        });
      }
      if (url.pathname === "/oauth/token") {
        const form = await body(request);
        assert.equal(form.get("client_id"), "ledgermind-desktop");
        if (form.get("grant_type") === "authorization_code") {
          const made = createHash("sha256").update(form.get("code_verifier")!).digest("base64url");
          if (made !== challenge || form.get("code") !== "good")
            return json(400, { error: "invalid_grant" });
        } else if (!valid.has(form.get("refresh_token")!)) {
          return json(400, { error: "invalid_grant" });
        }
        log.push(`token:${form.get("grant_type")}`);
        const next = `refresh-${++refresh}`;
        valid = new Set([next]);
        return json(200, {
          access_token: `access-${refresh}`,
          refresh_token: next,
          expires_in: 60,
        });
      }
      if (url.pathname === "/oauth/revoke") {
        log.push("revoke");
        valid.delete((await body(request)).get("token")!);
        return json(200, {});
      }
      if (url.pathname === "/auth/tenants") {
        log.push(`tenants:${request.headers.authorization}`);
        return json(200, {
          tenant_mappings: [
            { tenant_id: "11111111-1111-1111-1111-111111111111", label: "Shop" },
            { tenant_id: "22222222-2222-2222-2222-222222222222", name: "Studio" },
          ],
          active_tenant_context: "22222222-2222-2222-2222-222222222222",
        });
      }
      json(404, {});
    })();
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  const dataDir = await mkdtemp(join(tmpdir(), "lm-server-"));
  t.after(async () => {
    server.close();
    await rm(dataDir, { recursive: true, force: true });
  });
  /** The person's browser: approves, and comes back to the app. */
  const browser =
    (answer: Record<string, string> = {}) =>
    (address: string) => {
      const authorize = new URL(address);
      challenge = authorize.searchParams.get("code_challenge")!;
      assert.equal(authorize.searchParams.get("code_challenge_method"), "S256");
      assert.equal(authorize.searchParams.get("resource"), "ledgermind-api");
      const back = new URL(authorize.searchParams.get("redirect_uri")!);
      assert.equal(back.hostname, "127.0.0.1");
      const query = { code: "good", state: authorize.searchParams.get("state")!, ...answer };
      for (const [key, value] of Object.entries(query)) back.searchParams.set(key, value);
      void fetch(back).catch(() => undefined);
    };
  return { origin, dataDir, log, browser, forget: () => (valid = new Set()) };
}

test("signs in through the browser, picks a workspace and stays signed in", async (t) => {
  const s = await standIn(t);
  const open = () =>
    new ServerSession({ server: s.origin, dataDir: s.dataDir, openBrowser: s.browser(), port: 0 });
  const session = open();
  assert.equal(await session.restore(), false);
  await session.signIn();
  assert.equal(session.origin, s.origin);
  const places = await session.workspaces();
  assert.deepEqual(
    places.map((p) => p.name),
    ["Shop", "Studio"],
  );
  assert.equal(session.workspace(), "22222222-2222-2222-2222-222222222222");
  assert.deepEqual(session.headers(), {
    authorization: "Bearer access-1",
    "x-tenant-id": "22222222-2222-2222-2222-222222222222",
  });
  await session.choose("11111111-1111-1111-1111-111111111111");
  await assert.rejects(session.choose("elsewhere"));

  const file = join(s.dataDir, "server-session.json");
  if (process.platform !== "win32") assert.equal((await stat(file)).mode & 0o777, 0o600);
  assert.doesNotMatch(await readFile(file, "utf8"), /access-/, "only the refresh token is kept");

  // The next launch needs no browser, and keeps the choice.
  const again = open();
  assert.equal(await again.restore(), true);
  assert.equal(again.workspace(), "11111111-1111-1111-1111-111111111111");

  await again.signOut();
  assert.ok(s.log.includes("revoke"));
  await assert.rejects(readFile(file, "utf8"));
  assert.equal(await open().restore(), false);
});

test("an answer that is not for this sign-in is refused", async (t) => {
  const s = await standIn(t);
  const session = new ServerSession({
    server: s.origin,
    dataDir: s.dataDir,
    openBrowser: s.browser({ state: "someone-elses" }),
    port: 0,
    waitMs: 300,
  });
  await session.restore();
  await assert.rejects(session.signIn(), /not finished/);
  assert.ok(!s.log.some((line) => line.startsWith("token:")));
});

test("a sign-in the server no longer honours is forgotten", async (t) => {
  const s = await standIn(t);
  const options = { server: s.origin, dataDir: s.dataDir, openBrowser: s.browser(), port: 0 };
  const session = new ServerSession(options);
  await session.restore();
  await session.signIn();
  s.forget();
  assert.equal(await new ServerSession(options).restore(), false);
});

test("sign-in settings come from the server or the operator, over https", async (t) => {
  const dataDir = await mkdtemp(join(tmpdir(), "lm-config-"));
  t.after(() => rm(dataDir, { recursive: true, force: true }));
  const html = (async () =>
    new Response("<!doctype html>", {
      headers: { "content-type": "text/html" },
    })) as typeof fetch;
  await assert.rejects(serverConfig("https://app.example.com", dataDir, html), /does not offer/);

  const file = join(dataDir, "server-auth.json");
  const settings = {
    apiBaseUrl: "https://api.example.com/",
    authIssuerUrl: "https://id.example.com",
    authAudience: "aud",
    desktopClientId: "desk",
  };
  await writeFile(file, JSON.stringify(settings));
  assert.deepEqual(await serverConfig("https://app.example.com", dataDir, html), {
    apiBaseUrl: "https://api.example.com",
    issuer: "https://id.example.com",
    audience: "aud",
    clientId: "desk",
  });
  for (const unsafe of [
    { authIssuerUrl: "http://id.example.com" },
    { apiBaseUrl: "http://api.example.com" },
    { authIssuerUrl: "https://user:pw@id.example.com" },
  ]) {
    await writeFile(file, JSON.stringify({ ...settings, ...unsafe }));
    await assert.rejects(serverConfig("https://app.example.com", dataDir, html), /https/);
  }
});

test("a server is never asked for this computer's model or MCP settings", async () => {
  const seen: string[] = [];
  const auth: ClientAuth = {
    origin: "https://api.example.com",
    local: false,
    renew: async () => undefined,
    headers: () => ({ authorization: "Bearer a" }),
  };
  const client = new CoreClient(auth, (async (url) => {
    seen.push(String(url));
    return new Response("{}");
  }) as typeof fetch);
  assert.deepEqual(await client.status(), {});
  assert.deepEqual(seen, []);
});
