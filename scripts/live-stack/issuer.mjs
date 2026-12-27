// Sign-in for the live stack: a page that asks which invented person you are.
// There are no passwords and it proves nothing, so it must only ever be trusted
// by scripts/live-stack/compose.yml, which publishes it on 127.0.0.1.
// It speaks what the apps ask of the real service: authorization code with
// PKCE, refresh, revoke, end_session and a public key list.
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";

const STATE = process.env.ISSUER_STATE ?? "/state";
const PORT = Number(process.env.ISSUER_PORT ?? 18442);
const ISSUER = `http://127.0.0.1:${PORT}`;
const AUDIENCE = "ledgermind-live";
const KID = "live";
const ACCESS_SECONDS = 3600;
const REFRESH_SECONDS = 30 * 24 * 3600;

const people = JSON.parse(fs.readFileSync(new URL("./people.json", import.meta.url), "utf8"));

const web = (port) =>
  ["localhost", "127.0.0.1"].map((host) => `http://${host}:${port}/auth/callback`);
const APP_SCOPES =
  "openid profile email ledger:read ledger:write tax:read tax:write media:read media:write workspace:read workspace:write invoice:approve copilot:write";
const clients = {
  "ledgermind-web-live": { redirects: web(18444), scopes: APP_SCOPES },
  "ledgermind-admin-live": { redirects: web(18445), scopes: "openid profile email platform:admin" },
  "ledgermind-mobile-live": { redirects: ["ledgermind://", "ledgermind:///"], scopes: APP_SCOPES },
};
const origins = new Set(
  Object.values(clients).flatMap((c) =>
    c.redirects.filter((r) => r.startsWith("http")).map((r) => new URL(r).origin),
  ),
);

