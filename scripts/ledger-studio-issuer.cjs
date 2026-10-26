#!/usr/bin/env node
/* Synthetic loopback issuer for LedgerMind integration verification only.
 * RSA keys, codes, refresh families and hosted cookies live only in memory.
 * No real identity provider, credential, or external service is contacted.
 * Start: node scripts/ledger-studio-issuer.cjs [--port 18082|0]
 * The single readiness line contains public metadata, never bearer values.
 * POST /__test__/control configures synthetic TTLs and one-shot post-commit
 * hold/loss/503 behaviors; POST /__test__/release_refresh releases holds.
 * GET /__test__/state returns only public IDs, counters and family status.
 */
"use strict";

const http = require("node:http");
const crypto = require("node:crypto");

const allowedOrigins = new Set(["http://127.0.0.1:3000", "http://localhost:3000"]);
const audience = "ledger-studio-test";
const subject = crypto.randomUUID();
const kid = "synthetic";
const { privateKey, publicKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
const jwk = { ...publicKey.export({ format: "jwk" }), kid, use: "sig", alg: "RS256" };
const codes = new Map();
// All opaque values remain process-local. Public fixture state exposes counts
// and synthetic family IDs only, never codes, session cookies or tokens.
const grants = new Map();
const refreshTokens = new Map();
const hostedSessions = new Map();
const heldRefreshes = new Set();
const settings = { access_ttl_seconds: 900, refresh_access_ttl_seconds: 900, refresh_ttl_seconds: 3600,
  next_refresh: "normal", next_revoke: "normal" };
const counters = {
  authorize_requests: 0,
  code_exchanges: 0,
  token_mints: 0,
  pkce_validations: 0,
  rejected_requests: 0,
  jwks_requests: 0,
  refresh_requests: 0,
  refresh_commits: 0,
  refresh_reuses: 0,
  refresh_rejections: 0,
  refresh_response_losses: 0,
  refresh_committed_failures: 0,
  refresh_holds: 0,
  revoke_requests: 0,
  revoke_failures: 0,
  grants_revoked: 0,
  end_session_requests: 0,
  end_session_redirects: 0,
  end_session_confirmations: 0,
};
const defaultScopes = [
  "openid", "profile", "email", "ledger:read", "ledger:write", "tax:read", "tax:write",
  "media:read", "media:write", "workspace:read", "workspace:write", "invoice:approve", "copilot:write",
];
let issuer;

function text(value, maximum = 512) {
  if (typeof value !== "string" || !value || value.length > maximum || /[\x00-\x1f\x7f]/.test(value)) {
    throw new Error("invalid text field");
  }
  return value;
}

function scopes(value = defaultScopes) {
  const parts = typeof value === "string" ? value.trim().split(/\s+/).filter(Boolean) : value;
  if (!Array.isArray(parts) || parts.length > 64 ||
      parts.some((part) => typeof part !== "string" || !/^[A-Za-z0-9:_.\-*]{1,128}$/.test(part))) {
    throw new Error("invalid scopes");
  }
  return [...new Set(parts)];
}

function validSubject(value) {
  return typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value);
}

function signedToken(claims) {
  const head = Buffer.from(JSON.stringify({ alg: "RS256", typ: "JWT", kid })).toString("base64url");
  const body = Buffer.from(JSON.stringify(claims)).toString("base64url");
  const unsigned = head + "." + body;
  return unsigned + "." + crypto.sign("RSA-SHA256", Buffer.from(unsigned), privateKey).toString("base64url");
}

