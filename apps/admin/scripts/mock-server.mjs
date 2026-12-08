#!/usr/bin/env node
/**
 * Dev-only mock of the admin API (docs/admin/api-contract.md) for driving the SPA in a
 * browser without apps/core. Data is in memory and resets when the process restarts.
 *
 *   npm run mock -w @finops/admin          # listens on :8111 (8101 is the compose API)
 *   MOCK_PORT=8121 npm run mock -w @finops/admin
 *
 * Any bearer token is accepted (scope claims are ignored). Two tokens exercise error
 * screens: "dev-non-admin" gets 403 FORBIDDEN, "dev-expired" gets 401 UNAUTHENTICATED.
 *
 * It also plays the authorization server for the sign-in and sign-out flows, so the whole
 * loop can be exercised without the real auth service (set VITE_AUTH_ISSUER_URL to this
 * origin): /oauth/authorize redirects straight back with a code, /oauth/token returns an
 * access, id and refresh token (code "non-admin" returns the 403 token, MOCK_TOKEN_DELAY_MS
 * slows the exchange), /oauth/revoke answers 200 and /oauth/end_session redirects to the
 * registered post-logout URI. Tokens are never printed.
 * MOCK_LATENCY_MS delays every API answer except /me, which MOCK_ME_LATENCY_MS delays
 * (both default 0), so loading skeletons and the account check can be inspected.
 * AI usage states: every seventh tenant has no runs, provisioning and failed tenants answer
 * `available: false`, MOCK_AI_USAGE_FAIL=1 answers `/tenants/{id}/ai-usage` with 503, and
 * MOCK_AI_SKIPPED=<n> reports n skipped workspaces (and a capped sample) on the overview.
 * Model discovery contacts no provider: the names are made up, and the answer says so in
 * `host`, which the wizard shows beside the count.
 * Needs Node 22.18+ (runs the TypeScript backend through built-in type stripping).
 */
import { createServer } from "node:http";

import { createFakeBackend } from "../src/test/fake-backend.ts";

const port = Number(process.env.MOCK_PORT ?? 8111);
const backend = createFakeBackend();

const latencyMs = Number(process.env.MOCK_LATENCY_MS ?? 0);
const meLatencyMs = Number(process.env.MOCK_ME_LATENCY_MS ?? 0);
const tokenDelayMs = Number(process.env.MOCK_TOKEN_DELAY_MS ?? 0);
const aiUsageFails = process.env.MOCK_AI_USAGE_FAIL === "1";
const aiSkipped = Number(process.env.MOCK_AI_SKIPPED ?? 0);
const localOrigin = /^http:\/\/(localhost|127\.0\.0\.1):\d+\//;

const cors = {
  "access-control-allow-origin": "*",
  "access-control-allow-headers": "authorization, content-type",
  "access-control-allow-methods": "GET, POST, PUT, PATCH, DELETE, OPTIONS",
  "access-control-max-age": "600",
};

function send(response, status, body) {
  const text = body === undefined ? "" : JSON.stringify(body);
  response.writeHead(status, { ...cors, "content-type": "application/json" });
  response.end(status === 204 ? undefined : text);
}

function redirect(response, location) {
  response.writeHead(302, { ...cors, location });
  response.end();
}

