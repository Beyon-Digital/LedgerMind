#!/usr/bin/env node
/* Real production-browser session lifecycle against the local synthetic issuer.
 * Root starts the built SPA, canonical core and issuer. No API interception,
 * config injection, seeded bearer, dev token, live credential or paid call.
 * Opaque values stay in browser/process memory and are never included in reports.
 */
"use strict";
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const web = new URL(process.argv[2] || "http://127.0.0.1:3000").origin;
const api = new URL(process.argv[3] || "http://127.0.0.1:8000").origin;
const issuer = new URL(process.argv[4] || "http://127.0.0.1:18082").origin;
for (const value of [web, api, issuer]) assert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(value).hostname));
const out = process.env.LEDGER_SESSION_OUT || "/tmp/ledger-studio-session-" + crypto.randomUUID();
assert.ok(!fs.existsSync(path.join(out, "report.json")), "Preserve existing evidence; choose a new output directory");
fs.mkdirSync(out, { recursive: true });
const report = { mode: "Production browser/core/PostgreSQL with synthetic RS256 rotating-refresh issuer",
  source_sha: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(),
  harness_sha256: crypto.createHash("sha256").update(fs.readFileSync(__filename)).digest("hex"),
  started_at: new Date().toISOString(), web_origin: web, api_origin: api, issuer_origin: issuer,
  checks: [], requests: [], page_errors: [], screenshots: [], limitations: [
    "Synthetic issuer exercises real OAuth/PKCE/rotation/revocation HTTP, not live hosted OTP delivery.",
    "Linux Chromium does not establish native macOS/Tauri, mobile-device or live AI verification.",
  ] };
