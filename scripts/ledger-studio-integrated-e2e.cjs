/* Real LedgerMind browser integration, using synthetic company data.
 * No route interception: Chromium talks to the running core and PostgreSQL.
 * Inference, when configured, is a scripted loopback provider, never live AI.
 * Run after the core, data services, Vite and loopback provider are ready:
 *   node scripts/ledger-studio-integrated-e2e.cjs [web-origin] [api-origin]
 * LEDGER_E2E_USE_RUNTIME_CONFIG=1 consumes the production server's real
 * runtime-config.json; it never injects replacement configuration.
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
const publicOnly = process.env.LEDGER_E2E_PUBLIC_ONLY === "1";
const useServerRuntimeConfig = process.env.LEDGER_E2E_USE_RUNTIME_CONFIG === "1";
for (const endpoint of [web, api, provider]) {
  assert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(endpoint).hostname));
}
const stamp = new Date().toISOString().replace(/[:.]/g, "-");
const out = process.env.LEDGER_E2E_OUT || `/tmp/ledger-studio-browser-${stamp}`;
const workerReadyFile = path.join(out, "worker-ready");
fs.mkdirSync(out, { recursive: true });
const runId = crypto.randomUUID();
const companyName = `Synthetic browser ${runId.slice(0, 8)}`;
const journalAmount = process.env.LEDGER_E2E_AMOUNT || "999999999999999.9999";
assert.match(journalAmount, /^\d{1,24}\.\d{4}$/);
const negativeAssets = process.env.LEDGER_E2E_NEGATIVE_ASSETS === "1";
const assetBalance = `${negativeAssets ? "-" : ""}${journalAmount}`;
const report = {
  mode: "Real browser/core/PostgreSQL; synthetic company and simulated loopback inference",
  source_sha: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(),
  harness_sha256: crypto.createHash("sha256").update(fs.readFileSync(__filename)).digest("hex"),
  started_at: new Date().toISOString(),
  web_origin: web,
  api_origin: api,
  fixture_asset_balance: assetBalance,
  checks: [],
  screenshots: [],
  browser_requests: [],
  runtime_config_requests: [],
  amount_layouts: [],
  page_errors: [],
  limitations: [
    "Development bearer authentication; no real OTP/PKCE delivery was verified.",
    "Loopback scripted inference is simulated; no live inference or user credential was used.",
    "Linux Chromium does not verify native macOS/Tauri, Windows, Safari or physical devices.",
    "Document extraction is process-driven; successful worker progression is required for PDF acceptance.",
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
let journalPosted = false;
let journalKey;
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
      ...(authenticated && token ? { authorization: `Bearer ${token}` } : {}),
      ...(authenticated && tenantId ? { "x-tenant-id": tenantId } : {}),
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
async function verifyServerRuntimeConfig() {
  const response = await fetch(web + "/runtime-config.json", { signal: AbortSignal.timeout(10_000) });
  assert.equal(response.status, 200);
  assert.match(response.headers.get("content-type") || "", /application\/json/);
  const config = await response.json();
  assert.equal(config.apiBaseUrl, api);
  assert.equal(config.local, false);
  assert.equal(config.desktop, false);
  for (const field of ["authIssuerUrl", "authClientId", "authAudience"]) assert.equal(config[field], "");
  report.runtime_config = { source: "real production endpoint", ...config };
  const html = await fetch(web, { signal: AbortSignal.timeout(10_000) }).then((result) => result.text());
  assert.ok(!html.includes("/@vite/client") && !html.includes("/src/main.tsx"), "Production HTML must reference built assets");
  const asset = [...html.matchAll(/<script\b[^>]*\bsrc=["']([^"']+)["']/g)]
    .map((match) => new URL(match[1], web)).find((url) => url.origin === web && /^\/assets\/.*\.js$/.test(url.pathname));
  assert.ok(asset, "Production HTML must expose a built JavaScript asset");
  const assetResponse = await fetch(asset, { signal: AbortSignal.timeout(10_000) });
  assert.equal(assetResponse.status, 200);
  report.production_bundle = { path: asset.pathname, sha256: crypto.createHash("sha256")
    .update(Buffer.from(await assetResponse.arrayBuffer())).digest("hex") };
  save();
}
async function command(operation, payload, key = crypto.randomUUID()) {
  return (await request(`/api/v2/finance/commands/${operation}`, {
    method: "POST", body: { idempotency_key: key, payload },
  })).data;
}
function textOf(message) { return typeof message.content === "string" ? message.content : message.content?.text; }
function simplePdf(lines) {
  const escape = (text) => text.replace(/[\\()]/g, "\\$&");
  const content = "BT /F1 12 Tf 50 750 Td\n" + lines.map((line, index) =>
    `${index ? "0 -18 Td " : ""}(${escape(line)}) Tj`).join("\n") + "\nET\n";
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    `<< /Length ${Buffer.byteLength(content)} >>\nstream\n${content}endstream`,
  ];
  let pdf = "%PDF-1.4\n";
  const offsets = [0];
  for (const [index, object] of objects.entries()) {
    offsets.push(Buffer.byteLength(pdf));
    pdf += `${index + 1} 0 obj\n${object}\nendobj\n`;
  }
  const xref = Buffer.byteLength(pdf);
  pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  pdf += offsets.slice(1).map((offset) => `${String(offset).padStart(10, "0")} 00000 n \n`).join("");
  pdf += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(pdf);
}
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
  await page.getByRole("button", { name: companyName, exact: true }).waitFor();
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
  await result.addInitScript(({ web, api, token, tenantId, useServerRuntimeConfig }) => {
    if (location.origin !== web || !["http:", "https:"].includes(location.protocol)) return;
    if (!useServerRuntimeConfig) {
      window.__LEDGERMIND_CONFIG__ = { apiBaseUrl: api, local: false, desktop: false,
        authIssuerUrl: "", authClientId: "", authAudience: "" };
    }
    if (token) localStorage.setItem("ledgermind.access_token", token);
    if (tenantId) localStorage.setItem("ledgermind.active_tenant_id", tenantId);
    if (!localStorage.getItem("ledgermind.theme")) localStorage.setItem("ledgermind.theme", "light");
  }, { web: new URL(web).origin, api, token: authenticated ? token : null,
    tenantId: authenticated ? tenantId : null, useServerRuntimeConfig });
  return result;
}
async function publicMain() {
  if (useServerRuntimeConfig) await verifyServerRuntimeConfig();
  report.mode = "Real frontend-only public/auth visual inspection; backend and inference unverified";
  browser = await chromium.launch({ executablePath: "/usr/bin/chromium", headless: true, args: ["--no-sandbox", "--disable-dev-shm-usage"] });
  context = await configureContext(false);
  page = await context.newPage();
  page.setDefaultTimeout(20_000);
  page.on("pageerror", (error) => report.page_errors.push(error.message));
  for (const viewport of [{ width: 1440, height: 960 }, { width: 375, height: 812 }]) {
    await page.setViewportSize(viewport);
    await check(`public marketing layout ${viewport.width}px`, async () => {
      await page.goto(web, { waitUntil: "domcontentloaded" });
      await page.getByRole("heading", { level: 1 }).waitFor();
      await assertNoPageOverflow();
      await shot(`marketing-${viewport.width}-light`);
    });
    await check(`honest unconfigured sign-in gate ${viewport.width}px`, async () => {
      await page.goto(web + "/app/ask", { waitUntil: "domcontentloaded" });
      await page.getByText("Sign-in is unavailable", { exact: true }).waitFor();
      await assertNoPageOverflow();
      await shot(`sign-in-${viewport.width}-light`);
    });
  }
  assert.deepEqual(report.page_errors, []);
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
  if (useServerRuntimeConfig) await verifyServerRuntimeConfig();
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
  const entity = (await request("/api/v2/finance/identity/entity")).data;
  console.log("SCOPE " + JSON.stringify({ tenant_id: tenantId, entity_id: entity.entity_id || entity.id,
    book_id: bookId || null, worker_ready_file: workerReadyFile }));
  save();
  browser = await chromium.launch({ executablePath: "/usr/bin/chromium", headless: true, args: ["--no-sandbox", "--disable-dev-shm-usage"] });
  context = await configureContext();
  page = await context.newPage();
  page.setDefaultTimeout(20_000);
  page.on("pageerror", (error) => { report.page_errors.push(error.message); save(); });
  page.on("response", (response) => {
    const url = new URL(response.url());
    if (url.origin === web && url.pathname === "/runtime-config.json") {
      report.runtime_config_requests.push({ path: url.pathname, status: response.status(), content_type: response.headers()["content-type"] });
    }
    if (url.origin === api && report.browser_requests.length < 500) {
      report.browser_requests.push({ method: response.request().method(), path: url.pathname, status: response.status() });
    }
  });

  await check("signed-out brand and honest sign-in gate", async () => {
    const signedOut = await configureContext(false);
    const target = await signedOut.newPage();
    await target.goto(web + "/app/ask", { waitUntil: "domcontentloaded" });
    assert.equal(await target.getByRole("textbox", { name: "Message Copilot" }).count(), 0);
    await target.getByText("Sign-in is unavailable", { exact: true }).waitFor();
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
    if (useServerRuntimeConfig) {
      assert.ok(report.runtime_config_requests.some((request) => request.status === 200));
      const loaded = await page.evaluate(() => window.__LEDGERMIND_CONFIG__);
      for (const key of ["apiBaseUrl", "local", "desktop", "authIssuerUrl", "authClientId", "authAudience"]) {
        assert.equal(loaded[key], report.runtime_config[key]);
      }
    }
    await assertNoPageOverflow();
    await shot("copilot-desktop-light");
  });
  await check("preferences save persists in PostgreSQL after reload", async () => {
    await go("/app/settings", "Workspace settings");
    await page.getByRole("region", { name: "Workspace profile", exact: true })
      .getByText(companyName, { exact: true }).first().waitFor();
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
    await page.getByRole("tab", { name: "Dark", exact: true }).click();
    assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
    await page.reload({ waitUntil: "domcontentloaded" });
    assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
    await shot("settings-desktop-dark");
    await page.getByRole("tab", { name: "System", exact: true }).click();
    await page.emulateMedia({ colorScheme: "light", reducedMotion: "reduce" });
    await poll(() => page.locator("html").getAttribute("data-theme"), (value) => value === "light", "system light theme");
    await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
    await poll(() => page.locator("html").getAttribute("data-theme"), (value) => value === "dark", "system dark theme");
    await page.getByRole("tab", { name: "Light", exact: true }).click();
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
    await dialog.getByLabel("Debit", { exact: true }).nth(negativeAssets ? 1 : 0).fill(journalAmount);
    await dialog.getByLabel("Credit", { exact: true }).nth(negativeAssets ? 0 : 1).fill(journalAmount);
    const posting = page.waitForRequest((request) => request.method() === "POST" &&
      new URL(request.url()).pathname === "/api/v2/finance/commands/journal.post");
    await dialog.getByRole("button", { name: "Post entry", exact: true }).click();
    journalKey = JSON.parse((await posting).postData()).idempotency_key;
    assert.ok(journalKey);
    await dialog.waitFor({ state: "hidden" });
    const accounts = await read(`/api/v2/finance/reads/core/accounts?book_id=${bookId}&limit=200`);
    assert.equal(accounts.items.find((account) => account.account_number === "1810").balance, assetBalance);
    journalPosted = true;
    await go("/app/tools/journal", "Journal");
    await page.getByText(journalDescription, { exact: true }).click();
    await page.getByText(journalAmount, { exact: true }).first().waitFor();
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByText(journalDescription, { exact: false }).first().waitFor();
    const journalId = new URL(page.url()).pathname.split("/").pop();
    const journal = await read(`/api/v2/finance/reads/posting/get_journal?id=${journalId}`);
    assert.ok(journal.command_id);
    const postingReceipt = await read(`/api/v2/finance/reads/commands/get_receipt?command_id=${journal.command_id}`);
    assert.equal(postingReceipt.state, "SUCCEEDED");
    assert.ok(postingReceipt.completed_at && Number.isFinite(Date.parse(postingReceipt.completed_at)));
    await page.getByText("Recorded", { exact: true }).first().waitFor();
    await page.getByText("Posting command completed", { exact: true }).waitFor();
    const recordedTime = page.locator("time[datetime]");
    await recordedTime.waitFor();
    assert.equal(await recordedTime.getAttribute("datetime"), postingReceipt.completed_at);
    assert.ok((await recordedTime.innerText()).trim());
    report.journal_recorded = { journal_id: journalId, command_id: journal.command_id,
      completed_at: postingReceipt.completed_at, rendered_datetime: await recordedTime.getAttribute("datetime") };
    await shot("journal-detail-desktop");
  });
  await check("journal outcome recovery reads original receipt without resubmitting", async () => {
    assert.ok(journalPosted && journalKey, "A verified committed journal is required for receipt recovery");
    const posts = () => report.browser_requests.filter((request) => request.method === "POST" &&
      request.path === "/api/v2/finance/commands/journal.post").length;
    const beforePosts = posts();
    const before = await read(`/api/v2/finance/reads/core/journals?book_id=${bookId}&limit=200`);
    await go(`/app/recovery/unknown?op=journal.post&key=${encodeURIComponent(journalKey)}`, "Checking the outcome");
    await page.getByText("The action is recorded", { exact: true }).waitFor();
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByText("The action is recorded", { exact: true }).waitFor();
    const after = await read(`/api/v2/finance/reads/core/journals?book_id=${bookId}&limit=200`);
    assert.equal(after.items.length, before.items.length);
    assert.equal(posts(), beforePosts);
    await shot("journal-receipt-recovery-desktop");
  });
  await check("document offline failure retains file and real retry records immutable bytes", async () => {
    if (process.env.LEDGER_E2E_WAIT_FOR_WORKER === "1") {
      await poll(async () => fs.existsSync(workerReadyFile), Boolean, "registered process worker readiness marker", 240_000);
    }
    await go("/app/money/documents/new", "Add a document");
    expectedUpload = Buffer.from(`Synthetic browser receipt ${runId}\nAmount: 12.3400 USD\n`);
    await page.locator('input[type="file"]').setInputFiles({ name: `synthetic-${runId.slice(0, 8)}.txt`, mimeType: "text/plain", buffer: expectedUpload });
    await page.getByRole("button", { name: "Choose a different file", exact: true }).waitFor();
    try {
      await context.setOffline(true);
      await page.getByRole("button", { name: "Upload and extract details", exact: true }).click();
      await page.getByRole("alert").first().waitFor();
      assert.equal(await page.locator('input[type="file"]').evaluate((input) => input.files.length), 1);
    } finally {
      await context.setOffline(false);
    }
    await page.getByRole("button", { name: "Upload and extract details", exact: true }).click();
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
    const evidenceId = report.upload.evidence_id;
    const job = await poll(() => read(`/api/v2/finance/reads/evidence/extraction_status?evidence_id=${evidenceId}`),
      (value) => value?.state === "DEAD", "unsupported extraction reaches durable failure", 60_000);
    assert.match(job.last_error_code || job.last_error_reason || "", /UNSUPPORTED|unsupported/i);
    await page.getByRole("alert").first().waitFor();
    await page.getByRole("button", { name: "Extract details", exact: true }).waitFor();
    await page.getByLabel("Vendor reference", { exact: false }).fill(`SYN-${runId.slice(0, 8)}`);
    await page.getByLabel("Declared total", { exact: false }).fill("12.3400");
    await page.getByText(/Saved on this device/).waitFor();
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByRole("button", { name: companyName, exact: true }).waitFor();
    await poll(() => page.getByLabel("Vendor reference", { exact: false }).inputValue(),
      (value) => value === `SYN-${runId.slice(0, 8)}`, "tenant-bound vendor reference restored after reload");
    await poll(() => page.getByLabel("Declared total", { exact: false }).inputValue(),
      (value) => value === "12.3400", "tenant-bound exact amount restored after reload");
  });
  await check("PDF upload progresses through real worker with immutable source and reviewed draft bill", async () => {
    const vendorName = `Synthetic PDF supplies ${runId.slice(0, 8)}`;
    const vendor = await command("commercial.party.create", {
      display_name: vendorName, party_kind: "ORGANIZATION", notes: "Synthetic browser fixture",
      roles: ["VENDOR"], addresses: [], channels: [], tax_identities: [],
    });
    assert.equal(vendor.receipt.state, "SUCCEEDED");
    const beforeJournals = await read(`/api/v2/finance/reads/core/journals?book_id=${bookId}&limit=200`);
    await go("/app/money/documents/new", "Add a document");
    const reference = `PDF-${runId.slice(0, 8)}`;
    const invoiceDate = new Date().toISOString().slice(0, 10);
    const original = simplePdf(["Synthetic PDF supplier bill", vendorName, `Invoice: ${reference}`,
      `Invoice Date: ${invoiceDate}`, "Currency: USD", "Total: 12.3400"]);
    const filename = `synthetic-invoice-${runId.slice(0, 8)}.pdf`;
    await page.locator('input[type="file"]').setInputFiles({ name: filename, mimeType: "application/pdf", buffer: original });
    assert.equal(await page.getByLabel("Use configured AI for field suggestions").isChecked(), false);
    await page.getByRole("button", { name: "Upload and extract details", exact: true }).click();
    await page.waitForURL(/\/app\/money\/documents\/[a-f0-9-]+$/);
    const evidenceId = page.url().split("/").pop();
    const job = await poll(() => read(`/api/v2/finance/reads/evidence/extraction_status?evidence_id=${evidenceId}`),
      (value) => value?.state === "SUCCEEDED" || value?.state === "DEAD", "PDF extraction worker terminal", 60_000);
    assert.equal(job.state, "SUCCEEDED", `${job.last_error_code || ""}: ${job.last_error_reason || ""}`);
    assert.ok(job.run_id && job.evidence_version_id);
    const runs = await read(`/api/v2/finance/reads/evidence/list_extraction_runs?evidence_id=${evidenceId}`);
    const run = runs.runs.find((item) => item.run_id === job.run_id);
    assert.ok(run);
    assert.equal(run.evidence_version_id, job.evidence_version_id);
    assert.ok(JSON.stringify(run.extracted_fields).includes(reference));
    assert.ok(run.source_refs && JSON.stringify(run.source_refs).includes("page"));
    await page.getByRole("button", { name: "Extract again", exact: true }).waitFor();
    const media = (await request("/api/v1/media")).data.objects.find((item) => item.original_filename === filename);
    assert.ok(media);
    assert.equal(media.checksum_sha256, crypto.createHash("sha256").update(original).digest("hex"));
    const download = page.waitForEvent("download");
    await page.getByRole("link", { name: "Download original", exact: true }).click();
    const received = await download;
    const downloaded = fs.readFileSync(await received.path());
    assert.deepEqual(downloaded, original);
    await page.getByRole("combobox", { name: "Vendor", exact: true }).selectOption({ label: vendorName });
    await page.getByLabel("Vendor reference", { exact: true }).fill(reference);
    await page.getByLabel("Invoice date", { exact: true }).fill(invoiceDate);
    await page.getByLabel("Declared total", { exact: true }).fill("12.3400");
    const summary = page.getByRole("button", { name: "Use a single line for the declared total", exact: true });
    if (await summary.isVisible()) await summary.click();
    await shot("pdf-review-source-desktop");
    await page.getByRole("button", { name: "Confirm details", exact: true }).click();
    await page.waitForURL(/\/app\/money\/bills\/[a-f0-9-]+(?:\/duplicate)?$/);
    const afterJournals = await read(`/api/v2/finance/reads/core/journals?book_id=${bookId}&limit=200`);
    assert.equal(afterJournals.items.length, beforeJournals.items.length, "Human confirmation creates a draft, not a ledger posting");
    const reviewed = await read(`/api/v2/finance/reads/evidence/get_extraction_run?run_id=${run.run_id}`);
    assert.equal(reviewed.review_decision, "CORRECTED");
    assert.ok(JSON.stringify(reviewed.corrected_fields).includes("12.3400"));
    const registeredTitle = page.getByText("Registered", { exact: true });
    await registeredTitle.waitFor();
    const historyLayout = await registeredTitle.evaluate((title) => {
      const caption = title.nextElementSibling;
      return { title_bottom: title.getBoundingClientRect().bottom,
        caption_top: caption?.getBoundingClientRect().top, caption: caption?.textContent };
    });
    assert.ok(historyLayout.caption && historyLayout.caption_top >= historyLayout.title_bottom - 1,
      `Bill history title and timestamp must occupy separate lines: ${JSON.stringify(historyLayout)}`);
    report.pdf = { evidence_id: evidenceId, run_id: run.run_id, evidence_version_id: run.evidence_version_id,
      source_checksum_sha256: media.checksum_sha256, bill_id: page.url().split("/").pop() };
    await shot("pdf-reviewed-bill-desktop");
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
      (body) => body.messages?.some((item) => item.role === "user" && textOf(item) === message), "user message persisted", 60_000);
    const userMessage = detail.messages.find((item) => item.role === "user" && textOf(item) === message);
    assert.ok(userMessage?.run_id);
    const run = await poll(() => request(`/api/v1/copilot/runs/${userMessage.run_id}`).then((r) => r.data.run),
      (value) => ["completed", "failed", "cancelled"].includes(value.status), "run reaches terminal status", 60_000);
    assert.equal(run.status, "completed");
    const completed = (await request(`/api/v1/copilot/conversations/${conversationId}`)).data;
    assert.ok(completed.messages.some((item) => item.role === "tool"), "Real tool result must persist");
    const accountTool = completed.messages.find((item) => item.role === "tool" && item.content?.name === "list_accounts");
    const toolAccount = accountTool?.content?.result?.accounts?.find((account) => account.account_number === "1810");
    assert.ok(toolAccount, "Copilot must read the account created through the real UI");
    assert.equal(toolAccount.balance, assetBalance);
    assert.equal(accountTool.content.result.currency, "USD");
    report.copilot_tool_fact = { account_number: toolAccount.account_number, balance: toolAccount.balance, currency: "USD" };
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
  await check("Copilot offline submission keeps draft and retries without duplicate message", async () => {
    await go("/app/ask", "What can I help with?");
    await page.getByRole("combobox", { name: "AI model" }).selectOption("synthetic-e2e");
    const message = `ledger-e2e:tool Retry browser ${runId.slice(0, 8)}`;
    await page.getByRole("textbox", { name: "Message Copilot" }).fill(message);
    try {
      await context.setOffline(true);
      await page.getByRole("button", { name: "Send message", exact: true }).click();
      await page.getByText("Your message and attachments are kept here.", { exact: true }).waitFor();
      assert.equal(await page.getByRole("textbox", { name: "Message Copilot" }).inputValue(), message);
    } finally {
      await context.setOffline(false);
    }
    await page.getByRole("button", { name: "Try sending again", exact: true }).click();
    await page.waitForURL(/conversation=/);
    const id = new URL(page.url()).searchParams.get("conversation");
    const detail = await poll(() => request(`/api/v1/copilot/conversations/${id}`).then((r) => r.data),
      (body) => body.messages?.some((item) => item.role === "user" && textOf(item) === message), "retried user message persisted");
    const messages = detail.messages.filter((item) => item.role === "user" && textOf(item) === message);
    assert.equal(messages.length, 1);
    await poll(() => request(`/api/v1/copilot/runs/${messages[0].run_id}`).then((r) => r.data.run),
      (run) => run.status === "completed", "retried run completed", 60_000);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByText(message, { exact: true }).last().waitFor();
    assert.equal((await request(`/api/v1/copilot/conversations/${id}`)).data.messages
      .filter((item) => item.role === "user" && textOf(item) === message).length, 1);
  });
  await check("Copilot cancellation persists through reload", async () => {
    await go("/app/ask", "What can I help with?");
    const holdId = `browser-${runId}`;
    await page.getByRole("combobox", { name: "AI model" }).selectOption("synthetic-e2e");
    await page.getByRole("textbox", { name: "Message Copilot" }).fill(`ledger-e2e:hold:${holdId}`);
    await page.getByRole("button", { name: "Send message", exact: true }).click();
    await page.waitForURL(/conversation=/);
    const id = new URL(page.url()).searchParams.get("conversation");
    await poll(() => fetch(`${provider}/__test__/state`, { signal: AbortSignal.timeout(10_000) }).then((response) => response.json()),
      (state) => state.seen_hold.includes(holdId), "provider acknowledges held model request");
    await page.getByRole("button", { name: "Stop response", exact: true }).click();
    const detail = await poll(() => request(`/api/v1/copilot/conversations/${id}`).then((r) => r.data),
      (body) => body.messages?.some((item) => item.role === "user" && item.run_id), "cancel run message");
    const cancelledRunId = detail.messages.find((item) => item.role === "user").run_id;
    await poll(() => request(`/api/v1/copilot/runs/${cancelledRunId}`).then((r) => r.data.run),
      (run) => run.status === "cancelled", "cancelled persisted");
    await fetch(`${provider}/__test__/release/${encodeURIComponent(holdId)}`, { method: "POST", signal: AbortSignal.timeout(10_000) });
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByRole("button", { name: "Send message", exact: true }).waitFor();
    assert.equal((await request(`/api/v1/copilot/runs/${cancelledRunId}`)).data.run.status, "cancelled");
  });
  for (const viewport of [{ width: 375, height: 812 }, { width: 320, height: 812 },
    { width: 390, height: 844 }, { width: 768, height: 1024 }]) {
    await check(`compact navigation, artwork and page width ${viewport.width}px`, async () => {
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
        assert.equal(await page.getByRole("button", { name: "New account", exact: true }).first()
          .evaluate((button) => button === document.activeElement), true, "Closing the dialog returns keyboard focus to its trigger");
      }
      await go("/app/home", "Your business, in focus.");
      await assertNoPageOverflow();
      await shot(`overview-layout-${viewport.width}-light`);
      await go("/app/settings", "Workspace settings");
      await page.getByRole("tab", { name: "Dark", exact: true }).click();
      await assertNoPageOverflow();
      await shot(`settings-${viewport.width}-dark`);
      await page.getByRole("tab", { name: "Light", exact: true }).click();
    });
    await check(`exact posted amount fits and remains selectable ${viewport.width}px`, async () => {
      assert.ok(journalPosted, "A verified real journal is required before asserting displayed financial amounts");
      await go("/app/home", "Your business, in focus.");
      const amount = page.locator(".lm-balance-main .lm-balance-amount");
      await poll(() => amount.textContent(), (value) => value?.replaceAll(",", "") === assetBalance, "exact total assets renders without rounding");
      const amountBox = await amount.boundingBox();
      assert.ok(amountBox.x >= 0 && amountBox.x + amountBox.width <= viewport.width + 1, JSON.stringify(amountBox));
      const layout = await amount.evaluate((element) => {
        const parent = element.closest(".lm-balance-main");
        const bounds = parent.getBoundingClientRect();
        const style = getComputedStyle(element);
        const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
        const fragments = [];
        while (walker.nextNode()) {
          const range = document.createRange();
          range.selectNodeContents(walker.currentNode);
          for (const rect of range.getClientRects()) if (rect.width) fragments.push({ left: rect.left, right: rect.right, width: rect.width });
        }
        return { value: element.textContent, viewport: innerWidth,
          parent: { left: bounds.left, right: bounds.right, width: bounds.width, client_width: parent.clientWidth, scroll_width: parent.scrollWidth },
          font_size: style.fontSize, white_space: style.whiteSpace, overflow_wrap: style.overflowWrap, fragments };
      });
      report.amount_layouts.push(layout);
      save();
      assert.ok(layout.fragments.every((fragment) => fragment.left >= layout.parent.left - 1 && fragment.right <= layout.parent.right + 1),
        `Exact amount glyphs must fit their card: ${JSON.stringify(layout)}`);
      const inspector = page.locator(".lm-balance-main .lm-exact-inspector");
      if (await inspector.count()) {
        await inspector.locator("summary").click();
        assert.equal(await inspector.getByLabel("Unformatted exact amount").textContent(), assetBalance);
        const selected = await inspector.getByLabel("Unformatted exact amount").evaluate((output) => {
          const selection = window.getSelection();
          selection.selectAllChildren(output);
          return selection.toString();
        });
        assert.equal(selected, assetBalance);
      }
      await shot(`overview-${viewport.width}-light`);
      await assertNoPageOverflow();
    });
  }
  await check("no browser exceptions and real cross-origin API traffic", async () => {
    assert.deepEqual(report.page_errors, []);
    if (useServerRuntimeConfig) assert.ok(report.runtime_config_requests.length > 0 &&
      report.runtime_config_requests.every((request) => request.status === 200));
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
(publicOnly ? publicMain() : main()).catch((error) => {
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