/** Stand-in for the authorization server's endpoints. Returns true when it handled the request. */
function handleOauth(request, response, url, raw) {
  const path = url.pathname;
  if (request.method === "GET" && path === "/oauth/authorize") {
    const target = url.searchParams.get("redirect_uri") ?? "";
    if (!localOrigin.test(target)) {
      send(response, 400, { error: "invalid_redirect_uri" });
      return true;
    }
    const next = new URL(target);
    next.searchParams.set("code", process.env.MOCK_CODE ?? "mock-code");
    next.searchParams.set("state", url.searchParams.get("state") ?? "");
    redirect(response, next.toString());
    return true;
  }
  if (request.method === "POST" && path === "/oauth/token") {
    const form = new URLSearchParams(raw);
    setTimeout(() => {
      const nonAdmin = form.get("code") === "non-admin";
      send(response, 200, {
        access_token: nonAdmin ? "dev-non-admin" : "mock-access-token",
        id_token: "mock-id-token",
        refresh_token: "mock-refresh-token",
        token_type: "Bearer",
        expires_in: 900,
      });
      console.log(`POST /oauth/token -> 200 (grant ${form.get("grant_type")})`);
    }, tokenDelayMs);
    return true;
  }
  if (request.method === "POST" && path === "/oauth/revoke") {
    const form = new URLSearchParams(raw);
    response.writeHead(200, cors);
    response.end();
    console.log(`POST /oauth/revoke -> 200 (hint ${form.get("token_type_hint")})`);
    return true;
  }
  if (request.method === "GET" && path === "/oauth/end_session") {
    const target = url.searchParams.get("post_logout_redirect_uri") ?? "";
    console.log("GET /oauth/end_session -> 302");
    if (!localOrigin.test(target) || !url.searchParams.get("id_token_hint")) {
      send(response, 200, { signed_out: true });
      return true;
    }
    const next = new URL(target);
    const state = url.searchParams.get("state");
    if (state) next.searchParams.set("state", state);
    redirect(response, next.toString());
    return true;
  }
  return false;
}

const server = createServer((request, response) => {
  if (request.method === "OPTIONS") {
    response.writeHead(204, cors);
    response.end();
    return;
  }
  const chunks = [];
  request.on("data", (chunk) => chunks.push(chunk));
  request.on("end", () => {
    const url = new URL(request.url ?? "/", "http://mock.local");
    if (url.pathname.startsWith("/oauth/")) {
      if (handleOauth(request, response, url, Buffer.concat(chunks).toString("utf8"))) return;
    }
    const header = request.headers.authorization ?? "";
    const bearer = header.startsWith("Bearer ") ? header.slice(7) : null;
    let body;
    const raw = Buffer.concat(chunks).toString("utf8");
    if (raw) {
      try {
        body = JSON.parse(raw);
      } catch {
        send(response, 422, { error: { code: "INVALID", message: "Body must be valid JSON." } });
        return;
      }
    }
    if (bearer === "dev-non-admin") {
      send(response, 403, { error: { code: "FORBIDDEN", message: "The platform:admin scope is required." } });
      return;
    }
    if (bearer === "dev-expired") {
      send(response, 401, { error: { code: "UNAUTHENTICATED", message: "The token has expired." } });
      return;
    }
    if (aiUsageFails && /\/admin\/tenants\/[^/]+\/ai-usage(\?|$)/.test(request.url ?? "")) {
      send(response, 503, {
        error: {
          code: "DEPENDENCY_UNAVAILABLE",
          message: "The workspace database did not answer in time.",
        },
      });
      return;
    }
    const result = backend.handle(request.method ?? "GET", request.url ?? "/", body, bearer);
    if (aiSkipped > 0 && result.status === 200 && (request.url ?? "").includes("/metrics/overview")) {
      result.body.ai.skipped_tenants = aiSkipped;
      result.body.ai.capped = true;
    }
    if (result.status === 200 && url.pathname.endsWith("/admin/ai/models/discover")) {
      result.body.host = `sample data (nothing was sent to ${result.body.host})`;
    }
    // MOCK_LATENCY_MS slows API answers so loading skeletons and pending buttons can be seen.
    const isMe = /\/admin\/me(\?|$)/.test(request.url ?? "");
    setTimeout(() => send(response, result.status, result.body), isMe ? meLatencyMs : latencyMs);
    console.log(`${request.method} ${request.url} -> ${result.status}`);
  });
});

server.listen(port, "127.0.0.1", () => {
  console.log(`Admin API mock listening on http://127.0.0.1:${port}/api/v2/admin`);
});
