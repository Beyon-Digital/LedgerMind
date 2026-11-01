#!/usr/bin/env node
/* Real hosted OTP/PKCE/session integration with the pinned isolated Py-mono
 * service. Root starts services and supplies public synthetic metadata only.
 * Usage: node scripts/ledger-studio-pymono-e2e.cjs /tmp/public-metadata.json
 * OTPs/tokens/codes/verifiers/cookies remain in memory, never reports or logs.
 * No route interception, config injection, development token or live delivery.
 */
"use strict";
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const metadataPath = process.argv[2];
assert.ok(metadataPath, "Pass the root-approved public synthetic metadata file");
const fixture = JSON.parse(fs.readFileSync(metadataPath, "utf8"));
const web = new URL(fixture.origin).origin;
const api = new URL(fixture.resource).origin;
const issuer = new URL(fixture.issuer).origin;
const capture = new URL(fixture.capture_base).origin;
for (const origin of [web, api, issuer, capture]) assert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(origin).hostname));
assert.equal(fixture.redirect_uri, web + "/auth/callback");
assert.ok(fixture.synthetic_email.endsWith("@ledger.invalid"));
assert.equal(fixture.private_material_in_artifacts ?? fixture.private_material_persisted, false);
const out = process.env.LEDGER_PYMONO_OUT || "/tmp/ledger-studio-pymono-" + crypto.randomUUID();
assert.ok(!fs.existsSync(path.join(out, "report.json")), "Choose a new output directory to preserve prior evidence");
fs.mkdirSync(out, { recursive: true });
const report = { mode: "Actual pinned Py-mono hosted OTP/PKCE plus LedgerMind production browser/core/PostgreSQL",
  source_sha: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(),
  harness_sha256: crypto.createHash("sha256").update(fs.readFileSync(__filename)).digest("hex"),
  issuer_repository: fixture.repository, issuer_source_sha: fixture.source_sha,
  started_at: new Date().toISOString(), web_origin: web, api_origin: api, issuer_origin: issuer,
  client_id: fixture.client_id, resource: fixture.resource, checks: [], requests: [], screenshots: [], page_errors: [],
  limitations: ["OTP delivery uses the isolated service's approved in-memory DevNoop sink; no real email or SMS is sent.",
    "This verifies the actual Py-mono auth service, separate from the scripted synthetic issuer and model fixtures.",
    "No live AI, external credentials, native macOS/Tauri or physical mobile device is exercised."] };