/** One key for the life of the stack, so a restart signs nobody out. */
function signingKey() {
  const file = `${STATE}/key.pem`;
  if (!fs.existsSync(file)) {
    const { privateKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
    fs.writeFileSync(file, privateKey.export({ type: "pkcs8", format: "pem" }), { mode: 0o600 });
  }
  return crypto.createPrivateKey(fs.readFileSync(file));
}
const key = signingKey();
const publicKey = crypto.createPublicKey(key);
const jwks = {
  keys: [{ ...publicKey.export({ format: "jwk" }), kid: KID, use: "sig", alg: "RS256" }],
};

const b64 = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
const now = () => Math.floor(Date.now() / 1000);

function sign(claims) {
  const text = `${b64({ alg: "RS256", typ: "JWT", kid: KID })}.${b64(claims)}`;
  return `${text}.${crypto.sign("RSA-SHA256", Buffer.from(text), key).toString("base64url")}`;
}

function open(token, type) {
  try {
    const [head, body, signature] = token.split(".");
    const valid = crypto.verify(
      "RSA-SHA256",
      Buffer.from(`${head}.${body}`),
      publicKey,
      Buffer.from(signature, "base64url"),
    );
    const claims = JSON.parse(Buffer.from(body, "base64url"));
    return valid && claims.iss === ISSUER && claims.type === type && claims.exp > now()
      ? claims
      : null;
  } catch {
    return null;
  }
}

const codes = new Map();
const spent = new Set();
/** Sessions signed out since this process started. */
const ended = new Set();

function tokens({ person, client, scope, session }) {
  const base = { iss: ISSUER, sub: person.id, iat: now() };
  return {
    token_type: "Bearer",
    expires_in: ACCESS_SECONDS,
    scope,
    access_token: sign({
      ...base,
      aud: AUDIENCE,
      type: "access",
      exp: now() + ACCESS_SECONDS,
      jti: crypto.randomUUID(),
      session_id: session,
      client_id: client,
      scope,
      scopes: scope.split(" "),
    }),
    id_token: sign({
      ...base,
      aud: client,
      type: "id",
      exp: now() + REFRESH_SECONDS,
      name: person.name,
      email: person.email,
    }),
    refresh_token: sign({
      ...base,
      aud: "refresh",
      type: "refresh",
      exp: now() + REFRESH_SECONDS,
      jti: crypto.randomUUID(),
      session_id: session,
      client_id: client,
      scope,
      name: person.name,
      email: person.email,
    }),
  };
}

const escape = (text) =>
  String(text).replace(
    /[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c],
  );

function page(title, body) {
  return `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${escape(title)}</title><style>
:root{color-scheme:light dark}body{font:16px/1.5 system-ui;max-width:26rem;margin:12vh auto;padding:0 1.25rem}
h1{font-size:1.4rem}ul{list-style:none;padding:0;display:grid;gap:.5rem}
a{display:block;padding:.75rem 1rem;border:1px solid color-mix(in srgb,currentColor 25%,transparent);border-radius:.75rem;color:inherit;text-decoration:none}
a:hover,a:focus-visible{border-color:currentColor}small{opacity:.7}</style>
<h1>${escape(title)}</h1>${body}</html>`;
}

function choose(query) {
  const link = (person) => {
    const next = new URLSearchParams(query);
    next.set("person", person);
    // Relative, so it also works behind the phone relay (phone.mjs).
    return escape(`?${next}`);
  };
  const row = (person, name, about) =>
    `<li><a href="${link(person)}">${escape(name)}<br><small>${escape(about)}</small></a></li>`;
  return page(
    "Who are you?",
    `<ul>${people.map((p) => row(p.key, p.name, p.about)).join("")}${row("new", "Someone new", "Has no workspace yet")}</ul>
<small>Invented people on this computer only.</small>`,
  );
}

async function form(req) {
  let text = "";
  for await (const chunk of req) {
    text += chunk;
    if (text.length > 65_536) throw new Error("too large");
  }
  return new URLSearchParams(text);
}

function authorize(query, res) {
  const client = clients[query.get("client_id")];
  const redirect = query.get("redirect_uri");
  if (!client || !client.redirects.includes(redirect))
    return html(res, 400, page("Unknown app or return address", ""));
  if (
    query.get("response_type") !== "code" ||
    query.get("code_challenge_method") !== "S256" ||
    !/^[\w-]{43}$/.test(query.get("code_challenge") ?? "")
  )
    return html(res, 400, page("This sign-in request is incomplete", ""));
  if (!query.get("person")) return html(res, 200, choose(query));
  const person =
    query.get("person") === "new"
      ? { id: crypto.randomUUID(), name: "Someone new", email: "new@example.test" }
      : people.find((p) => p.key === query.get("person"));
  if (!person) return html(res, 400, page("Nobody by that name", ""));
  const allowed = client.scopes.split(" ");
  const scope = (query.get("scope") ?? "")
    .split(" ")
    .filter((s) => allowed.includes(s))
    .join(" ");
  const code = crypto.randomBytes(24).toString("base64url");
  codes.set(code, {
    person,
    client: query.get("client_id"),
    redirect,
    scope,
    challenge: query.get("code_challenge"),
    session: crypto.randomUUID(),
    until: Date.now() + 120_000,
  });
  const back = new URLSearchParams({ code, state: query.get("state") ?? "" });
  res.writeHead(302, { location: `${redirect}?${back}`, "cache-control": "no-store" }).end();
}

function html(res, status, body) {
  res
    .writeHead(status, {
      "content-type": "text/html; charset=utf-8",
      "cache-control": "no-store",
      "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'",
    })
    .end(body);
}

function exchange(body) {
  if (body.get("grant_type") === "refresh_token") {
    const held = open(body.get("refresh_token") ?? "", "refresh");
    if (
      !held ||
      spent.has(held.jti) ||
      ended.has(held.session_id) ||
      held.client_id !== body.get("client_id")
    )
      return null;
    spent.add(held.jti);
    return tokens({
      person: { id: held.sub, name: held.name, email: held.email },
      client: held.client_id,
      scope: held.scope,
      session: held.session_id,
    });
  }
  const grant = codes.get(body.get("code"));
  codes.delete(body.get("code"));
  const challenge = crypto
    .createHash("sha256")
    .update(body.get("code_verifier") ?? "")
    .digest("base64url");
  if (
    body.get("grant_type") !== "authorization_code" ||
    !grant ||
    grant.until < Date.now() ||
    grant.client !== body.get("client_id") ||
    grant.redirect !== body.get("redirect_uri") ||
    grant.challenge !== challenge
  )
    return null;
  return tokens(grant);
}

http
  .createServer(async (req, res) => {
    const url = new URL(req.url, ISSUER);
    const origin = req.headers.origin;
    if (origins.has(origin)) {
      res.setHeader("access-control-allow-origin", origin);
      res.setHeader("access-control-allow-headers", "authorization, content-type");
      res.setHeader("vary", "origin");
    }
    const json = (status, value) =>
      res
        .writeHead(status, { "content-type": "application/json", "cache-control": "no-store" })
        .end(JSON.stringify(value));
    try {
      if (req.method === "OPTIONS") return res.writeHead(204).end();
      const route = `${req.method} ${url.pathname}`;
      if (route === "GET /health") return json(200, { ok: true });
      if (route === "GET /.well-known/jwks.json") return json(200, jwks);
      if (route === "GET /oauth/authorize") return authorize(url.searchParams, res);
      if (route === "POST /oauth/token") {
        const answer = exchange(await form(req));
        return answer ? json(200, answer) : json(400, { error: "invalid_grant" });
      }
      if (route === "POST /oauth/revoke") {
        const token = (await form(req)).get("token") ?? "";
        const held = open(token, "refresh") ?? open(token, "access");
        if (held) ended.add(held.session_id);
        return json(200, {});
      }
      if (route === "GET /oauth/end_session") {
        const back = url.searchParams.get("post_logout_redirect_uri");
        if (back && URL.canParse(back) && origins.has(new URL(back).origin)) {
          const target = new URL(back);
          if (url.searchParams.get("state"))
            target.searchParams.set("state", url.searchParams.get("state"));
          return res.writeHead(302, { location: target.href }).end();
        }
        return html(res, 200, page("You are signed out", ""));
      }
      return json(404, { error: "not_found" });
    } catch {
      if (!res.headersSent) json(400, { error: "invalid_request" });
    }
  })
  .listen(PORT, () => console.log(`sign-in on ${ISSUER}`));
process.on("SIGTERM", () => process.exit(0));
