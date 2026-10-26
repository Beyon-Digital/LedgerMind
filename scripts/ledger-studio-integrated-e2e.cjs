/* Real LedgerMind browser integration, using synthetic company data.
 * No route interception: Chromium talks to the running core and PostgreSQL.
 * Inference, when configured, is a scripted loopback provider, never live AI.
 * Run after the core, data services, Vite and loopback provider are ready:
 *   node scripts/ledger-studio-integrated-e2e.cjs [web-origin] [api-origin]
 * Optional: LEDGER_E2E_OUT, LEDGER_E2E_PROVIDER, PLAYWRIGHT_MODULE.
 * Development tokens stay in memory and the isolated browser context.
 */
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");

const web = process.argv[2] || "http://127.0.0.1:3000";
const api = process.argv[3] || "http://127.0.0.1:8000";
const provider = process.env.LEDGER_E2E_PROVIDER || "http://127.0.0.1:18081";
for (const endpoint of [web, api, provider]) {
  assert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(endpoint).hostname));
}
const stamp = new Date().toISOString().replace(/[:.]/g, "-");
const out = process.env.LEDGER_E2E_OUT || `/tmp/ledger-studio-browser-${stamp}`;
fs.mkdirSync(out, { recursive: true });
const runId = crypto.randomUUID();
const companyName = `Synthetic browser ${runId.slice(0, 8)}`;
const report = {
  mode: "Real browser/core/PostgreSQL; synthetic company and simulated loopback inference",
  source_sha: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(),
  started_at: new Date().toISOString(),
  web_origin: web,
  api_origin: api,
  checks: [],
  screenshots: [],
  browser_requests: [],
  page_errors: [],
  limitations: [
    "Development bearer authentication; no real OTP/PKCE delivery was verified.",
    "Loopback scripted inference is simulated; no live inference or user credential was used.",
    "Linux Chromium does not verify native macOS/Tauri, Windows, Safari or physical devices.",
    "Main does not include draft PR139 durable PDF extraction; unsupported recovery is tested separately.",
    "Offline upload retry proves failure before transmission, not loss of a committed upload response.",
  ],
};
let browser;
let context;
let page;
let token;
let tenantId;
let bookId;
let journalDescription;
let conversationId;
let uploaded;
let expectedUpload;
const save = () => fs.writeFileSync(path.join(out, "report.json"), JSON.stringify(report, null, 2));
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function shot(name, target = page) {
  if (!target || target.isClosed()) return;
  const file = path.join(out, `${name}.png`);
  await target.screenshot({ path: file, fullPage: false });
  report.screenshots.push(file);
  save();
}
async function check(name, action) {
  const start = Date.now();
  try {
    await action();
    report.checks.push({ name, status: "PASS", elapsed_ms: Date.now() - start });
    console.log(`PASS ${name}`);
  } catch (error) {
    report.checks.push({ name, status: "FAIL", error: error.message, elapsed_ms: Date.now() - start });
    console.log(`FAIL ${name}: ${error.message}`);
    await shot(`failure-${report.checks.length}`).catch(() => {});
  }
  save();
}
async function request(route, { method = "GET", body, authenticated = true, headers = {} } = {}) {
  const response = await fetch(api + route, {
    method,
    headers: {
      ...(authenticated && token ? { authorization: `Bearer ${token}`, "x-tenant-id": tenantId } : {}),
      ...(body === undefined || Buffer.isBuffer(body) ? {} : { "content-type": "application/json" }),
      ...headers,
    },
    body: body === undefined ? undefined : Buffer.isBuffer(body) ? body : JSON.stringify(body),
    signal: AbortSignal.timeout(90_000),
  });
  const bytes = Buffer.from(await response.arrayBuffer());
  let data;
  try { data = JSON.parse(bytes.toString()); } catch { data = null; }
  if (!response.ok) throw new Error(`${method} ${route.split("?")[0]}: HTTP ${response.status} ${JSON.stringify(data).slice(0, 500)}`);
  return { data, bytes, status: response.status };
}
function unwrap(body) { return body && Object.hasOwn(body, "data") ? body.data : body; }
async function read(route) { return unwrap((await request(route)).data); }
async function poll(action, predicate, description, timeout = 30_000) {
  const end = Date.now() + timeout;
  do {
    const value = await action();
    if (predicate(value)) return value;
    await sleep(150);
  } while (Date.now() < end);
  throw new Error(`Timed out: ${description}`);
}
async function go(route, heading) {
  await page.goto(web + route, { waitUntil: "domcontentloaded" });
  if (heading) await page.getByRole("heading", { name: heading, exact: true }).waitFor();
}
async function assertNoPageOverflow(target = page) {
  const box = await target.evaluate(() => ({
    width: innerWidth,
    document: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
  }));
  assert.ok(box.document <= box.width + 1 && box.body <= box.width + 1, JSON.stringify(box));
}
async function configureContext(authenticated = true, viewport = { width: 1440, height: 960 }) {
  const result = await browser.newContext({ viewport, colorScheme: "light", reducedMotion: "reduce", acceptDownloads: true });
  await result.addInitScript(({ api, token, tenantId }) => {
    window.__LEDGERMIND_CONFIG__ = { apiBaseUrl: api, local: false, desktop: false,
      authIssuerUrl: "", authClientId: "", authAudience: "" };
    if (token) localStorage.setItem("ledgermind.access_token", token);
    if (tenantId) localStorage.setItem("ledgermind.active_tenant_id", tenantId);
    if (!localStorage.getItem("ledgermind.theme")) localStorage.setItem("ledgermind.theme", "light");
  }, { api, token: authenticated ? token : null, tenantId: authenticated ? tenantId : null });
  return result;
}
async function createAccount(number, name, type) {
  await page.getByRole("button", { name: "New account", exact: true }).first().click();
  const dialog = page.getByRole("dialog", { name: "New account", exact: true });
  await dialog.getByLabel("Account number", { exact: false }).fill(number);
  await dialog.getByLabel("Account name", { exact: false }).fill(name);
  await dialog.getByLabel("Type", { exact: true }).selectOption(type);
  await dialog.getByRole("button", { name: "Create account", exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  await page.getByText(name, { exact: true }).waitFor();
}
async function main() {
  assert.deepEqual((await request("/health", { authenticated: false })).data, { status: "ok" });
  token = (await request("/dev/token", { method: "POST", body: {}, authenticated: false })).data.token;
  assert.ok(token);
  const operation = (await request("/api/v2/finance/identity/provision-company", { method: "POST", body: {
    idempotency_key: `browser-company:${runId}`,
    payload: { organization: { kind: "new", name: companyName }, entity_display_name: companyName,
      preferences: { base_currency: "USD", country: "US", fiscal_year_start_month: 1, business_type: "service" }, accounting_timezone: "UTC" },
  } })).data;
  assert.equal(operation.state, "ACTIVE");
  tenantId = operation.result_tenant_id;
  assert.ok(tenantId);
  token = (await request("/dev/token", { method: "POST", body: { tenantId }, authenticated: false })).data.token;
  assert.ok(token);
  report.company = { label: companyName, tenant_id: tenantId };
  const books = await read("/api/v2/finance/reads/core/books");
  bookId = (books.items || []).find((book) => book.kind === "PRIMARY")?.id;
  report.primary_book_id = bookId || null;
  save();
  browser = await chromium.launch({ executablePath: "/usr/bin/chromium", headless: true, args: ["--no-sandbox", "--disable-dev-shm-usage"] });
  context = await configureContext();
  page = await context.newPage();
  page.setDefaultTimeout(20_000);
  page.on("pageerror", (error) => { report.page_errors.push(error.message); save(); });
  page.on("response", (response) => {
    const url = new URL(response.url());
    if (url.origin === api && report.browser_requests.length < 500) {
      report.browser_requests.push({ method: response.request().method(), path: url.pathname, status: response.status() });
    }
  });

  await check("signed-out brand and honest sign-in gate", async () => {
    const signedOut = await configureContext(false);
    const target = await signedOut.newPage();
    await target.goto(web + "/app/ask", { waitUntil: "domcontentloaded" });
    assert.equal(await target.getByRole("textbox", { name: "Message Copilot" }).count(), 0);
    await target.getByRole("button", { name: /sign in|continue/i }).first().waitFor();
    await shot("signed-out-desktop", target);
    await signedOut.close();
  });
  await check("real authenticated Copilot landing and bespoke artwork", async () => {
    await go("/app", "What can I help with?");
    assert.equal(new URL(page.url()).pathname, "/app/ask");
    await page.getByRole("textbox", { name: "Message Copilot" }).waitFor();
    await page.getByRole("combobox", { name: "AI model" }).waitFor();
    assert.ok(await page.locator(".lm-chat-intro-art svg").count());
    assert.ok(report.browser_requests.some((r) => r.path === "/api/v1/copilot/models"));
    await assertNoPageOverflow();
    await shot("copilot-desktop-light");
  });
  await check("preferences save persists in PostgreSQL after reload", async () => {
    await go("/app/settings", "Workspace settings");
    await page.getByText(companyName, { exact: true }).waitFor();
    const before = (await request("/api/v1/preferences")).data;
    const month = before.fiscal_year_start_month === 2 ? 3 : 2;
    await page.getByRole("combobox", { name: "Financial year start month" }).selectOption(String(month));
    await page.getByRole("button", { name: "Save preferences", exact: true }).click();
    await page.getByText("Preferences saved", { exact: true }).waitFor();
    const after = (await request("/api/v1/preferences")).data;
    assert.equal(after.fiscal_year_start_month, month);
    assert.equal(after.version, before.version + 1);
    await page.reload({ waitUntil: "domcontentloaded" });
    await poll(() => page.getByRole("combobox", { name: "Financial year start month" }).inputValue(), (value) => value === String(month), "reloaded preference");
    await shot("settings-desktop-light");
  });
  await check("stale preferences are rejected and recover latest state", async () => {
    const before = (await request("/api/v1/preferences")).data;
    const next = before.fiscal_year_start_month === 4 ? 5 : 4;
    await request("/api/v1/preferences", { method: "PUT", body: { base_currency: before.base_currency, country: before.country,
      business_type: before.business_type, fiscal_year_start_month: next, expected_version: before.version } });
    await page.getByRole("combobox", { name: "Financial year start month" }).selectOption("6");
    await page.getByRole("button", { name: "Save preferences", exact: true }).click();
    await page.getByText("Preferences changed elsewhere", { exact: true }).waitFor();
    assert.equal((await request("/api/v1/preferences")).data.fiscal_year_start_month, next);
    await page.getByRole("button", { name: "Reload latest preferences", exact: true }).click();
    await poll(() => page.getByRole("combobox", { name: "Financial year start month" }).inputValue(), (value) => value === String(next), "fresh preferences after conflict");
  });
  await check("theme changes persist and system theme follows browser", async () => {
    await page.getByRole("button", { name: "Dark", exact: true }).click();
    assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
    await page.reload({ waitUntil: "domcontentloaded" });
    assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
    await shot("settings-desktop-dark");
    await page.getByRole("button", { name: "System", exact: true }).click();
    await page.emulateMedia({ colorScheme: "light", reducedMotion: "reduce" });
    await poll(() => page.locator("html").getAttribute("data-theme"), (value) => value === "light", "system light theme");
    await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
    await poll(() => page.locator("html").getAttribute("data-theme"), (value) => value === "dark", "system dark theme");
    await page.getByRole("button", { name: "Light", exact: true }).click();
  });
  await check("account creation uses UI and authoritative book reads", async () => {
    assert.ok(bookId, "Fresh provisioning must create a readable primary book");
    await go("/app/tools/accounting", "Accounting");
    await createAccount("1810", "Synthetic browser cash", "ASSET");
    await createAccount("4810", "Synthetic browser revenue", "REVENUE");
    const accounts = await read(`/api/v2/finance/reads/core/accounts?book_id=${bookId}&limit=200`);
    assert.ok(accounts.items.some((account) => account.account_number === "1810" && account.account_name === "Synthetic browser cash"));
    assert.ok(accounts.items.some((account) => account.account_number === "4810"));
    await shot("accounting-desktop-light");
  });
  await check("exact journal posts from UI and survives reload/drilldown", async () => {
    assert.ok(bookId, "Fresh provisioning must create a readable primary book");
    await go("/app/tools/accounting", "Accounting");
    await page.getByRole("button", { name: "Journal entry", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Journal entry", exact: true });
    journalDescription = `Browser exact journal ${runId.slice(0, 8)}`;
    await dialog.getByLabel("Description", { exact: false }).fill(journalDescription);
    await dialog.getByLabel("Account #1", { exact: true }).fill("1810");
    await dialog.getByLabel("Account #2", { exact: true }).fill("4810");
    await dialog.getByLabel("Debit", { exact: true }).nth(0).fill("1234.5678");
    await dialog.getByLabel("Credit", { exact: true }).nth(1).fill("1234.5678");
    await dialog.getByRole("button", { name: "Post entry", exact: true }).click();
    await dialog.waitFor({ state: "hidden" });
    const accounts = await read(`/api/v2/finance/reads/core/accounts?book_id=${bookId}&limit=200`);
    assert.equal(accounts.items.find((account) => account.account_number === "1810").balance, "1234.5678");
    await go("/app/tools/journal", "Journal");
    await page.getByText(journalDescription, { exact: true }).click();
    await page.getByText("1234.5678", { exact: true }).first().waitFor();
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByText(journalDescription, { exact: true }).first().waitFor();
    await shot("journal-detail-desktop");
  });
  await check("document offline failure retains file and real retry records immutable bytes", async () => {
    await go("/app/money/documents/new", "Add a document");
    expectedUpload = Buffer.from(`Synthetic browser receipt ${runId}\nAmount: 12.3400 USD\n`);
    await page.locator('input[type="file"]').setInputFiles({ name: `synthetic-${runId.slice(0, 8)}.txt`, mimeType: "text/plain", buffer: expectedUpload });
    await context.setOffline(true);
    await page.getByRole("button", { name: "Upload and check details", exact: true }).click();
    await page.getByRole("alert").first().waitFor();
    assert.equal(await page.locator('input[type="file"]').evaluate((input) => input.files.length), 1);
    await context.setOffline(false);
    await page.getByRole("button", { name: "Upload and check details", exact: true }).click();
    await page.waitForURL(/\/app\/money\/documents\/[a-f0-9-]+$/);
    await page.getByRole("heading", { name: "Check extracted details", exact: true }).waitFor();
    const media = (await request("/api/v1/media")).data;
    const objects = media.objects || media.items || [];
    uploaded = objects.find((object) => object.original_filename === `synthetic-${runId.slice(0, 8)}.txt`);
    assert.ok(uploaded, "Uploaded object must be returned by the real media list");
    const downloaded = (await request(`/api/v1/media/${uploaded.id}/download`)).bytes;
    assert.deepEqual(downloaded, expectedUpload);
    assert.equal(uploaded.checksum_sha256, crypto.createHash("sha256").update(expectedUpload).digest("hex"));
    report.upload = { object_id: uploaded.id, evidence_id: page.url().split("/").pop(), size_bytes: downloaded.length, checksum_sha256: uploaded.checksum_sha256 };
    await shot("document-review-desktop");
  });
  await check("unsupported extraction leaves manual draft and persists reload", async () => {
    assert.ok(uploaded, "Document upload prerequisite failed");
    await page.getByRole("button", { name: "Extract text on this device", exact: true }).click();
    await page.getByRole("alert").first().waitFor();
    await page.getByText(/Extraction isn't available for this file/).waitFor();
    await page.getByLabel("Vendor reference", { exact: false }).fill(`SYN-${runId.slice(0, 8)}`);
    await page.getByLabel("Declared total", { exact: false }).fill("12.3400");
    await page.getByText(/Saved on this device/).waitFor();
    await page.reload({ waitUntil: "domcontentloaded" });
    assert.equal(await page.getByLabel("Vendor reference", { exact: false }).inputValue(), `SYN-${runId.slice(0, 8)}`);
    assert.equal(await page.getByLabel("Declared total", { exact: false }).inputValue(), "12.3400");
  });
  await check("durable Copilot tool run streams and persists in history", async () => {
    await go("/app/ask", "What can I help with?");
    await page.getByRole("combobox", { name: "AI model" }).selectOption("synthetic-e2e");
    const message = `ledger-e2e:tool Browser read ${runId.slice(0, 8)}`;
    await page.getByRole("textbox", { name: "Message Copilot" }).fill(message);
    await page.getByRole("button", { name: "Send message", exact: true }).click();
    await page.waitForURL(/conversation=/);
    conversationId = new URL(page.url()).searchParams.get("conversation");
    assert.ok(conversationId);
    const detail = await poll(() => request(`/api/v1/copilot/conversations/${conversationId}`).then((r) => r.data),
      (body) => body.messages?.some((message) => message.role === "assistant"), "assistant persisted", 60_000);
    const userMessage = detail.messages.find((item) => item.role === "user" && item.content === message);
    assert.ok(userMessage?.run_id);
    const run = (await request(`/api/v1/copilot/runs/${userMessage.run_id}`)).data.run;
    assert.equal(run.status, "completed");
    assert.ok(detail.messages.some((item) => item.role === "tool"), "Real tool result must persist");
    await page.getByRole("button", { name: "Send message", exact: true }).waitFor();
    await shot("copilot-tool-result-desktop");
    await go("/app/ask/history", "Chat history");
    await page.getByText(message, { exact: true }).first().click();
    assert.equal(new URL(page.url()).searchParams.get("conversation"), conversationId);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByText(message, { exact: true }).last().waitFor();
    assert.ok(report.browser_requests.some((r) => /\/events$/.test(r.path) && r.status === 200));
    report.conversation_id = conversationId;
  });
  await check("Copilot cancellation persists through reload", async () => {
    await go("/app/ask", "What can I help with?");
    const holdId = `browser-${runId}`;
    await page.getByRole("combobox", { name: "AI model" }).selectOption("synthetic-e2e");
    await page.getByRole("textbox", { name: "Message Copilot" }).fill(`ledger-e2e:hold:${holdId}`);
    await page.getByRole("button", { name: "Send message", exact: true }).click();
    await page.waitForURL(/conversation=/);
    const id = new URL(page.url()).searchParams.get("conversation");
    await page.getByRole("button", { name: "Stop response", exact: true }).click();
    const detail = await poll(() => request(`/api/v1/copilot/conversations/${id}`).then((r) => r.data),
      (body) => body.messages?.some((item) => item.role === "user" && item.run_id), "cancel run message");
    const runId = detail.messages.find((item) => item.role === "user").run_id;
    await poll(() => request(`/api/v1/copilot/runs/${runId}`).then((r) => r.data.run),
      (run) => run.status === "cancelled", "cancelled persisted");
    await fetch(`${provider}/__test__/release/${encodeURIComponent(holdId)}`, { method: "POST", signal: AbortSignal.timeout(10_000) });
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByRole("button", { name: "Send message", exact: true }).waitFor();
    assert.equal((await request(`/api/v1/copilot/runs/${runId}`)).data.run.status, "cancelled");
  });
  await check("compact navigation, artwork, focus and page width", async () => {
    for (const viewport of [{ width: 375, height: 812 }, { width: 768, height: 1024 }]) {
      await page.setViewportSize(viewport);
      await go("/app/ask", "What can I help with?");
      await assertNoPageOverflow();
      const opener = page.getByRole("button", { name: "Open sidebar", exact: true });
      if (await opener.isVisible()) {
        await opener.click();
        const dialog = page.getByRole("dialog", { name: "LedgerMind", exact: true });
        await dialog.getByRole("link", { name: "Accounting", exact: true }).click();
        await page.getByRole("heading", { name: "Accounting", exact: true }).waitFor();
        await dialog.waitFor({ state: "hidden" });
        await page.getByRole("button", { name: "New account", exact: true }).first().click();
        const accountDialog = page.getByRole("dialog", { name: "New account", exact: true });
        await accountDialog.getByLabel("Account number", { exact: false }).waitFor();
        await page.keyboard.press("Escape");
        await accountDialog.waitFor({ state: "hidden" });
      }
      await go("/app/home", "Your business, at a glance");
      await assertNoPageOverflow();
      await shot(`overview-${viewport.width}-light`);
      await go("/app/settings", "Workspace settings");
      await page.getByRole("button", { name: "Dark", exact: true }).click();
      await assertNoPageOverflow();
      await shot(`settings-${viewport.width}-dark`);
      await page.getByRole("button", { name: "Light", exact: true }).click();
    }
  });
  await check("no browser exceptions and real cross-origin API traffic", async () => {
    assert.deepEqual(report.page_errors, []);
    assert.ok(report.browser_requests.some((request) => request.method === "POST" && request.path === "/api/v2/finance/commands/core.accounts.upsert"));
    assert.ok(report.browser_requests.some((request) => request.method === "PUT" && request.path === "/api/v1/preferences" && request.status === 200));
    assert.ok(report.browser_requests.some((request) => request.method === "POST" && request.path === "/api/v1/media" && request.status < 300));
  });
}

const watchdog = setTimeout(() => {
  report.fatal = "Bounded browser integration exceeded 480 seconds";
  save();
  process.exit(2);
}, 480_000);
watchdog.unref();
main().catch((error) => {
  report.fatal = error.message;
  console.error(`BLOCKED ${error.message}`);
}).finally(async () => {
  await context?.setOffline(false).catch(() => {});
  await browser?.close().catch(() => {});
  clearTimeout(watchdog);
  report.finished_at = new Date().toISOString();
  report.totals = { passed: report.checks.filter((c) => c.status === "PASS").length,
    failed: report.checks.filter((c) => c.status === "FAIL").length };
  save();
  console.log(`Browser evidence: ${out}`);
  process.exitCode = report.fatal || report.totals.failed ? 1 : 0;
});