function token(options = {}) {
  const sub = options.sub ?? subject;
  if (!validSubject(sub) && options.allow_invalid_subject !== true) throw new Error("invalid subject");
  text(sub, 128);
  const issued = Math.floor(Date.now() / 1000);
  const expiry = options.exp ?? issued + (options.expires_in_seconds ?? 900);
  if (!Number.isSafeInteger(expiry)) throw new Error("invalid expiry");
  const aud = options.aud ?? audience;
  if (Array.isArray(aud)) {
    if (aud.length < 1 || aud.length > 8) throw new Error("invalid audience");
    aud.forEach((item) => text(item, 256));
  } else {
    text(aud, 256);
  }
  const granted = scopes(options.scopes ?? options.scope);
  const claims = {
    iss: text(options.iss ?? issuer, 2048), aud, sub,
    type: "access", typ: "access", iat: issued, exp: expiry,
    scope: granted.join(" "), scopes: granted,
    is_system_admin: false, admin: false,
  };
  counters.token_mints++;
  return { access_token: signedToken(claims), token_type: "Bearer",
    expires_in: Math.max(0, expiry - issued) };
}

function idToken(client, sub) {
  const now = Math.floor(Date.now() / 1000);
  return signedToken({ iss: issuer, aud: client, sub, iat: now, exp: now + 900,
    type: "id", typ: "id", auth_time: now });
}

function revokeGrant(grant) {
  if (!grant || grant.revoked) return;
  grant.revoked = true;
  counters.grants_revoked++;
}

function mintRefresh(grant) {
  const value = crypto.randomBytes(40).toString("base64url");
  refreshTokens.set(value, { family_id: grant.id, used: false,
    expires_at: Date.now() + settings.refresh_ttl_seconds * 1000 });
  return value;
}

function grantResponse(grant, rotating = false) {
  return { ...token({ sub: grant.sub, aud: grant.resource, scopes: grant.scopes,
    expires_in_seconds: rotating ? settings.refresh_access_ttl_seconds : settings.access_ttl_seconds }), refresh_token: mintRefresh(grant),
    ...(!rotating ? { id_token: idToken(grant.client, grant.sub) } : {}), scope: grant.scopes.join(" ") };
}

function cookieSession(req) {
  const raw = (req.headers.cookie || "").split(";").map((part) => part.trim())
    .find((part) => part.startsWith("ledger_synthetic_session="))?.split("=")[1];
  const session = hostedSessions.get(raw);
  return session && session.expires_at > Date.now() ? { value: raw, session } : null;
}

function validIdHint(value, session) {
  try {
    const [header, body, signature, extra] = value.split(".");
    if (extra || !header || !body || !signature) return null;
    const metadata = JSON.parse(Buffer.from(header, "base64url"));
    if (metadata.alg !== "RS256" || metadata.kid !== kid ||
        !crypto.verify("RSA-SHA256", Buffer.from(header + "." + body), publicKey, Buffer.from(signature, "base64url"))) return null;
    const claims = JSON.parse(Buffer.from(body, "base64url"));
    const client = typeof claims.aud === "string" ? claims.aud : typeof claims.azp === "string" ? claims.azp : null;
    if (claims.iss !== issuer || claims.type !== "id" || claims.exp <= Math.floor(Date.now() / 1000) ||
        claims.sub !== session.sub || !client) return null;
    return { ...claims, client };
  } catch { return null; }
}

function registeredLogoutCallback(value, client) {
  if (client !== "synthetic-ledger-web") return null;
  try {
    const parsed = redirect(value);
    // These exact callback URIs belong to the synthetic public client.
    return parsed.pathname === "/auth/callback" && !parsed.search ? parsed : null;
  } catch { return null; }
}

function send(res, status, body, origin, extraHeaders = {}) {
  const bytes = Buffer.from(JSON.stringify(body));
  res.writeHead(status, {
    "Content-Type": "application/json",
    "Content-Length": bytes.length,
    "Connection": "close",
    "Cache-Control": "no-store",
    ...(origin && allowedOrigins.has(origin) ? { "Access-Control-Allow-Origin": origin, "Vary": "Origin" } : {}),
    ...extraHeaders,
  });
  res.end(bytes);
}

function reject(res, status = 400, code = "invalid_request", origin) {
  counters.rejected_requests++;
  send(res, status, { error: code }, origin);
}