const secrets = new Set();
const packets = [];
const pendingPackets = new Set();
const revocations = [];
const contexts = new Set();
const recordKey = "ledgermind.oauth_session.v1";
const expectedScopes = "openid profile email ledger:read ledger:write tax:read tax:write media:read media:write workspace:read workspace:write invoice:approve copilot:write".split(" ").sort();
// Pinned upstream authorize.css line1, permitted by its hosted-page CSP.
// This exception covers the exact public stylesheet request, never arbitrary
// third-party navigation, protocol traffic, credentials or API destinations.
const hostedFontFamilies = ["Inter:wght@400;500;600;700", "Inter Tight:wght@600;700", "JetBrains Mono:wght@500;600"];
function publicHostedFont(request) {
  return request.phase === "request" && request.origin === "https://fonts.googleapis.com" &&
    request.path === "/css2" && request.method === "GET" && request.resource_type === "stylesheet" &&
    request.source_font_query === true && request.has_credentials === false;
}
// Pinned Py-mono scope.rs combine_oauth_scopes explicitly expands requested
// and client-allowed `profile` to `profile:read`; no other expansion is allowed.
const allowedScopeExpansion = ["profile:read"];
let priorConsentEvidence;
if (process.env.LEDGER_PYMONO_PRIOR_CONSENT_REPORT) {
  const previousPath = process.env.LEDGER_PYMONO_PRIOR_CONSENT_REPORT;
  const previous = JSON.parse(fs.readFileSync(previousPath, "utf8"));
  assert.equal(previous.issuer_origin, issuer); assert.equal(previous.client_id, fixture.client_id);
  const screenshot = previous.screenshots.find((file) => file.endsWith("/actual-hosted-consent.png"));
  assert.ok(screenshot && fs.existsSync(screenshot));
  assert.ok(previous.requests.some((request) => request.origin === issuer && request.path === "/oauth/token" && request.status === 200));
  priorConsentEvidence = { report: previousPath, explicit_allow_screenshot: screenshot,
    successful_authorization_code_exchange: true };
}
let browser;
let page;
let companyName;
let tenantId;
let entityId;
let bookId;
let operationId;
let initialSubject;
let initialPacket;
let rotatedPacket;
const accountName = "Actual issuer isolation " + crypto.randomUUID().slice(0, 8);
const save = () => fs.writeFileSync(path.join(out, "report.json"), JSON.stringify(report, null, 2));
function secret(value) { if (typeof value === "string" && value) secrets.add(value); return value; }
function safeError(error) {
  let value = String(error?.message || error);
  for (const hidden of secrets) value = value.split(hidden).join("[redacted]");
  return value.replace(/https?:\/\/[^\s<>"')]+/gi, (raw) => {
    try { const url = new URL(raw); return url.origin + url.pathname + (url.search ? "?[redacted query]" : ""); }
    catch { return "[redacted URL]"; }
  }).replace(/\bBearer\s+[^\s"',;<>]+/gi, "Bearer [redacted]")
    .replace(/\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\b/g, "[redacted JWT]")
    .replace(/((?:["']?\b(?:otp|code_verifier|refreshToken|accessToken|idToken|access_token|refresh_token|id_token|token|code|state)\b["']?)\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;&<>}\]]+)/gi, "$1[redacted]");
}
async function shot(name) {
  if (!page || page.isClosed()) return;
  const file = path.join(out, name + ".png");
  await page.screenshot({ path: file, mask: [page.locator('input[name="otp"]:visible, input[autocomplete="one-time-code"]:visible')] });
  report.screenshots.push(file);
}
async function check(name, action) {
  const start = Date.now();
  try { await action(); report.checks.push({ name, status: "PASS", elapsed_ms: Date.now() - start }); console.log("PASS " + name); }
  catch (error) { const message = safeError(error); report.checks.push({ name, status: "FAIL", elapsed_ms: Date.now() - start, error: message });
    await shot("failure-" + report.checks.length).catch(() => {}); save(); throw new Error(name + ": " + message); }
  save();
}
async function poll(action, message, timeout = 15_000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) { if (await action()) return; await new Promise((resolve) => setTimeout(resolve, 100)); }
  throw new Error(message);
}
function bodySecrets(body) {
  for (const key of ["access_token", "refresh_token", "id_token"]) secret(body?.[key]);
}
async function newPage(context) {
  const target = await context.newPage(); target.setDefaultTimeout(25_000);
  target.on("pageerror", (error) => report.page_errors.push(safeError(error)));
  target.on("request", (request) => {
    const url = new URL(request.url());
    for (const key of ["code", "state", "id_token_hint"]) secret(url.searchParams.get(key));
    if (!["http:", "https:"].includes(url.protocol)) return;
    let grant;
    if (url.origin === issuer && request.method() === "POST") {
      const form = new URLSearchParams(request.postData() || "");
      for (const key of ["otp", "code", "code_verifier", "token", "refresh_token"]) secret(form.get(key));
      if (url.pathname === "/oauth/token") grant = form.get("grant_type");
      if (url.pathname === "/oauth/revoke") revocations.push(secret(form.get("token")));
    }
    const outside = ![web, api, issuer].includes(url.origin);
    const sourceFontQuery = [...url.searchParams].length === 4 && url.searchParams.getAll("display").length === 1 &&
      url.searchParams.getAll("family").length === hostedFontFamilies.length &&
      hostedFontFamilies.every((value, index) => url.searchParams.getAll("family")[index] === value) &&
      url.searchParams.get("display") === "swap" && [...url.searchParams.keys()].every((key) => ["family", "display"].includes(key));
    report.requests.push({ phase: "request", method: request.method(), origin: url.origin, path: url.pathname,
      ...(outside ? { resource_type: request.resourceType(), source_font_query: sourceFontQuery,
        has_credentials: Boolean(request.headers().authorization || request.headers().cookie) } : {}),
      ...(["authorization_code", "refresh_token"].includes(grant) ? { grant_type: grant } : {}) });
  });
  target.on("response", (response) => {
    const url = new URL(response.url());
    if (![web, api, issuer].includes(url.origin)) return;
    report.requests.push({ phase: "response", method: response.request().method(), origin: url.origin, path: url.pathname, status: response.status() });
    if (url.origin === issuer && url.pathname === "/oauth/token" && response.request().method() === "POST") {
      const promise = (async () => {
        const body = await response.json().catch(() => ({})); bodySecrets(body);
        const grant = new URLSearchParams(response.request().postData() || "").get("grant_type");
        packets.push({ grant, status: response.status(), body });
      })();
      pendingPackets.add(promise); void promise.finally(() => pendingPackets.delete(promise));
    }
  });
  return target;
}
async function captureOtp(channel = "email") {
  let code;
  await poll(async () => {
    const url = new URL(capture + "/__test__/otp");
    url.searchParams.set(channel, channel === "phone" ? fixture.synthetic_phone : fixture.synthetic_email);
    const response = await fetch(url, { signal: AbortSignal.timeout(5_000) });
    if (response.status === 404) return false;
    assert.equal(response.status, 200); const body = await response.json();
    assert.ok(typeof body.otp === "string" && /^\d{6}$/.test(body.otp), "Approved in-memory sink returned no synthetic OTP");
    code = secret(body.otp); return true;
  }, "Approved synthetic OTP was not captured in memory");
  return code;
}
async function hostedLogin(target, wrongOnce = false, channel = "email") {
  await target.getByRole("button", { name: "Continue with single sign-on", exact: true }).click();
  await target.waitForURL((url) => url.origin === issuer && url.pathname === "/oauth/authorize");
  await target.locator('a[role="tab"][data-kind="' + channel + '"]').click();
  if (channel === "phone") {
    assert.equal(fixture.synthetic_phone, "+12025550123", "Only the approved reserved fictional phone may be used");
    await target.locator('select[name="country_code"]').selectOption("1");
    await target.locator('input[name="phone"]').fill("2025550123");
  } else await target.locator('input[type="email"][name="email"]').fill(fixture.synthetic_email);
  await target.getByRole("button", { name: "Send code", exact: true }).click();
  const input = target.locator('input#otp[name="otp"]'); await input.waitFor();
  const code = await captureOtp(channel);
  if (wrongOnce) {
    const incorrect = secret(String((Number(code[0]) + 1) % 10) + code.slice(1));
    await input.fill(incorrect); await target.getByRole("button", { name: "Verify and authorize", exact: true }).click();
    await target.getByText("That code is incorrect.", { exact: true }).waitFor();
    assert.equal(new URL(target.url()).origin, issuer);
    page = target; await shot((channel === "phone" ? "phone-" : "") + "hosted-incorrect-code-rejected");
  }
  const exchange = target.waitForResponse((response) => new URL(response.url()).origin === issuer &&
    new URL(response.url()).pathname === "/oauth/token" && response.request().method() === "POST" &&
    new URLSearchParams(response.request().postData() || "").get("grant_type") === "authorization_code", { timeout: 60_000 });
  await target.locator('input#otp[name="otp"]').fill(code);
  await target.getByRole("button", { name: "Verify and authorize", exact: true }).click();
  const consent = target.locator('button[name="decision"][value="allow"]');
  const needsConsent = await consent.waitFor({ state: "visible", timeout: 5_000 }).then(() => true).catch(() => false);
  if (needsConsent) { page = target; await shot((channel === "phone" ? "phone-" : "") + "actual-hosted-consent"); await consent.click(); }
  const response = await exchange; assert.equal(response.status(), 200);
  const body = await response.json(); bodySecrets(body);
  await target.waitForURL((url) => url.origin === web && url.pathname.startsWith("/app/"));
  await Promise.all([...pendingPackets]);
  return { body, explicit_consent: needsConsent };
}
async function session(target = page) {
  return target.evaluate((key) => {
    const record = JSON.parse(localStorage.getItem(key) || "null"); const current = record?.session;
    return { present: Boolean(current), access: Boolean(localStorage.getItem("ledgermind.access_token")),
      refreshAt: current?.refreshAt, expiresAt: current?.expiresAt, rotating: Boolean(record?.rotating), pending: record?.pending?.length ?? 0,
      hasRefresh: Boolean(current?.refreshToken), hasId: Boolean(current?.idToken),
      tenant: localStorage.getItem("ledgermind.active_tenant_id"), webLocks: Boolean(navigator.locks?.request) };
  }, recordKey);
}
async function tokens(target = page) {
  const value = await target.evaluate((key) => {
    const current = JSON.parse(localStorage.getItem(key) || "null")?.session;
    return current ? { access_token: current.accessToken, refresh_token: current.refreshToken, id_token: current.idToken } : {};
  }, recordKey);
  bodySecrets(value); return value;
}
async function canonical(route, selectedTenant = null, body = null, selectedBook = null) {
  const result = await page.evaluate(async ({ api, route, selectedTenant, body, selectedBook }) => {
    const response = await fetch(api + route, { method: body ? "POST" : "GET", headers: {
      authorization: "Bearer " + localStorage.getItem("ledgermind.access_token"), ...(body ? { "content-type": "application/json" } : {}),
      ...(selectedTenant ? { "x-tenant-id": selectedTenant } : {}), ...(selectedBook ? { "x-book-id": selectedBook } : {}) },
      ...(body ? { body: JSON.stringify(body) } : {}) });
    return { status: response.status, body: await response.json().catch(() => null) };
  }, { api, route, selectedTenant, body, selectedBook });
  assert.ok(result.status >= 200 && result.status < 300, "Canonical read/write failed: " + route.split("?")[0]);
  return result.body;
}
async function signedOut(target) {
  await target.getByRole("button", { name: "Continue with single sign-on", exact: true }).waitFor();
  const value = await session(target); assert.ok(!value.access && !value.present && !value.tenant);
  assert.equal(await target.getByText(accountName, { exact: true }).count(), 0);
  assert.equal(await target.getByRole("heading", { name: "Accounting", exact: true }).count(), 0);
}
function claims(value) { return JSON.parse(Buffer.from(value.split(".")[1], "base64url")); }
async function validatePair(pair, expectedSubject = null) {
  assert.ok(typeof pair.access_token === "string" && pair.refresh_token && pair.id_token);
  const access = claims(pair.access_token); const id = claims(pair.id_token);
  assert.equal(access.iss, fixture.issuer);
  assert.equal(id.iss, fixture.issuer);
  assert.ok(access.exp > Math.floor(Date.now() / 1000) && id.exp > Math.floor(Date.now() / 1000),
    "Actual access and ID tokens must be unexpired");
  assert.equal(access.exp - access.iat, 60, "Actual issuer must use its configured one-minute access lifetime");
  assert.ok((Array.isArray(access.aud) ? access.aud : [access.aud]).includes(fixture.resource));
  assert.equal(access.type, "access"); assert.match(access.sub, /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i);
  assert.equal(typeof access.scope, "string");
  assert.deepEqual(access.scope.split(/\s+/).sort(), [...expectedScopes, ...allowedScopeExpansion].sort());
  for (const key of ["central_user_id", "auth_user_id", "scopes"]) assert.equal(Object.hasOwn(access, key), false);
  assert.equal(id.sub, access.sub); assert.equal(id.aud, fixture.client_id); assert.equal(id.type, "id");
  assert.ok(id.amr.includes("otp")); if (expectedSubject) assert.equal(access.sub, expectedSubject);
  const jwksResponse = await fetch(issuer + "/.well-known/jwks.json"); assert.equal(jwksResponse.status, 200);
  const jwks = await jwksResponse.json();
  for (const value of [pair.access_token, pair.id_token]) {
    const [header, body, signature] = value.split("."); const metadata = JSON.parse(Buffer.from(header, "base64url"));
    const key = jwks.keys.find((item) => item.kid === metadata.kid); assert.ok(key && metadata.alg === "RS256");
    assert.ok(crypto.verify("RSA-SHA256", Buffer.from(header + "." + body), crypto.createPublicKey({ key, format: "jwk" }), Buffer.from(signature, "base64url")));
  }
  return access;
}
async function tokenRequest(refreshToken) {
  const response = await fetch(issuer + "/oauth/token", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({ grant_type: "refresh_token", client_id: fixture.client_id, resource: fixture.resource,
      refresh_token: refreshToken }), signal: AbortSignal.timeout(10_000) });
  const body = await response.json().catch(() => ({})); bodySecrets(body); return { status: response.status, body };
}
async function main() {
  await check("built runtime targets the exact independently built Py-mono issuer and resource", async () => {
    const response = await fetch(web + "/runtime-config.json"); assert.equal(response.status, 200); const config = await response.json();
    for (const [key, value] of Object.entries({ apiBaseUrl: api, local: false, desktop: false,
      authIssuerUrl: fixture.issuer, authClientId: fixture.client_id, authAudience: fixture.resource })) assert.equal(config[key], value);
    assert.equal(fixture.source_clean, true);
    assert.equal(fixture.service_status, "ready"); assert.equal(fixture.seed_passed, true);
    assert.equal(fixture.migration_passed, true); assert.deepEqual(fixture.compat_adapters, []);
    report.issuer_source_attestation = { clean_source: true, migrations_passed: true, seed_passed: true,
      compatibility_adapters: fixture.compat_adapters };
    report.runtime_config = { apiBaseUrl: api, local: false, desktop: false, authIssuerUrl: fixture.issuer,
      authClientId: fixture.client_id, authAudience: fixture.resource };
    browser = await chromium.launch({ executablePath: "/usr/bin/chromium", headless: true,
      args: ["--no-sandbox", "--disable-dev-shm-usage"] });
  });
  const context = await browser.newContext({ viewport: { width: 1440, height: 960 }, reducedMotion: "reduce" }); contexts.add(context);
  page = await newPage(context);
  await check("actual hosted OTP rejects one incorrect code then verifies the authorized PKCE grant", async () => {
    await page.goto(web + "/app/onboarding", { waitUntil: "domcontentloaded" });
    const result = await hostedLogin(page, true);
    assert.ok(result.explicit_consent || priorConsentEvidence,
      "A remembered grant requires linked prior explicit-consent evidence");
    initialPacket = result.body; const access = await validatePair(initialPacket); initialSubject = access.sub;
    await page.getByRole("heading", { name: "Tell us about the business.", exact: true }).waitFor();
    assert.equal((await canonical("/auth/tenants")).tenant_mappings.length, 0);
    report.identity = { subject: initialSubject, pairwise_uuid: true, scope_string: true,
      requested_scope_count: expectedScopes.length, granted_scope_count: expectedScopes.length + allowedScopeExpansion.length,
      documented_scope_expansion: allowedScopeExpansion,
      global_id_aliases: false, legacy_scopes_array: false, signed_access_and_id_verified_with_jwks: true,
      id_token_otp_amr: true, incorrect_code_rejected: true, explicit_consent_this_run: result.explicit_consent,
      ...(!result.explicit_consent ? { prior_explicit_consent_evidence: priorConsentEvidence } : {}) };
    await shot("actual-issuer-first-company-wizard");
  });
  await check("pairwise canonical identity creates its first company and reaches real accounting", async () => {
    companyName = "Synthetic actual Py-mono " + crypto.randomUUID().slice(0, 8);
    await page.getByRole("textbox", { name: "Business name", exact: true }).fill(companyName);
    await page.getByRole("combobox", { name: "Country", exact: true }).selectOption("US");
    await page.getByRole("combobox", { name: "Base currency", exact: true }).selectOption("USD");
    await page.getByRole("combobox", { name: "Financial year start month", exact: true }).selectOption("1");
    const provisioning = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/v2/finance/identity/provision-company" && response.request().method() === "POST");
    await page.getByRole("button", { name: "Create workspace", exact: true }).click();
    const response = await provisioning; assert.ok(response.ok()); const operation = await response.json(); operationId = operation.id;
    await page.getByRole("heading", { name: "Your workspace is ready.", exact: true }).waitFor({ timeout: 90_000 });
    const active = await canonical("/api/v2/finance/identity/provisioning/" + operationId);
    assert.equal(active.state, "ACTIVE");
    tenantId = active.result_tenant_id; entityId = active.result_entity_id;
    report.company = { tenant_id: tenantId, entity_id: entityId, operation_id: operationId,
      protected_operation_owner_read_succeeded: true };
    report.provisioning_response = { id: active.id, state: active.state, result_tenant_id: tenantId,
      result_entity_id: entityId, public_fields: Object.keys(active).sort() };
    console.log("SCOPE " + JSON.stringify(report.company));
    await page.getByRole("button", { name: "Open Copilot", exact: true }).click();
    await page.getByRole("heading", { name: "What can I help with?", exact: true }).waitFor();
    const books = await canonical("/api/v2/finance/reads/core/books", tenantId);
    bookId = (books.data ?? books).items.find((book) => book.kind === "PRIMARY" && book.lifecycle === "ACTIVE").id;
    const account = await canonical("/api/v2/finance/commands/core.accounts.upsert", tenantId, { idempotency_key: crypto.randomUUID(),
      payload: { account_number: "1991", account_name: accountName, account_type: "ASSET", is_active: true } }, bookId);
    assert.equal(account.receipt.state, "SUCCEEDED");
    await page.getByRole("navigation", { name: "Workspaces", exact: true }).getByRole("link", { name: "Accounting", exact: true }).click();
    await page.getByText(accountName, { exact: true }).waitFor();
    assert.ok((await session()).hasRefresh && (await session()).hasId);
    report.company.book_id = bookId; await shot("actual-pymono-canonical-accounting");
  });
  const second = await newPage(context);
  await check("two real tabs share one automatic minute-TTL refresh with stable identity and retained ID token", async () => {
    await second.goto(web + "/app/tools/accounting", { waitUntil: "domcontentloaded" }); await second.getByText(accountName, { exact: true }).waitFor();
    assert.ok((await session()).webLocks);
    await poll(async () => packets.filter((packet) => packet.grant === "refresh_token").length >= 1,
      "Actual minute-TTL session did not rotate", 75_000);
    await Promise.all([...pendingPackets]); const refreshes = packets.filter((packet) => packet.grant === "refresh_token");
    assert.equal(refreshes.length, 1); assert.equal(refreshes[0].status, 200);
    assert.equal(Object.hasOwn(refreshes[0].body, "id_token"), false);
    await poll(async () => { const current = await tokens(); return current.refresh_token !== initialPacket.refresh_token; },
      "Actual rotated pair was not persisted");
    rotatedPacket = await tokens(); assert.ok(rotatedPacket.refresh_token !== initialPacket.refresh_token);
    assert.ok(rotatedPacket.access_token !== initialPacket.access_token && rotatedPacket.id_token === initialPacket.id_token);
    const access = await validatePair(rotatedPacket, initialSubject);
    const other = await tokens(second); assert.ok(other.refresh_token === rotatedPacket.refresh_token && other.access_token === rotatedPacket.access_token);
    const active = await canonical("/api/v2/finance/identity/provisioning/" + operationId);
    assert.equal(active.id, operationId); assert.equal(active.state, "ACTIVE"); assert.equal(active.result_tenant_id, tenantId);
    const mappings = await canonical("/auth/tenants"); assert.ok(mappings.tenant_mappings.some((mapping) => mapping.tenant_id === tenantId));
    assert.equal((await canonical("/api/v2/finance/identity/entity", tenantId)).display_name, companyName);
    await page.reload({ waitUntil: "domcontentloaded" }); await page.getByText(accountName, { exact: true }).waitFor();
    assert.equal(packets.filter((packet) => packet.grant === "refresh_token").length, 1);
    assert.ok((await tokens()).refresh_token === rotatedPacket.refresh_token);
    report.refresh = { real_ttl_seconds: access.exp - access.iat, tabs: 2, successful_rotations: 1,
      pairwise_subject_stable: true, protected_operation_owner_access_stable: true, original_id_token_retained: true,
      reload_preserves_rotated_pair: true };
    await shot("actual-pymono-after-rotation-reload");
  });
  await check("explicit sign-out revokes the current grant, clears hosted cookie and wipes both tabs", async () => {
    const cookie = (await context.cookies(issuer)).find((item) => item.name === "bd_oauth_session");
    assert.ok(cookie && cookie.httpOnly && cookie.sameSite === "Lax");
    const ended = page.waitForResponse((response) => new URL(response.url()).origin === issuer && new URL(response.url()).pathname === "/oauth/end_session");
    await page.getByRole("button", { name: "Settings & account", exact: true }).click();
    await page.getByRole("dialog", { name: "Settings & account", exact: true }).getByRole("button", { name: "Sign out", exact: true }).click();
    assert.equal((await ended).status(), 302);
    await page.waitForURL((url) => url.origin === web && url.pathname === "/app/sign-in");
    await Promise.all([signedOut(page), signedOut(second)]);
    assert.ok(revocations.includes(rotatedPacket.refresh_token));
    assert.equal((await context.cookies(issuer)).filter((item) => item.name === "bd_oauth_session").length, 0);
    assert.equal((await session()).pending, 0);
    const currentRejected = await tokenRequest(rotatedPacket.refresh_token); assert.equal(currentRejected.status, 400);
    const consumedRejected = await tokenRequest(initialPacket.refresh_token); assert.equal(consumedRejected.status, 400);
    await second.reload({ waitUntil: "domcontentloaded" }); await signedOut(second);
    report.logout = { current_refresh_revoked: true, old_refresh_rejected: true, hosted_top_level_redirect: true,
      hosted_http_only_lax_cookie_cleared: true, cross_tab_private_state_wiped: true };
    await shot("actual-pymono-signed-out");
  });
  await check("a second real hosted login reuses stable pairwise identity and reused RT forces automatic reauthentication", async () => {
    const fresh = await browser.newContext({ viewport: { width: 1440, height: 960 } }); contexts.add(fresh); page = await newPage(fresh);
    await page.goto(web + "/app/tools/accounting", { waitUntil: "domcontentloaded" });
    const login = await hostedLogin(page); await validatePair(login.body, initialSubject);
    await page.getByText(accountName, { exact: true }).waitFor(); const start = packets.filter((packet) => packet.grant === "refresh_token").length;
    await poll(async () => packets.filter((packet) => packet.grant === "refresh_token").length > start,
      "Second actual session did not refresh", 75_000);
    const refreshed = packets.filter((packet) => packet.grant === "refresh_token")[start]; assert.equal(refreshed.status, 200);
    await poll(async () => (await tokens()).refresh_token !== login.body.refresh_token, "Second rotated pair not saved");
    const latest = await tokens(); assert.ok(latest.refresh_token && latest.refresh_token !== login.body.refresh_token);
    const requestsBeforeRejection = report.requests.filter((request) => request.phase === "request" &&
      request.origin === issuer && request.path === "/oauth/token" && request.grant_type === "refresh_token").length;
    const rejectedResponse = page.waitForResponse((response) => new URL(response.url()).origin === issuer &&
      new URL(response.url()).pathname === "/oauth/token" && response.request().method() === "POST" &&
      new URLSearchParams(response.request().postData() || "").get("grant_type") === "refresh_token" &&
      response.status() === 400, { timeout: 75_000 });
    const replay = await tokenRequest(login.body.refresh_token); assert.equal(replay.status, 400);
    // Real service rejects the successor family after consumed-token reuse.
    // Let the unmodified client's next real expiry timer discover that state.
    await poll(async () => !(await session()).access, "Revoked family did not require automatic sign-in", 75_000);
    assert.equal((await rejectedResponse).status(), 400);
    // Await the response-body observer before any navigation can interrupt it.
    // A visible signed-out UI alone does not imply that telemetry has settled.
    await Promise.all([...pendingPackets]); await signedOut(page);
    const failures = packets.filter((packet) => packet.grant === "refresh_token" && packet.status === 400);
    assert.equal(failures.length, 1);
    const refreshRequests = () => report.requests.filter((request) => request.phase === "request" &&
      request.origin === issuer && request.path === "/oauth/token" && request.grant_type === "refresh_token").length;
    assert.equal(refreshRequests() - requestsBeforeRejection, 1);
    await page.reload({ waitUntil: "domcontentloaded" }); await signedOut(page);
    await Promise.all([...pendingPackets]); assert.equal(refreshRequests() - requestsBeforeRejection, 1);
    report.reuse = { second_hosted_otp_login: true, stable_pairwise_subject: true,
      consumed_refresh_rejected: true, successor_family_automatically_rejected: true,
      rejected_refresh_response_status: 400, rejected_response_observer_completed_before_reload: true,
      rejected_refresh_requests: 1, reload_did_not_replay_refresh: true, automatic_sign_in_required: true };
    await shot("actual-pymono-reuse-family-sign-in-required");
  });
  if (fixture.synthetic_phone) await check("reserved phone hosted OTP creates isolated books and preserves its distinct identity across sign-ins", async () => {
    assert.equal(fixture.synthetic_phone, "+12025550123");
    const phoneContext = await browser.newContext({ viewport: { width: 1440, height: 960 } }); contexts.add(phoneContext);
    page = await newPage(phoneContext); await page.goto(web + "/app/onboarding", { waitUntil: "domcontentloaded" });
    const login = await hostedLogin(page, true, "phone");
    assert.equal(login.explicit_consent, true); const phoneClaims = await validatePair(login.body);
    assert.ok(phoneClaims.sub !== initialSubject, "Distinct synthetic email and phone users must have separate pairwise identities");
    await page.getByRole("heading", { name: "Tell us about the business.", exact: true }).waitFor();
    assert.equal((await canonical("/auth/tenants")).tenant_mappings.length, 0);
    const phoneCompany = "Synthetic phone workspace " + crypto.randomUUID().slice(0, 8);
    await page.getByRole("textbox", { name: "Business name", exact: true }).fill(phoneCompany);
    await page.getByRole("combobox", { name: "Country", exact: true }).selectOption("US");
    await page.getByRole("combobox", { name: "Base currency", exact: true }).selectOption("USD");
    await page.getByRole("combobox", { name: "Financial year start month", exact: true }).selectOption("1");
    const provisioning = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/v2/finance/identity/provision-company" && response.request().method() === "POST");
    await page.getByRole("button", { name: "Create workspace", exact: true }).click();
    const response = await provisioning; assert.ok(response.ok()); const operation = await response.json();
    await page.getByRole("heading", { name: "Your workspace is ready.", exact: true }).waitFor({ timeout: 90_000 });
    const active = await canonical("/api/v2/finance/identity/provisioning/" + operation.id);
    assert.equal(active.state, "ACTIVE"); assert.ok(active.result_tenant_id !== tenantId);
    await page.getByRole("button", { name: "Open Copilot", exact: true }).click();
    await page.getByRole("heading", { name: "What can I help with?", exact: true }).waitFor();
    const books = await canonical("/api/v2/finance/reads/core/books", active.result_tenant_id);
    const phoneBook = (books.data ?? books).items.find((book) => book.kind === "PRIMARY" && book.lifecycle === "ACTIVE");
    assert.ok(phoneBook && phoneBook.id !== bookId);
    const phoneAccount = "Phone workspace only " + crypto.randomUUID().slice(0, 8);
    const created = await canonical("/api/v2/finance/commands/core.accounts.upsert", active.result_tenant_id,
      { idempotency_key: crypto.randomUUID(), payload: { account_number: "1992", account_name: phoneAccount,
        account_type: "ASSET", is_active: true } }, phoneBook.id);
    assert.equal(created.receipt.state, "SUCCEEDED");
    await page.getByRole("navigation", { name: "Workspaces", exact: true }).getByRole("link", { name: "Accounting", exact: true }).click();
    await page.getByText(phoneAccount, { exact: true }).waitFor();
    assert.equal(await page.getByText(accountName, { exact: true }).count(), 0);
    assert.equal((await canonical("/api/v2/finance/identity/entity", active.result_tenant_id)).display_name, phoneCompany);
    await shot("actual-phone-canonical-accounting");
    async function phoneSignOut() {
      const ended = page.waitForResponse((result) => new URL(result.url()).origin === issuer && new URL(result.url()).pathname === "/oauth/end_session");
      await page.getByRole("button", { name: "Settings & account", exact: true }).click();
      await page.getByRole("dialog", { name: "Settings & account", exact: true }).getByRole("button", { name: "Sign out", exact: true }).click();
      assert.equal((await ended).status(), 302);
      await page.waitForURL((url) => url.origin === web && url.pathname === "/app/sign-in"); await signedOut(page);
      assert.equal(await page.getByText(phoneAccount, { exact: true }).count(), 0);
      assert.equal((await page.context().cookies(issuer)).filter((item) => item.name === "bd_oauth_session").length, 0);
    }
    await phoneSignOut();
    const repeated = await browser.newContext({ viewport: { width: 1440, height: 960 } }); contexts.add(repeated);
    page = await newPage(repeated); await page.goto(web + "/app/tools/accounting", { waitUntil: "domcontentloaded" });
    const secondLogin = await hostedLogin(page, false, "phone"); await validatePair(secondLogin.body, phoneClaims.sub);
    await page.getByText(phoneAccount, { exact: true }).waitFor();
    assert.equal((await canonical("/api/v2/finance/identity/entity", active.result_tenant_id)).display_name, phoneCompany);
    await phoneSignOut();
    report.phone = { reserved_fictional_identifier: true, actual_hosted_otp_logins: 2, incorrect_code_rejected: true,
      pairwise_subject: phoneClaims.sub, distinct_from_email_identity: true, stable_across_sign_ins: true,
      tenant_id: active.result_tenant_id, entity_id: active.result_entity_id, book_id: phoneBook.id,
      operation_id: operation.id, initial_assignment_count: 0, canonical_accounting_verified: true,
      email_account_rows_absent: true, hosted_logout_and_private_wipe: true };
    console.log("PHONE_SCOPE " + JSON.stringify({ tenant_id: active.result_tenant_id,
      entity_id: active.result_entity_id, operation_id: operation.id, pairwise_subject: phoneClaims.sub }));
    await shot("actual-phone-signed-out");
  });
  await check("actual identity integration has no browser errors or synthetic-token shortcuts", async () => {
    await Promise.all([...pendingPackets]); assert.deepEqual(report.page_errors, []);
    assert.ok(report.requests.every((request) => [web, api, issuer].includes(request.origin) || publicHostedFont(request)));
    assert.ok(!report.requests.some((request) => ["/dev/token", "/__test__/token", "/__test__/control"].includes(request.path)));
    report.development_token_browser_requests = 0;
    report.public_asset_exception = { source: "Pinned Py-mono routes/assets/authorize.css:1 and hosted CSP",
      source_sha: fixture.source_sha, origin: "https://fonts.googleapis.com", path: "/css2", method: "GET",
      resource_type: "stylesheet", exact_source_query_only: true, credentials_permitted: false,
      observed_requests: report.requests.filter(publicHostedFont).length };
    report.protocol_counts = { authorization_code_exchanges: packets.filter((packet) => packet.grant === "authorization_code").length,
      successful_refreshes: packets.filter((packet) => packet.grant === "refresh_token" && packet.status === 200).length,
      rejected_refreshes: packets.filter((packet) => packet.grant === "refresh_token" && packet.status === 400).length,
      browser_revocations: revocations.length };
  });
}
const watchdog = setTimeout(() => { report.fatal = "Actual Py-mono verification exceeded 360 seconds"; save(); process.exit(2); }, 360_000);
watchdog.unref();
main().catch((error) => { report.fatal = safeError(error); console.error("BLOCKED " + report.fatal); }).finally(async () => {
  for (const context of contexts) await context.close().catch(() => {});
  await browser?.close().catch(() => {}); clearTimeout(watchdog);
  report.finished_at = new Date().toISOString(); report.totals = { passed: report.checks.filter((check) => check.status === "PASS").length,
    failed: report.checks.filter((check) => check.status === "FAIL").length }; save();
  console.log("Actual Py-mono evidence: " + out); process.exitCode = report.fatal || report.totals.failed ? 1 : 0;
});
