#!/usr/bin/env node
/* Synthetic loopback issuer for LedgerMind integration verification only.
 * RSA private keys and authorization codes live only in this process's memory.
 * No real identity provider, credential, or external service is contacted.
 * Start: node scripts/ledger-studio-issuer.cjs [--port 18082|0]
 * The single readiness line contains public metadata, never bearer values.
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
const counters = {
  authorize_requests: 0,
  code_exchanges: 0,
  token_mints: 0,
  pkce_validations: 0,
  rejected_requests: 0,
  jwks_requests: 0,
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
  const head = Buffer.from(JSON.stringify({ alg: "RS256", typ: "JWT", kid })).toString("base64url");
  const body = Buffer.from(JSON.stringify(claims)).toString("base64url");
  const unsigned = head + "." + body;
  const signature = crypto.sign("RSA-SHA256", Buffer.from(unsigned), privateKey).toString("base64url");
  counters.token_mints++;
  return { access_token: unsigned + "." + signature, token_type: "Bearer",
    expires_in: Math.max(0, expiry - issued) };
}

function send(res, status, body, origin) {
  const bytes = Buffer.from(JSON.stringify(body));
  res.writeHead(status, {
    "Content-Type": "application/json",
    "Content-Length": bytes.length,
    "Connection": "close",
    "Cache-Control": "no-store",
    ...(origin && allowedOrigins.has(origin) ? { "Access-Control-Allow-Origin": origin, "Vary": "Origin" } : {}),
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
      return send(res, 200, { subject, audience, issuer, ...counters }, origin);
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
        scopes: scopes(query.get("scope") ?? ""), expiry: now + 120_000 });
      callback.searchParams.set("code", code);
      callback.searchParams.set("state", state);
      res.writeHead(302, { "Location": callback.toString(), "Connection": "close",
        "Cache-Control": "no-store", "Referrer-Policy": "no-referrer" });
      return res.end();
    }
    if (req.method === "POST" && url.pathname === "/oauth/token") {
      const form = new URLSearchParams(await readBody(req));
      const entry = codes.get(form.get("code"));
      const verifier = form.get("code_verifier") ?? "";
      const digest = crypto.createHash("sha256").update(verifier).digest("base64url");
      if (form.get("grant_type") !== "authorization_code" || !entry || entry.expiry <= Date.now() ||
          entry.client !== form.get("client_id") || entry.redirect !== form.get("redirect_uri") ||
          !/^[A-Za-z0-9._~\-]{43,128}$/.test(verifier) ||
          !crypto.timingSafeEqual(Buffer.from(entry.challenge), Buffer.from(digest))) {
        return reject(res, 400, "invalid_grant", origin);
      }
      codes.delete(form.get("code"));
      counters.code_exchanges++;
      counters.pkce_validations++;
      return send(res, 200, token({ scopes: entry.scopes }), origin);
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
  process.on(signal, () => server.close(() => process.exit(0)));
}