let browser;
let page;
let companyName;
let tenantId;
let bookId;
const contexts = new Set();
const recordKey = "ledgermind.oauth_session.v1";
const accountName = "Session isolation " + crypto.randomUUID().slice(0, 8);
const save = () => fs.writeFileSync(path.join(out, "report.json"), JSON.stringify(report, null, 2));
function safeError(error) {
  return String(error?.message || error)
    .replace(/https?:\/\/[^\s<>"')]+/gi, (value) => {
      try { const url = new URL(value); return url.origin + url.pathname + (url.search ? "?[redacted query]" : ""); }
      catch { return "[redacted URL]"; }
    })
    .replace(/\bBearer\s+[^\s"',;<>]+/gi, "Bearer [redacted]")
    .replace(/\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\b/g, "[redacted JWT]")
    .replace(/((?:["']?\b(?:code_verifier|refreshToken|accessToken|idToken|access_token|refresh_token|id_token|token|code|state)\b["']?)\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;&<>}\]]+)/gi, "$1[redacted]");
}
async function check(name, action) {
  const start = Date.now();
  try { await action(); report.checks.push({ name, status: "PASS", elapsed_ms: Date.now() - start }); console.log("PASS " + name); }
  catch (error) {
    const message = safeError(error);
    report.checks.push({ name, status: "FAIL", elapsed_ms: Date.now() - start, error: message });
    await shot("failure-" + report.checks.length).catch(() => {});
    save(); throw new Error(name + ": " + message);
  }
  save();
}
async function shot(name) {
  if (!page || page.isClosed()) return;
  const file = path.join(out, name + ".png");
  await page.screenshot({ path: file }); report.screenshots.push(file);
}
async function state() {
  const response = await fetch(issuer + "/__test__/state", { signal: AbortSignal.timeout(10_000) });
  assert.equal(response.status, 200); return response.json();
}
async function control(body) {
  const response = await fetch(issuer + "/__test__/control", { method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify(body), signal: AbortSignal.timeout(10_000) });
  assert.equal(response.status, 200);
}
async function poll(action, message, timeout = 15_000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) { if (await action()) return; await new Promise((resolve) => setTimeout(resolve, 100)); }
  throw new Error(message);
}
async function metadata(target = page) {
  return target.evaluate((key) => {
    const record = JSON.parse(localStorage.getItem(key) || "null");
    const session = record?.session;
    return { session: Boolean(session), hasAccess: Boolean(localStorage.getItem("ledgermind.access_token")),
      hasRefresh: Boolean(session?.refreshToken), hasId: Boolean(session?.idToken),
      refreshAt: session?.refreshAt ?? null, expiresAt: session?.expiresAt ?? null,
      pending: record?.pending?.length ?? 0, rotating: Boolean(record?.rotating),
      activeTenant: localStorage.getItem("ledgermind.active_tenant_id"),
      webLocks: typeof navigator.locks?.request === "function" };
  }, recordKey);
}
async function fingerprints(target = page) {
  // Fingerprints remain ephemeral in this process and never enter report data.
  return target.evaluate(async (key) => {
    const session = JSON.parse(localStorage.getItem(key) || "null")?.session;
    const digest = async (value) => value ? Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",
      new TextEncoder().encode(value))), (byte) => byte.toString(16).padStart(2, "0")).join("") : null;
    return { access: await digest(session?.accessToken), refresh: await digest(session?.refreshToken),
      idHint: await digest(session?.idToken), id: session?.id };
  }, recordKey);
}
async function newPage(context) {
  const target = await context.newPage(); target.setDefaultTimeout(20_000);
  target.on("pageerror", (error) => report.page_errors.push(safeError(error)));
  target.on("request", (request) => {
    const url = new URL(request.url());
    if (["http:", "https:"].includes(url.protocol)) report.requests.push({ phase: "request", method: request.method(), origin: url.origin, path: url.pathname });
  });
  target.on("response", (response) => {
    const url = new URL(response.url());
    if ([web, api, issuer].includes(url.origin)) report.requests.push({ phase: "response", method: response.request().method(),
      origin: url.origin, path: url.pathname, status: response.status() });
  });
  return target;
}
async function fresh(ttl = 6, refreshTtl = 3600) {
  await control({ access_ttl_seconds: ttl, refresh_access_ttl_seconds: ttl, refresh_ttl_seconds: refreshTtl,
    next_refresh: "normal", next_revoke: "normal" });
  const context = await browser.newContext({ viewport: { width: 1440, height: 960 }, reducedMotion: "reduce" });
  contexts.add(context); page = await newPage(context);
  await page.goto(web + "/app/tools/accounting", { waitUntil: "domcontentloaded" });
  await page.getByRole("button", { name: "Continue with single sign-on", exact: true }).click();
  await page.getByRole("heading", { name: "Accounting", exact: true }).waitFor();
  await page.getByText(accountName, { exact: true }).waitFor();
  const meta = await metadata();
  assert.ok(meta.session && meta.hasAccess && meta.hasRefresh && meta.hasId && meta.webLocks);
  return context;
}
async function accounting(target = page) {
  await target.getByRole("heading", { name: "Accounting", exact: true }).waitFor();
  await target.getByText(accountName, { exact: true }).waitFor();
}
async function signedOut(target = page) {
  await target.getByRole("button", { name: "Continue with single sign-on", exact: true }).waitFor();
  assert.equal((await metadata(target)).hasAccess, false);
  assert.equal(await target.getByText(accountName, { exact: true }).count(), 0);
  assert.equal(await target.getByRole("heading", { name: "Accounting", exact: true }).count(), 0);
}
async function signOut(target = page) {
  await target.getByRole("button", { name: "Settings & account", exact: true }).click();
  await target.getByRole("dialog", { name: "Settings & account", exact: true }).getByRole("button", { name: "Sign out", exact: true }).click();
}
async function close(context) { contexts.delete(context); await context.close(); }
async function canonical(route, body, selectedTenant, selectedBook) {
  const result = await page.evaluate(async ({ api, route, body, selectedTenant, selectedBook }) => {
    const token = localStorage.getItem("ledgermind.access_token");
    const response = await fetch(api + route, { method: body ? "POST" : "GET", headers: { authorization: "Bearer " + token,
      ...(body ? { "content-type": "application/json" } : {}), ...(selectedTenant ? { "x-tenant-id": selectedTenant } : {}),
      ...(selectedBook ? { "x-book-id": selectedBook } : {}) }, ...(body ? { body: JSON.stringify(body) } : {}) });
    return { status: response.status, body: await response.json() };
  }, { api, route, body, selectedTenant, selectedBook });
  assert.ok(result.status >= 200 && result.status < 300, "Canonical fixture setup failed: " + route);
  return result.body;
}
async function main() {
  await check("production hosted sign-in explains central OTP and disables development minting", async () => {
    const response = await fetch(web + "/runtime-config.json"); assert.equal(response.status, 200);
    const config = await response.json();
    for (const [key, value] of Object.entries({ apiBaseUrl: api, local: false, desktop: false,
      authIssuerUrl: issuer, authClientId: "synthetic-ledger-web", authAudience: "ledger-studio-test" })) assert.equal(config[key], value);
    report.runtime_config = { apiBaseUrl: api, local: false, desktop: false, authIssuerUrl: issuer,
      authClientId: "synthetic-ledger-web", authAudience: "ledger-studio-test" };
    browser = await chromium.launch({ executablePath: "/usr/bin/chromium", headless: true,
      args: ["--no-sandbox", "--disable-dev-shm-usage"] });
    await control({ access_ttl_seconds: 900, refresh_access_ttl_seconds: 900, refresh_ttl_seconds: 3600 });
    const context = await browser.newContext({ viewport: { width: 1440, height: 960 } }); contexts.add(context);
    page = await newPage(context);
    await page.goto(web + "/app/onboarding", { waitUntil: "domcontentloaded" });
    await page.getByText("Single sign-on opens the central identity service to send and verify an email or phone one-time code.", { exact: true }).waitFor();
    assert.equal(await page.getByRole("link", { name: "Development sign-in options", exact: true }).count(), 0);
    assert.equal(await page.getByRole("textbox", { name: /email/i }).count(), 0);
    const dev = await fetch(api + "/dev/token", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" });
    assert.equal(dev.status, 404, "Canonical server must not expose the development issuer");
    await shot("hosted-central-otp-copy");
    await page.getByRole("button", { name: "Continue with single sign-on", exact: true }).click();
    await page.getByRole("heading", { name: "Tell us about the business.", exact: true }).waitFor();
    companyName = "Synthetic session company " + crypto.randomUUID().slice(0, 8);
    await page.getByRole("textbox", { name: "Business name", exact: true }).fill(companyName);
    await page.getByRole("combobox", { name: "Country", exact: true }).selectOption("US");
    await page.getByRole("combobox", { name: "Base currency", exact: true }).selectOption("USD");
    await page.getByRole("combobox", { name: "Financial year start month", exact: true }).selectOption("1");
    await page.getByRole("button", { name: "Create workspace", exact: true }).click();
    await page.getByRole("heading", { name: "Your workspace is ready.", exact: true }).waitFor({ timeout: 90_000 });
    await page.getByRole("button", { name: "Open Copilot", exact: true }).click();
    await page.getByRole("heading", { name: "What can I help with?", exact: true }).waitFor();
    tenantId = (await metadata()).activeTenant; assert.ok(tenantId);
    const books = await canonical("/api/v2/finance/reads/core/books", null, tenantId);
    bookId = (books.data ?? books).items.find((book) => book.kind === "PRIMARY").id;
    const result = await canonical("/api/v2/finance/commands/core.accounts.upsert", { idempotency_key: crypto.randomUUID(),
      payload: { account_number: "1990", account_name: accountName, account_type: "ASSET", is_active: true } }, tenantId, bookId);
    assert.equal(result.receipt.state, "SUCCEEDED");
    report.fixture = { tenant_id: tenantId, book_id: bookId, company_name: companyName };
    await close(context);
  });
  await check("two tabs serialize real expiry refresh and reload retains the rotated successor", async () => {
    const context = await fresh(); const first = page; const second = await newPage(context);
    await second.goto(web + "/app/tools/accounting", { waitUntil: "domcontentloaded" }); await accounting(second);
    const before = await state(); const old = await fingerprints(first);
    // Both mounted tabs arm the real expiry timer. Observe the transaction,
    // rather than polling an expiry timestamp that successful rotation moves.
    await poll(async () => (await state()).refresh_commits >= before.refresh_commits + 1,
      "Two-tab expiry did not refresh");
    await poll(async () => { const current = await fingerprints(first); return current.refresh !== old.refresh; },
      "Rotation did not persist its successor");
    const after = await state();
    assert.equal(after.refresh_requests - before.refresh_requests, 1); assert.equal(after.refresh_commits - before.refresh_commits, 1);
    assert.equal(after.refresh_reuses - before.refresh_reuses, 0);
    const next = await fingerprints(first); const adopted = await fingerprints(second);
    assert.ok(next.refresh !== old.refresh && next.access !== old.access && next.id === old.id);
    assert.ok(next.idHint && next.idHint === old.idHint, "Rotation must preserve the original ID-token hint");
    assert.ok(next.refresh === adopted.refresh && next.access === adopted.access);
    await control({ refresh_access_ttl_seconds: 900 });
    await poll(async () => (await state()).refresh_commits >= before.refresh_commits + 2,
      "The successor did not rotate at its next real expiry");
    await poll(async () => { const current = await fingerprints(first); return current.refresh !== next.refresh; },
      "The second successor was not persisted");
    await first.reload({ waitUntil: "domcontentloaded" }); await accounting(first);
    const final = await state(); assert.equal(final.refresh_commits - before.refresh_commits, 2);
    assert.equal(final.refresh_reuses - before.refresh_reuses, 0);
    report.rotation = { concurrent_tabs: 2, concurrent_rotations: 1, successor_rotations: 1,
      original_id_token_retained: true, reload_uses_rotated_successor: true, consumed_token_replays: 0 };
    page = first; await shot("two-tab-rotation-accounting"); await close(context);
  });
  await check("expired and revoked refresh grants require sign-in without replay", async () => {
    for (const condition of ["expire_refresh_families", "revoke_refresh_families"]) {
      const context = await fresh(); const before = await state();
      await control({ [condition]: true }); await signedOut();
      await page.reload({ waitUntil: "domcontentloaded" }); await signedOut();
      const after = await state(); assert.equal(after.refresh_requests - before.refresh_requests, 1);
      assert.equal(after.refresh_rejections - before.refresh_rejections, 1); assert.equal(after.refresh_reuses - before.refresh_reuses, 0);
      await shot(condition + "-sign-in-required"); await close(context);
    }
  });
  await check("lost and 503 committed refresh responses never replay consumed tokens", async () => {
    for (const mode of ["lose_response", "fail_after_commit"]) {
      const context = await fresh(); const before = await state();
      await control({ next_refresh: mode }); await signedOut();
      await page.reload({ waitUntil: "domcontentloaded" }); await signedOut();
      const after = await state(); assert.equal(after.refresh_requests - before.refresh_requests, 1);
      assert.equal(after.refresh_commits - before.refresh_commits, 1); assert.equal(after.refresh_reuses - before.refresh_reuses, 0);
      assert.equal(after[mode === "lose_response" ? "refresh_response_losses" : "refresh_committed_failures"] -
        before[mode === "lose_response" ? "refresh_response_losses" : "refresh_committed_failures"], 1);
      await shot(mode + "-sign-in-required"); await close(context);
    }
  });
  await check("sign-out fences a committed held refresh across tabs and prevents resurrection", async () => {
    const context = await fresh(); const first = page; const second = await newPage(context);
    await second.goto(web + "/app/tools/accounting", { waitUntil: "domcontentloaded" }); await accounting(second);
    const before = await state(); await control({ next_refresh: "hold", refresh_access_ttl_seconds: 900 });
    const committedResponse = first.waitForResponse((response) => new URL(response.url()).origin === issuer &&
      new URL(response.url()).pathname === "/oauth/token" && response.request().method() === "POST" && response.status() === 200);
    const loading = first.reload({ waitUntil: "domcontentloaded" });
    await poll(async () => (await state()).refresh_holds === before.refresh_holds + 1, "Committed refresh was not held");
    await signOut(second); await signedOut(second);
    await poll(async () => !(await metadata(first)).hasAccess, "Other tab did not clear access immediately");
    const release = await fetch(issuer + "/__test__/release_refresh", { method: "POST" }); assert.equal(release.status, 200);
    await committedResponse; await loading;
    // Do not reload away from the late response before its generation fence
    // runs and its successor credential has finished server-side revocation.
    await poll(async () => { const current = await metadata(first);
      return !current.session && !current.rotating && current.pending === 0;
    }, "Late refresh result was not fenced and revoked");
    await Promise.all([signedOut(first), signedOut(second)]);
    await first.reload({ waitUntil: "domcontentloaded" }); await signedOut(first);
    const after = await state(); assert.equal(after.refresh_commits - before.refresh_commits, 1);
    assert.equal(after.refresh_reuses - before.refresh_reuses, 0);
    assert.equal((await metadata(first)).session, false);
    report.held_logout = { committed_before_logout: true, immediate_cross_tab_invalidation: true,
      late_response_received_and_successor_revoked: true, late_response_restored_session: false };
    page = first; await shot("held-refresh-no-session-resurrection"); await close(context);
  });
  await check("revoke failure stays signed out across tabs and secure retry clears hosted cookie", async () => {
    const context = await fresh(900); const first = page; const second = await newPage(context);
    await second.goto(web + "/app/tools/accounting", { waitUntil: "domcontentloaded" }); await accounting(second);
    assert.ok((await context.cookies(issuer)).some((cookie) => cookie.name === "ledger_synthetic_session"));
    const before = await state(); await control({ next_revoke: "fail_once" }); await signOut(first);
    await Promise.all([signedOut(first), signedOut(second)]);
    await first.getByRole("button", { name: "Retry secure sign-out", exact: true }).waitFor();
    assert.ok((await metadata(first)).pending > 0); assert.equal((await metadata(second)).hasAccess, false);
    page = first; await shot("revocation-unconfirmed-retry-visible");
    await first.getByRole("button", { name: "Retry secure sign-out", exact: true }).click();
    await first.waitForURL((url) => url.origin === web && url.pathname === "/app/sign-in");
    await signedOut(first); await second.reload({ waitUntil: "domcontentloaded" }); await signedOut(second);
    const after = await state(); assert.equal(after.revoke_failures - before.revoke_failures, 1);
    assert.equal(after.revoke_requests - before.revoke_requests, 2); assert.equal(after.end_session_redirects - before.end_session_redirects, 1);
    assert.equal((await metadata(first)).pending, 0);
    assert.equal((await context.cookies(issuer)).filter((cookie) => cookie.name === "ledger_synthetic_session").length, 0);
    report.logout = { revoke_failed_once: true, local_and_cross_tab_signed_out: true, secure_retry_succeeded: true,
      hosted_cookie_cleared: true, hosted_redirect_validated: true };
    await shot("secure-sign-out-complete"); await close(context);
  });
  await check("issuer rejects consumed refresh reuse and revokes its successor family", async () => {
    // Independent issuer protocol evidence; all opaque values remain local.
    const before = await state(); const verifier = crypto.randomBytes(32).toString("base64url");
    const auth = new URL(issuer + "/oauth/authorize");
    for (const [key, value] of Object.entries({ response_type: "code", client_id: "synthetic-ledger-web", redirect_uri: web + "/auth/callback",
      state: crypto.randomUUID(), code_challenge_method: "S256", code_challenge: crypto.createHash("sha256").update(verifier).digest("base64url"),
      resource: "ledger-studio-test", scope: "openid ledger:read" })) auth.searchParams.set(key, value);
    const authorized = await fetch(auth, { redirect: "manual" }); assert.equal(authorized.status, 302);
    const code = new URL(authorized.headers.get("location")).searchParams.get("code");
    const request = (body) => fetch(issuer + "/oauth/token", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams(body) });
    const issued = await request({ grant_type: "authorization_code", client_id: "synthetic-ledger-web", redirect_uri: web + "/auth/callback",
      code, code_verifier: verifier, resource: "ledger-studio-test" }); assert.equal(issued.status, 200);
    const initial = await issued.json(); assert.ok(initial.refresh_token && initial.id_token);
    const refresh = (value) => request({ grant_type: "refresh_token", client_id: "synthetic-ledger-web", resource: "ledger-studio-test", refresh_token: value });
    const rotated = await refresh(initial.refresh_token); assert.equal(rotated.status, 200); const successor = await rotated.json();
    assert.ok(successor.refresh_token !== initial.refresh_token);
    assert.equal(Object.hasOwn(successor, "id_token"), false);
    assert.equal((await refresh(initial.refresh_token)).status, 400);
    assert.equal((await refresh(successor.refresh_token)).status, 400);
    const revoke = await fetch(issuer + "/oauth/revoke", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ client_id: "synthetic-ledger-web", token: "unknown-synthetic-token" }) });
    assert.equal(revoke.status, 200); assert.equal(await revoke.text(), "");
    const confirmation = await fetch(issuer + "/oauth/end_session", { redirect: "manual" }); assert.equal(confirmation.status, 200);
    assert.match(await confirmation.text(), /You are signed out/);
    const after = await state(); assert.equal(after.refresh_reuses - before.refresh_reuses, 1);
    assert.equal(after.refresh_rejections - before.refresh_rejections, 2);
    report.issuer_protocol = { strict_rotation_no_grace: true, consumed_reuse_revokes_successor: true,
      unknown_revocation_empty_200: true, missing_hint_cookie_confirmation: true };
  });
  await check("browser lifecycle has no page errors or hidden token-mint shortcuts", async () => {
    assert.deepEqual(report.page_errors, []);
    assert.ok(!report.requests.some((request) => ["/dev/token", "/__test__/token"].includes(request.path)));
    assert.ok(report.requests.every((request) => [web, api, issuer].includes(request.origin)));
    report.development_token_browser_requests = 0; report.final_issuer_counters = await state();
  });
}
const watchdog = setTimeout(() => { report.fatal = "Session lifecycle verification exceeded 240 seconds"; save(); process.exit(2); }, 240_000);
watchdog.unref();
main().catch((error) => { report.fatal = safeError(error); console.error("BLOCKED " + report.fatal); }).finally(async () => {
  for (const context of contexts) await context.close().catch(() => {});
  await browser?.close().catch(() => {}); clearTimeout(watchdog);
  report.finished_at = new Date().toISOString(); report.totals = { passed: report.checks.filter((check) => check.status === "PASS").length,
    failed: report.checks.filter((check) => check.status === "FAIL").length }; save();
  console.log("Session lifecycle evidence: " + out); process.exitCode = report.fatal || report.totals.failed ? 1 : 0;
});
