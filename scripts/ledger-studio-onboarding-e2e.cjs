/* Actual production-browser first-company onboarding through a synthetic SSO.
 * This is a local RS256 issuer/PKCE integration test, not live vendor SSO/OTP.
 * No route interception, configuration injection, seeded bearer or dev token.
 * Root must start the canonical core, synthetic issuer and production server.
 *   node scripts/ledger-studio-onboarding-e2e.cjs [web-origin] [api-origin] [issuer]
 * Optional: LEDGER_ONBOARDING_OUT, PLAYWRIGHT_MODULE.
 * Bearers, codes, PKCE verifiers and signing keys are never written or logged.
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
for (const origin of [web, api, issuer]) {
  assert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(origin).hostname));
}
const runId = crypto.randomUUID();
const companyName = `Synthetic SSO first company ${runId.slice(0, 8)}`;
const out = process.env.LEDGER_ONBOARDING_OUT || `/tmp/ledger-studio-onboarding-${runId}`;
fs.mkdirSync(out, { recursive: true });
const report = {
  mode: "Real production browser/core/PostgreSQL and local synthetic RS256 issuer with real PKCE",
  source_sha: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(),
  harness_sha256: crypto.createHash("sha256").update(fs.readFileSync(__filename)).digest("hex"),
  started_at: new Date().toISOString(),
  web_origin: web,
  api_origin: api,
  issuer_origin: issuer,
  company_name: companyName,
  checks: [],
  requests: [],
  page_errors: [],
  screenshots: [],
  limitations: [
    "The issuer is a local synthetic fixture; no live identity provider, OTP delivery or real credential is tested.",
    "No live AI, payment provider, native desktop shell or physical device is exercised.",
  ],
};
let browser;
let page;
let initialTokenFingerprint;
let initialIssuerState;
let operation;
let tenantId;
let entityId;
let bookId;
let organizationId;
const save = () => fs.writeFileSync(path.join(out, "report.json"), JSON.stringify(report, null, 2));
const pathname = (url) => { const parsed = new URL(url); return parsed.origin + parsed.pathname; };
function safeError(error) {
  return String(error?.message || error)
    .replace(/https?:\/\/[^\s<>"')]+/gi, (value) => {
      try { const url = new URL(value); return url.origin + url.pathname + (url.search ? "?[redacted query]" : ""); }
      catch { return "[redacted URL]"; }
    })
    .replace(/\bBearer\s+[^\s"',;<>]+/gi, "Bearer [redacted]")
    .replace(/\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\b/g, "[redacted JWT]")
    .replace(/((?:["']?\b(?:code_verifier|access_token|refresh_token|id_token|token|code|state)\b["']?)\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;&<>}\]]+)/gi,
      "$1[redacted]");
}
async function shot(name) {
  if (!page || page.isClosed()) return;
  const file = path.join(out, name + ".png");
  await page.screenshot({ path: file, fullPage: false });
  report.screenshots.push(file);
}
async function check(name, action) {
  const start = Date.now();
  try {
    await action();
    report.checks.push({ name, status: "PASS", elapsed_ms: Date.now() - start });
    console.log("PASS " + name);
  } catch (error) {
    const message = safeError(error);
    report.checks.push({ name, status: "FAIL", error: message, elapsed_ms: Date.now() - start });
    await shot("failure-" + report.checks.length).catch(() => {});
    save();
    throw new Error(name + ": " + message);
  }
  save();
}
async function issuerState() {
  const response = await fetch(issuer + "/__test__/state", { signal: AbortSignal.timeout(10_000) });
  assert.equal(response.status, 200);
  return response.json();
}
async function tokenFingerprint() {
  return page.evaluate(async () => {
    const token = localStorage.getItem("ledgermind.access_token");
    if (!token) return null;
    const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token));
    return Array.from(new Uint8Array(digest), (value) => value.toString(16).padStart(2, "0")).join("");
  });
}
async function apiRead(route, selectedTenant = null) {
  const result = await page.evaluate(async ({ api, route, selectedTenant }) => {
    const token = localStorage.getItem("ledgermind.access_token");
    if (!token) return { status: 0, body: null };
    const response = await fetch(api + route, {
      headers: { authorization: "Bearer " + token, ...(selectedTenant ? { "x-tenant-id": selectedTenant } : {}) },
    });
    return { status: response.status, body: await response.json().catch(() => null) };
  }, { api, route, selectedTenant });
  assert.equal(result.status, 200, "Authenticated read must succeed: " + route.split("?")[0]);
  return result.body;
}
async function apiPost(route, body, selectedTenant = null, selectedBook = null) {
  const result = await page.evaluate(async ({ api, route, body, selectedTenant, selectedBook }) => {
    const token = localStorage.getItem("ledgermind.access_token");
    const response = await fetch(api + route, { method: "POST",
      headers: { authorization: "Bearer " + token, "content-type": "application/json",
        ...(selectedTenant ? { "x-tenant-id": selectedTenant } : {}), ...(selectedBook ? { "x-book-id": selectedBook } : {}) },
      body: JSON.stringify(body) });
    return { status: response.status, body: await response.json().catch(() => null) };
  }, { api, route, body, selectedTenant, selectedBook });
  assert.ok(result.status >= 200 && result.status < 300, "Canonical HTTP write must succeed: " + route);
  return result.body;
}
function unwrap(body) { return body && Object.hasOwn(body, "data") ? body.data : body; }
async function unchangedBearer() {
  const current = await tokenFingerprint();
  assert.ok(current && current === initialTokenFingerprint, "The original canonical SSO bearer must remain unchanged");
}
async function main() {
  await check("production runtime exposes the actual synthetic canonical issuer", async () => {
    const response = await fetch(web + "/runtime-config.json", { signal: AbortSignal.timeout(10_000) });
    assert.equal(response.status, 200);
    assert.match(response.headers.get("content-type") || "", /application\/json/);
    const config = await response.json();
    assert.equal(config.apiBaseUrl, api);
    assert.equal(config.local, false);
    assert.equal(config.desktop, false);
    assert.equal(config.authIssuerUrl, issuer);
    assert.equal(config.authClientId, "synthetic-ledger-web");
    assert.equal(config.authAudience, "ledger-studio-test");
    report.runtime_config = Object.fromEntries(["apiBaseUrl", "local", "desktop", "authIssuerUrl", "authClientId", "authAudience"]
      .map((key) => [key, config[key]]));
    initialIssuerState = await issuerState();
    assert.equal(initialIssuerState.issuer, issuer);
    assert.equal(initialIssuerState.audience, "ledger-studio-test");
    report.issuer_subject = initialIssuerState.subject;
  });
  browser = await chromium.launch({ executablePath: "/usr/bin/chromium", headless: true,
    args: ["--no-sandbox", "--disable-dev-shm-usage"] });
  const context = await browser.newContext({ viewport: { width: 1440, height: 960 }, reducedMotion: "reduce" });
  page = await context.newPage();
  page.setDefaultTimeout(25_000);
  page.on("pageerror", (error) => report.page_errors.push(safeError(error)));
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (!["http:", "https:"].includes(url.protocol)) return;
    report.requests.push({ phase: "request", method: request.method(), origin: url.origin, path: url.pathname,
      tenant_id: url.origin === api ? request.headers()["x-tenant-id"] || null : null });
  });
  page.on("response", (response) => {
    const url = new URL(response.url());
    if (![web, api, issuer].includes(url.origin)) return;
    report.requests.push({ phase: "response", method: response.request().method(), origin: url.origin,
      path: url.pathname, status: response.status() });
  });
  await check("signed-out onboarding completes one real authorization-code and PKCE exchange", async () => {
    await page.goto(web + "/app/onboarding", { waitUntil: "domcontentloaded" });
    assert.equal(await page.evaluate(() => localStorage.getItem("ledgermind.access_token") === null), true);
    const exchange = page.waitForResponse((response) => response.request().method() === "POST" &&
      pathname(response.url()) === issuer + "/oauth/token");
    await page.getByRole("button", { name: "Continue with single sign-on", exact: true }).click();
    assert.equal((await exchange).status(), 200);
    await page.getByRole("heading", { name: "Tell us about the business.", exact: true }).waitFor();
    assert.equal(new URL(page.url()).pathname, "/app/onboarding");
    initialTokenFingerprint = await tokenFingerprint();
    assert.ok(initialTokenFingerprint, "SSO callback must establish a real bearer");
    const state = await issuerState();
    for (const key of ["authorize_requests", "code_exchanges", "pkce_validations", "token_mints"]) {
      assert.equal(state[key] - initialIssuerState[key], 1, key + " must advance exactly once");
    }
    assert.equal(state.rejected_requests, initialIssuerState.rejected_requests);
    report.pkce = { authorization_requests: 1, code_exchanges: 1, verified_s256: 1, token_mints: 1 };
    await shot("signed-in-first-company-wizard");
  });
  await check("first company provisions through the wizard from zero assignments", async () => {
    const before = await apiRead("/auth/tenants");
    assert.ok(Array.isArray(before.tenant_mappings));
    assert.equal(before.tenant_mappings.length, 0, "Fixture subject must have no existing company assignment");
    report.initial_assignment_count = 0;
    await page.getByRole("textbox", { name: "Business name", exact: true }).fill(companyName);
    await page.getByRole("combobox", { name: "Country", exact: true }).selectOption("US");
    await page.getByRole("combobox", { name: "Base currency", exact: true }).selectOption("USD");
    await page.getByRole("combobox", { name: "Financial year start month", exact: true }).selectOption("1");
    const provisioning = page.waitForResponse((response) => response.request().method() === "POST" &&
      pathname(response.url()) === api + "/api/v2/finance/identity/provision-company", { timeout: 90_000 });
    await page.getByRole("button", { name: "Create workspace", exact: true }).click();
    const response = await provisioning;
    assert.ok(response.ok(), "First-company provisioning must accept the original canonical bearer");
    operation = await response.json();
    assert.ok(operation.id);
    await page.waitForURL((url) => url.pathname === "/app/welcome", { timeout: 90_000 });
    await page.getByRole("heading", { name: "Your workspace is ready.", exact: true }).waitFor();
    const active = await apiRead("/api/v2/finance/identity/provisioning/" + operation.id);
    assert.equal(active.state, "ACTIVE");
    tenantId = active.result_tenant_id;
    entityId = active.result_entity_id;
    organizationId = active.result_organization_id;
    assert.ok(tenantId && entityId);
    assert.equal(await page.evaluate(() => localStorage.getItem("ledgermind.active_tenant_id")), tenantId);
    await unchangedBearer();
    report.company = { tenant_id: tenantId, entity_id: entityId, operation_id: active.id };
    console.log("SCOPE " + JSON.stringify(report.company));
    await page.getByText(companyName, { exact: false }).first().waitFor();
    await shot("first-company-welcome");
  });
  await check("original SSO bearer reaches the new workspace and canonical books", async () => {
    await page.getByRole("button", { name: "Open Copilot", exact: true }).click();
    await page.getByRole("heading", { name: "What can I help with?", exact: true }).waitFor();
    await page.getByRole("button", { name: companyName, exact: true }).waitFor();
    await unchangedBearer();
    const caps = await apiRead("/api/v2/finance/capabilities", tenantId);
    assert.equal(caps.scope.tenant_id, tenantId);
    assert.equal(caps.scope.entity_id, entityId);
    assert.ok(caps.operations.length && caps.reads.length);
    const entity = await apiRead("/api/v2/finance/identity/entity", tenantId);
    assert.equal(entity.display_name, companyName);
    const books = unwrap(await apiRead("/api/v2/finance/reads/core/books", tenantId));
    const primary = books.items.find((book) => book.kind === "PRIMARY" && book.lifecycle === "ACTIVE");
    assert.ok(primary);
    bookId = primary.id;
    const profile = unwrap(await apiRead("/api/v2/finance/reads/context/get_entity_profile", tenantId));
    assert.equal(profile.primary_book_id, bookId);
    assert.equal(profile.entity_id, entityId);
    await page.getByRole("navigation", { name: "Workspaces", exact: true })
      .getByRole("link", { name: "Accounting", exact: true }).click();
    await page.getByRole("heading", { name: "Accounting", exact: true }).waitFor();
    await page.getByText("Cash", { exact: true }).waitFor();
    report.company.book_id = bookId;
    report.original_bearer_unchanged = true;
    await shot("new-company-canonical-accounting");
  });
  await check("reload preserves assignment and avoids hidden development-token refresh", async () => {
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByRole("heading", { name: "Accounting", exact: true }).waitFor();
    await page.getByRole("button", { name: companyName, exact: true }).waitFor();
    await page.getByText("Cash", { exact: true }).waitFor();
    await unchangedBearer();
    const assignments = await apiRead("/auth/tenants");
    assert.ok(assignments.tenant_mappings.some((mapping) => mapping.tenant_id === tenantId));
    const profile = unwrap(await apiRead("/api/v2/finance/reads/context/get_entity_profile", tenantId));
    assert.equal(profile.primary_book_id, bookId);
    const state = await issuerState();
    for (const key of ["authorize_requests", "code_exchanges", "pkce_validations", "token_mints"]) {
      assert.equal(state[key] - initialIssuerState[key], 1, "Reload must not repeat " + key);
    }
    assert.ok(state.jwks_requests > 0, "Canonical verification must use the real issuer JWKS");
    assert.deepEqual(report.page_errors, []);
    assert.ok(!report.requests.some((request) => ["/dev/token", "/__test__/token"].includes(request.path)));
    assert.ok(report.requests.every((request) => [web, api, issuer].includes(request.origin)));
    const runtimeReads = report.requests.filter((request) => request.phase === "response" &&
      request.origin === web && request.path === "/runtime-config.json");
    assert.ok(runtimeReads.length > 0 && runtimeReads.every((request) => request.status === 200));
    report.issuer_counters = state;
    report.development_token_requests = 0;
    await shot("canonical-accounting-after-reload");
  });
  await check("workspace menu switches isolated canonical accounting views and returns", async () => {
    assert.ok(organizationId);
    const secondName = companyName + " branch";
    let second = await apiPost("/api/v2/finance/identity/provision-company", {
      idempotency_key: "canonical-second:" + runId,
      payload: { organization: { kind: "existing", organization_id: organizationId },
        entity_display_name: secondName, preferences: { base_currency: "USD", country: "US",
          fiscal_year_start_month: 1, business_type: "service" }, accounting_timezone: "UTC" },
    });
    const deadline = Date.now() + 90_000;
    while (second.state !== "ACTIVE" && second.state !== "FAILED" && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 250));
      second = await apiRead("/api/v2/finance/identity/provisioning/" + second.id);
    }
    assert.equal(second.state, "ACTIVE");
    assert.ok(second.result_tenant_id && second.result_tenant_id !== tenantId);
    const secondBooks = unwrap(await apiRead("/api/v2/finance/reads/core/books", second.result_tenant_id));
    const secondBook = secondBooks.items.find((book) => book.kind === "PRIMARY" && book.lifecycle === "ACTIVE");
    assert.ok(secondBook && secondBook.id !== bookId);
    const firstOnly = "First workspace only " + runId.slice(0, 8);
    const secondOnly = "Second workspace only " + runId.slice(0, 8);
    for (const [targetTenant, targetBook, number, name] of [
      [tenantId, bookId, "1980", firstOnly], [second.result_tenant_id, secondBook.id, "1981", secondOnly],
    ]) {
      const result = await apiPost("/api/v2/finance/commands/core.accounts.upsert", {
        idempotency_key: "canonical-isolation:" + runId + ":" + number,
        payload: { account_number: number, account_name: name, account_type: "ASSET", is_active: true },
      }, targetTenant, targetBook);
      assert.equal(result.receipt.state, "SUCCEEDED");
    }
    // The second company was created outside the SPA; refresh its membership
    // list, then switch twice without another reload so scoped caches are tested.
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByRole("button", { name: companyName, exact: true }).waitFor();
    await page.getByText(firstOnly, { exact: true }).waitFor();
    assert.equal(await page.getByText(secondOnly, { exact: true }).count(), 0);
    for (const [name, targetTenant, targetBook, visible, absent] of [
      [secondName, second.result_tenant_id, secondBook.id, secondOnly, firstOnly],
      [companyName, tenantId, bookId, firstOnly, secondOnly],
    ]) {
      await page.getByRole("button", { name: "Switch workspace", exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "Switch workspace", exact: true });
      await dialog.locator("button.lm-workspace-button").filter({ has: page.getByText(name, { exact: true }) }).click();
      await page.getByRole("heading", { name: "What can I help with?", exact: true }).waitFor();
      await page.getByRole("button", { name, exact: true }).waitFor();
      const accountRead = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/v2/finance/reads/core/accounts" &&
        response.request().headers()["x-tenant-id"] === targetTenant && response.status() === 200);
      await page.getByRole("navigation", { name: "Workspaces", exact: true }).getByRole("link", { name: "Accounting", exact: true }).click();
      const response = await accountRead;
      assert.equal(new URL(response.url()).searchParams.get("book_id"), targetBook);
      await page.getByText(visible, { exact: true }).waitFor();
      assert.equal(await page.getByText(absent, { exact: true }).count(), 0);
      assert.equal((await apiRead("/api/v2/finance/identity/entity", targetTenant)).display_name, name);
      await unchangedBearer();
    }
    assert.deepEqual(report.page_errors, []);
    assert.ok(!report.requests.some((request) => ["/dev/token", "/__test__/token"].includes(request.path)));
    const state = await issuerState();
    assert.equal(state.code_exchanges - initialIssuerState.code_exchanges, 1);
    assert.equal(state.pkce_validations - initialIssuerState.pkce_validations, 1);
    report.workspace_switch = { second_tenant_id: second.result_tenant_id, second_book_id: secondBook.id,
      switched_to_second_and_back: true, distinct_account_rows_isolated: true, original_bearer_unchanged: true };
    await shot("canonical-workspace-switch-returned");
  });
}
const watchdog = setTimeout(() => {
  report.fatal = "Canonical onboarding verification exceeded 240 seconds";
  save();
  process.exit(2);
}, 240_000);
watchdog.unref();
main().catch((error) => {
  report.fatal = safeError(error);
  console.error("BLOCKED " + report.fatal);
}).finally(async () => {
  if (page && !page.isClosed()) report.final_path = pathname(page.url());
  await browser?.close().catch(() => {});
  clearTimeout(watchdog);
  report.finished_at = new Date().toISOString();
  report.totals = { passed: report.checks.filter((check) => check.status === "PASS").length,
    failed: report.checks.filter((check) => check.status === "FAIL").length };
  save();
  console.log("Onboarding evidence: " + out);
  process.exitCode = report.fatal || report.totals.failed ? 1 : 0;
});