function redirect(value) {
  const uri = new URL(text(value, 2048));
  if (!allowedOrigins.has(uri.origin) || uri.username || uri.password || uri.hash) {
    throw new Error("redirect must target the loopback test web app");
  }
  return uri;
}

async function readBody(req) {
  let size = 0;
  const chunks = [];
  for await (const chunk of req) {
    size += chunk.length;
    if (size > 16 * 1024) throw new Error("request too large");
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString("utf8");
}

const server = http.createServer(async (req, res) => {
  const origin = req.headers.origin;
  const address = req.socket.remoteAddress;
  if (!["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(address) ||
      (origin && !allowedOrigins.has(origin))) {
    return reject(res, 403, "loopback_test_only");
  }
  if (req.method === "OPTIONS") {
    res.writeHead(204, {
      "Connection": "close",
      "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
      "Access-Control-Allow-Headers": "Content-Type",
      ...(origin ? { "Access-Control-Allow-Origin": origin, "Vary": "Origin" } : {}),
    });
    return res.end();
  }
  try {
    const url = new URL(req.url, issuer);
    if (req.method === "GET" && url.pathname === "/.well-known/jwks.json") {
      counters.jwks_requests++;
      return send(res, 200, { keys: [jwk] }, origin);
    }
    if (req.method === "GET" && url.pathname === "/__test__/state") {
      return send(res, 200, { subject, audience, issuer, ...counters,
        access_ttl_seconds: settings.access_ttl_seconds, refresh_access_ttl_seconds: settings.refresh_access_ttl_seconds,
        refresh_ttl_seconds: settings.refresh_ttl_seconds,
        held_refreshes: heldRefreshes.size,
        families: [...grants.values()].map((grant) => ({ id: grant.id, client: grant.client,
          revoked: grant.revoked, active_tokens: [...refreshTokens.values()].filter((entry) => !grant.revoked && entry.family_id === grant.id &&
            !entry.used && entry.expires_at > Date.now()).length,
          consumed_tokens: [...refreshTokens.values()].filter((entry) => entry.family_id === grant.id && entry.used).length })),
        hosted_session_count: [...hostedSessions.values()].filter((session) => session.expires_at > Date.now()).length,
      }, origin);
    }
    if (req.method === "POST" && url.pathname === "/__test__/control") {
      const body = JSON.parse(await readBody(req));
      if (!body || typeof body !== "object" || Array.isArray(body)) throw new Error("invalid control");
      const allowed = new Set(["access_ttl_seconds", "refresh_access_ttl_seconds", "refresh_ttl_seconds", "next_refresh", "next_revoke",
        "expire_refresh_families", "revoke_refresh_families"]);
      if (Object.keys(body).some((key) => !allowed.has(key))) throw new Error("unknown control");
      for (const key of ["access_ttl_seconds", "refresh_access_ttl_seconds", "refresh_ttl_seconds"]) if (key in body) {
        if (!Number.isInteger(body[key]) || body[key] < 1 || body[key] > 86400) throw new Error("invalid ttl");
        settings[key] = body[key];
      }
      if ("next_refresh" in body) {
        if (!["normal", "hold", "lose_response", "fail_after_commit"].includes(body.next_refresh)) throw new Error("invalid mode");
        settings.next_refresh = body.next_refresh;
      }
      if ("next_revoke" in body) {
        if (!["normal", "fail_once"].includes(body.next_revoke)) throw new Error("invalid revoke mode");
        settings.next_revoke = body.next_revoke;
      }
      if (body.expire_refresh_families === true) for (const entry of refreshTokens.values()) entry.expires_at = 0;
      if (body.revoke_refresh_families === true) for (const grant of grants.values()) revokeGrant(grant);
      return send(res, 200, { configured: true }, origin);
    }
    if (req.method === "POST" && url.pathname === "/__test__/release_refresh") {
      const count = heldRefreshes.size;
      for (const release of heldRefreshes) release();
      heldRefreshes.clear();
      return send(res, 200, { released: count }, origin);
    }
    if (req.method === "GET" && url.pathname === "/oauth/authorize") {
      counters.authorize_requests++;
      const query = url.searchParams;
      if (query.get("response_type") !== "code" || query.get("code_challenge_method") !== "S256") {
        return reject(res, 400, "unsupported_authorization_request", origin);
      }
      const client = text(query.get("client_id"), 256);
      const callback = redirect(query.get("redirect_uri"));
      const state = text(query.get("state"), 512);
      const challenge = text(query.get("code_challenge"), 128);
      if (!/^[A-Za-z0-9_-]{43}$/.test(challenge) ||
          (query.has("resource") && query.get("resource") !== audience)) {
        return reject(res, 400, "invalid_authorization_request", origin);
      }
      const now = Date.now();
      for (const [code, entry] of codes) if (entry.expiry <= now) codes.delete(code);
      if (codes.size >= 256) return reject(res, 429, "fixture_capacity", origin);
      const code = crypto.randomBytes(32).toString("base64url");
      codes.set(code, { client, redirect: callback.toString(), challenge,
        scopes: scopes(query.get("scope") ?? ""), resource: query.get("resource") ?? audience,
        expiry: now + 120_000 });
      const session = cookieSession(req);
      const sessionValue = session?.value || crypto.randomBytes(32).toString("base64url");
      hostedSessions.set(sessionValue, { sub: subject, expires_at: now + 3600_000 });
      callback.searchParams.set("code", code);
      callback.searchParams.set("state", state);
      res.writeHead(302, { "Location": callback.toString(), "Connection": "close",
        "Cache-Control": "no-store", "Referrer-Policy": "no-referrer",
        "Set-Cookie": "ledger_synthetic_session=" + sessionValue + "; HttpOnly; SameSite=Lax; Path=/" });
      return res.end();
    }
    if (req.method === "POST" && url.pathname === "/oauth/token") {
      const form = new URLSearchParams(await readBody(req));
      if (form.get("grant_type") === "refresh_token") {
        counters.refresh_requests++;
        const entry = refreshTokens.get(form.get("refresh_token"));
        const grant = entry && grants.get(entry.family_id);
        if (entry?.used && grant && grant.client === form.get("client_id")) {
          counters.refresh_reuses++;
          revokeGrant(grant);
        }
        if (!entry || !grant || grant.revoked || entry.used || entry.expires_at <= Date.now() ||
            grant.client !== form.get("client_id") || form.get("resource") !== grant.resource) {
          counters.refresh_rejections++;
          return reject(res, 400, "invalid_grant", origin);
        }
        // Synchronous memory transaction: mark consumed and mint the successor
        // before any controlled network behavior. There is no replay grace.
        entry.used = true;
        const result = grantResponse(grant, true);
        counters.refresh_commits++;
        const mode = settings.next_refresh;
        settings.next_refresh = "normal";
        if (mode === "hold") {
          counters.refresh_holds++;
          await new Promise((resolve) => heldRefreshes.add(resolve));
        }
        if (mode === "lose_response") {
          counters.refresh_response_losses++;
          return res.destroy();
        }
        if (mode === "fail_after_commit") {
          counters.refresh_committed_failures++;
          return send(res, 503, { error: "temporarily_unavailable" }, origin);
        }
        return send(res, 200, result, origin);
      }
      const entry = codes.get(form.get("code"));
      const verifier = form.get("code_verifier") ?? "";
      const digest = crypto.createHash("sha256").update(verifier).digest("base64url");
      if (form.get("grant_type") !== "authorization_code" || !entry || entry.expiry <= Date.now() ||
          entry.client !== form.get("client_id") || entry.redirect !== form.get("redirect_uri") ||
          (form.has("resource") && form.get("resource") !== entry.resource) ||
          !/^[A-Za-z0-9._~\-]{43,128}$/.test(verifier) ||
          !crypto.timingSafeEqual(Buffer.from(entry.challenge), Buffer.from(digest))) {
        return reject(res, 400, "invalid_grant", origin);
      }
      codes.delete(form.get("code"));
      counters.code_exchanges++;
      counters.pkce_validations++;
      const grant = { id: crypto.randomUUID(), client: entry.client, sub: subject,
        scopes: entry.scopes, resource: entry.resource, revoked: false };
      grants.set(grant.id, grant);
      return send(res, 200, grantResponse(grant), origin);
    }
    if (req.method === "POST" && url.pathname === "/oauth/revoke") {
      counters.revoke_requests++;
      const form = new URLSearchParams(await readBody(req));
      if (settings.next_revoke === "fail_once") {
        settings.next_revoke = "normal";
        counters.revoke_failures++;
        return send(res, 503, { error: "temporarily_unavailable" }, origin);
      }
      const entry = refreshTokens.get(form.get("token"));
      const grant = entry && grants.get(entry.family_id);
      if (grant && grant.client === form.get("client_id")) revokeGrant(grant);
      res.writeHead(200, { "Content-Length": 0, "Cache-Control": "no-store", "Connection": "close",
        ...(origin ? { "Access-Control-Allow-Origin": origin, "Vary": "Origin" } : {}) });
      return res.end();
    }
    if (req.method === "GET" && url.pathname === "/oauth/end_session") {
      counters.end_session_requests++;
      const live = cookieSession(req);
      const hint = live && validIdHint(url.searchParams.get("id_token_hint") || "", live.session);
      const callback = hint && registeredLogoutCallback(url.searchParams.get("post_logout_redirect_uri"), hint.client);
      if (live) hostedSessions.delete(live.value);
      const headers = { "Connection": "close", "Cache-Control": "no-store", "Referrer-Policy": "no-referrer",
        "Set-Cookie": "ledger_synthetic_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0" };
      if (callback) {
        const state = url.searchParams.get("state");
        if (state && state.length <= 512) callback.searchParams.set("state", state);
        counters.end_session_redirects++;
        res.writeHead(302, { ...headers, Location: callback.toString() });
        return res.end();
      }
      counters.end_session_confirmations++;
      const body = Buffer.from("<!doctype html><title>Signed out</title><h1>You are signed out.</h1><p>You can close this window.</p>");
      res.writeHead(200, { ...headers, "Content-Type": "text/html; charset=utf-8", "Content-Length": body.length });
      return res.end(body);
    }
    if (req.method === "POST" && url.pathname === "/__test__/token") {
      const body = JSON.parse(await readBody(req));
      if (!body || typeof body !== "object" || Array.isArray(body)) throw new Error("invalid fixture request");
      return send(res, 200, token(body), origin);
    }
    reject(res, 404, "unknown_fixture_endpoint", origin);
  } catch {
    // Do not include request bodies, authorization codes, key material, or
    // signed bearer values in an error, stack trace, or process log.
    reject(res, 400, "invalid_request", origin);
  }
});

let port = 18082;
const args = process.argv.slice(2);
if (args.length) {
  if (args.length !== 2 || args[0] !== "--port" || !/^\d+$/.test(args[1])) {
    process.stderr.write("Usage: ledger-studio-issuer.cjs [--port 0..65535]\n");
    process.exit(2);
  }
  port = Number(args[1]);
}
if (!Number.isInteger(port) || port < 0 || port > 65535) process.exit(2);
server.on("error", () => {
  process.stderr.write("Synthetic loopback issuer could not start\n");
  process.exit(1);
});
server.listen(port, "127.0.0.1", () => {
  const actual = server.address().port;
  issuer = "http://127.0.0.1:" + actual;
  process.stdout.write(JSON.stringify({ port: actual, issuer, subject, audience }) + "\n");
});
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    for (const release of heldRefreshes) release();
    heldRefreshes.clear();
    server.close(() => process.exit(0));
  });
}
