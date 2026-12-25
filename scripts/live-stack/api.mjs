// Calls to the live stack, as one of its invented people: a real sign-in
// (authorization code with PKCE), then the same routes the apps use.
import crypto from "node:crypto";
import fs from "node:fs";

export const API = "http://localhost:18441";
export const ISSUER = "http://127.0.0.1:18442";
export const MAIL = "http://127.0.0.1:18443";
export const WEB = "http://localhost:18444";

const people = JSON.parse(fs.readFileSync(new URL("./people.json", import.meta.url), "utf8"));
export const person = (key) => people.find((p) => p.key === key);

const CLIENT = "ledgermind-web-live";
const BACK = `${WEB}/auth/callback`;
const SCOPES =
  "openid ledger:read ledger:write tax:read tax:write media:read media:write workspace:read workspace:write invoice:approve copilot:write";

async function signIn(key) {
  const verifier = crypto.randomBytes(32).toString("base64url");
  const query = new URLSearchParams({
    response_type: "code",
    client_id: CLIENT,
    redirect_uri: BACK,
    scope: SCOPES,
    state: "seed",
    code_challenge: crypto.createHash("sha256").update(verifier).digest("base64url"),
    code_challenge_method: "S256",
    person: key,
  });
  const sent = await fetch(`${ISSUER}/oauth/authorize?${query}`, { redirect: "manual" });
  const code = new URL(sent.headers.get("location") ?? "http://none.invalid").searchParams.get(
    "code",
  );
  const answer = await fetch(`${ISSUER}/oauth/token`, {
    method: "POST",
    body: new URLSearchParams({
      grant_type: "authorization_code",
      client_id: CLIENT,
      code,
      code_verifier: verifier,
      redirect_uri: BACK,
    }),
  });
  if (!answer.ok) throw new Error(`${key} could not sign in (${answer.status}).`);
  return (await answer.json()).access_token;
}

const sessions = new Map();

/** One request, with a JSON `body` or the bytes of a `file`. Answers `{ status, body }`; `call` throws on a refusal. */
export async function ask(key, method, path, { body, file, headers = {} } = {}) {
  if (!sessions.has(key)) sessions.set(key, signIn(key));
  let response;
  try {
    response = await fetch(`${API}${path}`, {
      method,
      headers: {
        authorization: `Bearer ${await sessions.get(key)}`,
        ...(file ? { "content-type": "application/octet-stream" } : {}),
        ...(body === undefined ? {} : { "content-type": "application/json" }),
        ...headers,
      },
      body: file ?? (body === undefined ? undefined : JSON.stringify(body)),
      signal: AbortSignal.timeout(120_000),
    });
  } catch (error) {
    throw new Error(
      `${method} ${path}: no answer from ${API} (${error.cause?.code ?? error.message}). Is it up?`,
    );
  }
  const text = await response.text();
  let value = null;
  try {
    value = text ? JSON.parse(text) : null;
  } catch {
    value = text;
  }
  return { status: response.status, body: value };
}

export async function call(key, method, path, options) {
  const { status, body } = await ask(key, method, path, options);
  if (status >= 300) {
    const said = body?.error ?? body?.receipt ?? body;
    const words =
      typeof said === "string"
        ? said
        : [said?.code, said?.reason ?? said?.message ?? said?.error_reason, said?.field]
            .filter(Boolean)
            .join(" ");
    throw new Error(`${person(key).name}: ${method} ${path} was refused (${status} ${words}).`);
  }
  return body;
}

/** A workspace, as one person sees it. */
export class Books {
  constructor(key, tenant, book) {
    this.key = key;
    this.tenant = tenant;
    this.book = book;
  }

  get headers() {
    return { "x-tenant-id": this.tenant, ...(this.book ? { "x-book-id": this.book } : {}) };
  }

  as(key) {
    return new Books(key, this.tenant, this.book);
  }

  async read(path, params = {}) {
    const query = new URLSearchParams(
      Object.entries(params).map(([name, value]) => [
        name,
        typeof value === "object" ? JSON.stringify(value) : String(value),
      ]),
    ).toString();
    return (
      await call(this.key, "GET", `/api/v2/finance/reads/${path}${query ? `?${query}` : ""}`, {
        headers: this.headers,
      })
    ).data;
  }

  async preview(path, body) {
    return (
      await call(this.key, "POST", `/api/v2/finance/reads/${path}`, { headers: this.headers, body })
    ).data;
  }

  /** Run a command once, under a name of its own. When it was already done,
   * its first result is the answer and nothing is sent, so the payload may
   * hold today's date. A name whose command was refused is used up: the next
   * try takes a new one. `payload` can be a function, called only when needed. */
  async once(operation, name, payload) {
    let key;
    for (let attempt = 1; ; attempt += 1) {
      key = `live-seed:${name}${attempt > 1 ? `:${attempt}` : ""}`;
      const before = await call(
        this.key,
        "GET",
        `/api/v2/finance/outcomes/${operation}/${encodeURIComponent(key)}`,
        { headers: this.headers },
      );
      if (!before.found) break;
      if (before.receipt.state === "SUCCEEDED") return before.receipt.result;
    }
    const done = await call(this.key, "POST", `/api/v2/finance/commands/${operation}`, {
      headers: this.headers,
      body: {
        idempotency_key: key,
        payload: typeof payload === "function" ? await payload() : payload,
      },
    });
    if (done.receipt.state !== "SUCCEEDED")
      throw new Error(
        `${operation} (${name}) ended ${done.receipt.state}: ${done.receipt.error_reason ?? "no reason given"}`,
      );
    return done.receipt.result;
  }
}
