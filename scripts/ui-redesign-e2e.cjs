/* LedgerMind UI verification. Every API response is SYNTHETIC, in-memory,
 * credential-free, and intercepted in an isolated browser context. This does
 * not validate Rust, PostgreSQL, provider execution, email delivery, or native UI.
 * Run: node scripts/ui-redesign-e2e.cjs [http://127.0.0.1:4317]
 * UI_STATIC_BUILD=1 checks the production sign-in gate and injects only a synthetic
 * browser token to reach onboarding; no real auth is asserted.
 * PLAYWRIGHT_MODULE may point to an existing Playwright installation.
 */
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const origin = process.argv[2] || "http://127.0.0.1:4317";
const stamp = new Date().toISOString().replace(/[:.]/g, "-");
const out = path.resolve("out/sessions/2026-10-25/ui-redesign-" + stamp);
fs.mkdirSync(out, { recursive: true });
const now = "2026-10-25T12:00:00+00:00";
const ids = {
  tenant: "10000000-0000-4000-8000-000000000001",
  book: "20000000-0000-4000-8000-000000000001",
  entity: "30000000-0000-4000-8000-000000000001",
  media: "40000000-0000-4000-8000-000000000001",
  evidence: "50000000-0000-4000-8000-000000000001",
};
const conversation = {
  id: "60000000-0000-4000-8000-000000000001",
  owner_user_id: "synthetic-user",
  title: "Synthetic cash review",
  status: "active",
  summary: null,
  archived_at: null,
  created_at: now,
  updated_at: now,
};
const report = {
  fixture_contract: {
    local_session: "{token:string}",
    v2_reads: "{ok:true,data:...}",
    copilot_sse: "id/event/data payload only; parser wraps event",
    model_catalog: "{models,auto}",
    mutations: "explicit known fixtures only; unknown operations fail501",
  },
  mode: "SYNTHETIC browser-only API interception",
  started_at: stamp,
  origin,
  checks: [],
  screenshots: [],
  requests: [],
  page_errors: [],
  unhandled: [],
  limitations: [
    "No live Rust/PostgreSQL execution",
    "No real authentication, OTP delivery or account provisioning",
    "No live model/provider call",
    "No native Tauri/iOS/Android coverage",
  ],
};
const state = {
  signedIn: true,
  local: true,
  overviewFail: false,
  modelsFail: false,
  uploadFail: false,
  runFail: false,
  overviewDelay: 0,
  modelsDelay: 0,
  modelsHold: false,
  releaseModels: null,
  amountOverride: null,
  messages: [],
  run: null,
  prefs: {
    base_currency: "INR",
    country: "IN",
    fiscal_year_start_month: 4,
    business_type: "service",
    version: 1,
    updated_at: now,
  },
  media: [],
  evidence: [],
  accounts: [
    {
      id: "71000000-0000-4000-8000-000000000001",
      account_number: "1000",
      account_name: "Synthetic operating cash",
      account_type: "ASSET",
      is_active: true,
      balance: "84250.3750",
    },
    {
      id: "71000000-0000-4000-8000-000000000002",
      account_number: "4000",
      account_name: "Synthetic service revenue",
      account_type: "REVENUE",
      is_active: true,
      balance: "27600.0000",
    },
  ],
};
const json = (route, body, status = 200) =>
  route.fulfill({
    status,
    contentType: "application/json",
    body: JSON.stringify(body),
    headers: {
      "access-control-allow-origin": origin,
      "access-control-allow-headers": "*",
    },
  });
const ok = (data) => ({ ok: true, data });
const receipt = (result) => ({
  receipt: { result, operation: "synthetic", status: "APPLIED" },
  effects: [],
});
let browser, activePage;
const watchdog = setTimeout(() => {
  report.fatal =
    "Bounded verification exceeded 240 seconds; host resource pressure or browser stall.";
  fs.writeFileSync(
    path.join(out, "report.json"),
    JSON.stringify(report, null, 2),
  );
  console.error(report.fatal);
  process.exit(2);
}, 240000);
watchdog.unref();
async function check(name, fn) {
  try {
    await fn();
    report.checks.push({ name, status: "PASS" });
    console.log("PASS " + name);
  } catch (e) {
    report.checks.push({ name, status: "FAIL", error: e.message });
    console.log("FAIL " + name + " " + e.message);
  }
}
async function shot(page, name) {
  const file = path.join(out, name + ".png");
  await page.screenshot({ path: file, fullPage: false });
  report.screenshots.push(file);
}
async function setup(context) {
  await context.addInitScript(() => {
    if (!localStorage.getItem("ledgermind.theme")) {
      localStorage.setItem("ledgermind.theme", "light");
    }
  });
  await context.route("**/*", async (route) => {
    const req = route.request(),
      url = new URL(req.url()),
      p = url.pathname,
      m = req.method();
    if (p === "/runtime-config.json")
      return json(route, {
        apiBaseUrl: origin,
        local: state.local,
        desktop: false,
      });
    if (p === "/dev/token")
      return json(route, { token: "synthetic-browser-token" });
    if (!p.startsWith("/api/") && !p.startsWith("/auth/")) {
      if (
        url.origin === origin ||
        url.protocol === "data:" ||
        url.protocol === "blob:"
      )
        return route.continue();
      return route.abort("blockedbyclient");
    }
    report.requests.push({
      method: m,
      path: p,
      tenant: req.headers()["x-tenant-id"] || null,
    });
    if (m === "OPTIONS") return json(route, {});
    if (p === "/api/v1/local/session")
      return state.signedIn
        ? json(route, {
            token: "synthetic-browser-token",
            token_type: "Bearer",
            expires_in: 43200,
          })
        : json(
            route,
            {
              error: {
                code: "UNAUTHENTICATED",
                message: "Synthetic sign-in unavailable",
              },
            },
            401,
          );
    if (p === "/auth/tenants")
      return json(route, {
        tenant_mappings: [
          {
            tenant_id: ids.tenant,
            label: "Juniper Studio · Synthetic",
            name: "Juniper Studio · Synthetic",
            schema_name: "tenant_synthetic",
          },
          {
            tenant_id: "10000000-0000-4000-8000-000000000002",
            label: "Juniper Sandbox · Synthetic",
            schema_name: "tenant_synthetic_2",
          },
        ],
        active_tenant_context: ids.tenant,
      });
    if (p.endsWith("/reporting/overview")) {
      if (state.overviewDelay)
        await new Promise((r) => setTimeout(r, state.overviewDelay));
      return state.overviewFail
        ? json(
            route,
            {
              error: {
                code: "SYNTHETIC_UNAVAILABLE",
                message: "Synthetic accounting connection interrupted",
              },
            },
            503,
          )
        : json(
            route,
            ok({
              total_assets:
                state.amountOverride ||
                (req.headers()["x-tenant-id"] ===
                "10000000-0000-4000-8000-000000000002"
                  ? "29000.0000"
                  : "84250.3750"),
              receivables: "18500.0000",
              receivable_count: 3,
              payables: "6270.0000",
              payable_count: 2,
              net_income: "21330.0000",
              money_in: "27600.0000",
              money_out: "6270.0000",
              chart: [],
              activity: [
                {
                  id: "line-1",
                  journal_entry_id: "journal-1",
                  posted_at: now,
                  description: "Synthetic October design retainer",
                  account_name: "Synthetic operating cash",
                  debit_amount: "12500.0000",
                  credit_amount: "0.0000",
                },
              ],
            }),
          );
    }
    if (p.includes("/suggestions/pending"))
      return json(route, [
        {
          id: "suggestion-1",
          suggestion_type: "document",
          proposed_amount: "1250.0000",
          status: "PENDING",
          created_at: now,
        },
        {
          id: "suggestion-2",
          suggestion_type: "reconciliation",
          proposed_amount: "3400.0000",
          status: "PENDING",
          created_at: now,
        },
      ]);
    if (p === "/api/v1/copilot/models") {
      if (state.modelsHold)
        await new Promise((r) => {
          state.releaseModels = r;
        });
      if (state.modelsDelay)
        await new Promise((r) => setTimeout(r, state.modelsDelay));
      return state.modelsFail
        ? json(
            route,
            { error: { message: "Synthetic model connection interrupted" } },
            503,
          )
        : json(route, {
            models: [
              {
                provider_id: "synthetic",
                model_id: "synthetic-free-model",
                tools: true,
                structured_output: true,
                vision: false,
                available: true,
                auto_default: true,
              },
            ],
            auto: {
              provider_id: "synthetic",
              model_id: "synthetic-free-model",
              tools: true,
              structured_output: true,
              vision: false,
              available: true,
              auto_default: true,
            },
          });
    }
    if (p === "/api/v1/copilot/capabilities")
      return json(route, {
        domains: [
          { domain: "reporting", version: "2", tools: ["reporting.overview"] },
        ],
      });
    if (p === "/api/v1/copilot/conversations" && m === "GET")
      return json(route, {
        conversations: state.messages.length ? [conversation] : [],
        next_cursor: null,
      });
    if (p === "/api/v1/copilot/conversations" && m === "POST")
      return json(route, { conversation }, 201);
    if (p === `/api/v1/copilot/conversations/${conversation.id}`)
      return json(route, { conversation, messages: state.messages });
    if (p.endsWith("/runs") && m === "POST") {
      const body = req.postDataJSON();
      if (state.runFail)
        return json(
          route,
          {
            error: {
              message:
                "Synthetic provider route unavailable. No charge incurred.",
            },
          },
          503,
        );
      state.run = {
        id: "run-synthetic",
        conversation_id: conversation.id,
        status: "completed",
        mode: body.mode || "ask",
        provider_id: "synthetic",
        model_id: "synthetic-free-model",
        last_sequence: 4,
        steps_used: 1,
        tokens_used: 64,
        step_budget: 4,
        tool_call_budget: 4,
        token_budget: 256,
        error: null,
        proposed_by_user_id: "synthetic-user",
        started_at: now,
        updated_at: now,
        finished_at: now,
      };
      state.messages = [
        {
          id: "msg-user",
          conversation_id: conversation.id,
          run_id: state.run.id,
          role: "user",
          content: body.message,
          context_refs: [],
          attachment_ids: body.attachment_ids || [],
          model_id: state.run.model_id,
          created_at: now,
        },
        {
          id: "msg-assistant",
          conversation_id: conversation.id,
          run_id: state.run.id,
          role: "assistant",
          content:
            "Synthetic verification result: cash is 84250.3750. Three customer invoices remain open. No entries were changed.",
          context_refs: [
            {
              kind: "report",
              id: "synthetic-overview",
              label: "Synthetic overview source",
            },
          ],
          attachment_ids: [],
          model_id: state.run.model_id,
          created_at: now,
        },
      ];
      return json(route, { run: state.run }, 202);
    }
    if (p === "/api/v1/copilot/runs/run-synthetic")
      return json(route, { run: state.run });
    if (p.endsWith("/events")) {
      const events = [
        {
          sequence: 1,
          event_type: "tool.started",
          data: { name: "reporting.overview", tool_call_id: "tool-1" },
        },
        {
          sequence: 2,
          event_type: "tool.completed",
          data: {
            name: "reporting.overview",
            tool_call_id: "tool-1",
            duration_ms: 16,
          },
        },
        {
          sequence: 3,
          event_type: "message.delta",
          data: { delta: "Synthetic verification result: cash is 84250.3750." },
        },
        { sequence: 4, event_type: "run.completed", data: {} },
      ];
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: events
          .map(
            (e) =>
              `id: ${e.sequence}\nevent: ${e.event_type}\ndata: ${JSON.stringify(e.data)}\n\n`,
          )
          .join(""),
      });
    }
    if (p === "/api/v1/preferences") {
      if (m === "PUT") {
        const b = req.postDataJSON();
        state.prefs = {
          ...state.prefs,
          ...b,
          version: state.prefs.version + 1,
        };
        delete state.prefs.expected_version;
      }
      return json(route, state.prefs);
    }
    if (p === "/api/v1/local/status")
      return json(route, {
        mode: "local",
        tenant_id: ids.tenant,
        cloud: { connected: false },
        ocr: { models_bundled: false },
      });
    if (p === "/api/v1/media/extraction-capabilities")
      return json(route, {
        available: false,
        pdf_text: false,
        image_ocr: false,
        pdf_ocr: false,
        ai_suggestions: false,
        limits: {},
      });
    if (p === "/api/v1/media" && m === "POST") {
      if (state.uploadFail)
        return json(
          route,
          {
            error: {
              message: "Synthetic upload interrupted. Please try again.",
            },
          },
          503,
        );
      const obj = {
        id: ids.media,
        bucket: "synthetic",
        object_key: "synthetic-receipt.txt",
        original_filename:
          req.headers()["x-filename"] || "synthetic-receipt.txt",
        content_type: req.headers()["content-type"],
        size_bytes: req.postDataBuffer()?.length || 0,
        checksum_sha256: "a".repeat(64),
        created_at: now,
      };
      state.media.push(obj);
      return json(route, { object: obj }, 201);
    }
    if (p === "/api/v1/media")
      return json(route, {
        objects: state.media,
        next_cursor: null,
        total_count: state.media.length,
      });
    if (p === `/api/v1/media/${ids.media}/download`) {
      return route.fulfill({
        status: 200,
        contentType: "text/plain",
        headers: {
          "content-disposition": 'attachment; filename="synthetic-receipt.txt"',
        },
        body: "SYNTHETIC ONLY\nJuniper test receipt\nAmount 1250.0000 INR\n",
      });
    }
    if (p.startsWith("/api/v2/finance/outcomes/evidence.extract/")) {
      // The deliberately failed extraction did not record a command outcome.
      return json(route, { found: false });
    }
    if (p === "/api/v1/media/stats")
      return json(route, {
        total_objects: state.media.length,
        total_bytes: 64,
      });
    if (p === "/api/v2/finance/identity/provision-company")
      return json(route, {
        id: "provision-synthetic",
        state: "ACTIVE",
        result_tenant_id: ids.tenant,
        result_entity_id: ids.entity,
        result_organization_id: "org-synthetic",
      });
    if (p === "/api/v2/finance/capabilities")
      return json(route, {
        scope: {
          tenant_id: ids.tenant,
          organization_id: "org-synthetic",
          entity_id: ids.entity,
          membership_id: "member-synthetic",
          role: "OWNER",
          book_id: ids.book,
          granted_capabilities: [
            "ledger:read",
            "ledger:write",
            "media:read",
            "media:write",
          ],
        },
        operations: [],
        reads: [],
      });
    if (p.endsWith("/context/active_primary_book"))
      return json(route, ok(ids.book));
    if (p.endsWith("/context/get_entity_profile"))
      return json(
        route,
        ok({
          entity_id: ids.entity,
          display_name: "Juniper Studio · Synthetic",
          legal_name: "Juniper Studio Synthetic Ltd",
          functional_currency: "INR",
          accounting_timezone: "Etc/UTC",
          profile_kind: "SERVICE",
          profile_version: "1",
          country_pack_version: "IN-1",
          primary_book_id: ids.book,
          first_posted_at: now,
          migration_state: "ACTIVE",
          version: 1,
        }),
      );
    if (p.endsWith("/core/books"))
      return json(
        route,
        ok({
          items: [
            {
              id: ids.book,
              entity_id: ids.entity,
              code: "MAIN",
              name: "Synthetic primary book",
              kind: "PRIMARY",
              lifecycle: "OPEN",
              version: 1,
              created_at: now,
            },
          ],
          next_cursor: null,
        }),
      );
    if (p.endsWith("/core/accounts"))
      return json(route, ok({ items: state.accounts, next_cursor: null }));
    if (p.endsWith("/core/account")) return json(route, ok(state.accounts[0]));
    if (p.endsWith("/temporal/journal_lines"))
      return json(
        route,
        ok({ rows: [], page: { next_cursor: null, has_more: false } }),
      );
    if (p.endsWith("/evidence/list_objects"))
      return json(route, ok({ objects: state.evidence, next_cursor: null }));
    if (p.endsWith("/evidence/get_object"))
      return json(route, ok(state.evidence[0] || null));
    if (p.endsWith("/evidence/list_versions"))
      return json(route, ok({ versions: [], next_cursor: null }));
    if (p.endsWith("/evidence/list_extraction_runs"))
      return json(route, ok({ runs: [], next_cursor: null }));
    if (p.endsWith("/evidence/extraction_status")) return json(route, ok(null));
    if (p.startsWith("/api/v2/finance/commands/")) {
      const op = p.split("/").pop(),
        body = req.postDataJSON(),
        b = body.payload || {};
      if (op === "document.evidence.register" || op === "evidence.register") {
        state.evidence.push({
          evidence_id: ids.evidence,
          entity_id: ids.entity,
          book_id: ids.book,
          document_type: b.document_type || "RECEIPT",
          origin_channel: "UPLOAD",
          retention_class: "STANDARD",
          detail: b.detail || {},
          source_media_object_id: ids.media,
          source_bucket: "synthetic",
          source_object_key: "synthetic-receipt.txt",
          checksum_sha256: "a".repeat(64),
          legal_hold: false,
          received_at: now,
          created_at: now,
          row_version: 1,
        });
        return json(route, receipt({ evidence_id: ids.evidence }));
      }
      if (op === "evidence.extract")
        return json(
          route,
          {
            error: {
              code: "OCR_MODELS_UNAVAILABLE",
              message:
                "Synthetic OCR unavailable; original file remains saved.",
            },
          },
          503,
        );
      if (op === "core.accounts.upsert") {
        state.accounts.push({ id: "account-new", ...b, balance: "0.0000" });
        return json(route, receipt({ account_id: "account-new" }));
      }
      report.unhandled.push({ method: m, path: p });
      return json(
        route,
        {
          error: {
            code: "SYNTHETIC_OPERATION_UNIMPLEMENTED",
            reason: "This mutation has no explicit synthetic fixture.",
          },
        },
        501,
      );
    }
    if (p.includes("/reads/"))
      return json(
        route,
        ok({
          items: [],
          rows: [],
          bills: [],
          open_items: [],
          objects: [],
          next_cursor: null,
        }),
      );
    report.unhandled.push({ method: m, path: p });
    return json(
      route,
      { error: { message: "Unimplemented synthetic route " + p } },
      501,
    );
  });
}
async function verifyModalJourneys(page) {
  await page.goto(origin + "/app/tools/accounting");
  const trigger = page.getByRole("button", { name: "New account", exact: true }).first();
  await trigger.waitFor();
  await recordLightCss(page, "light_accounting");
  await page.evaluate(() => document.activeElement instanceof HTMLElement && document.activeElement.blur());
  report.pointer_initial_focus = await trigger.evaluate((element) => document.activeElement === element);
  await trigger.click();
  await page.getByRole("dialog").waitFor();
  await page.keyboard.press("Escape");
  await page.waitForTimeout(250);
  report.pointer_return_focus = await page.evaluate(() => ({ tag: document.activeElement?.tagName, label: document.activeElement?.getAttribute("aria-label"), text: document.activeElement?.textContent?.trim().slice(0, 120) }));
  assert(await trigger.evaluate((element) => document.activeElement === element), "Pointer-opened modal must return focus to its explicit trigger");
  await trigger.focus();
  report.modal_initial_focus = await trigger.evaluate((element) => document.activeElement === element);
  await trigger.press("Enter");
  const dialog = page.getByRole("dialog");
  await dialog.waitFor();
  await dialog.getByRole("button", { name: "Close", exact: true }).focus();
  await page.keyboard.press("Shift+Tab");
  assert(await dialog.getByRole("button", { name: "Create account", exact: true }).evaluate((element) => document.activeElement === element), "Shift+Tab must wrap to last dialog control");
  await page.keyboard.press("Tab");
  assert(await dialog.getByRole("button", { name: "Close", exact: true }).evaluate((element) => document.activeElement === element), "Tab must wrap to first dialog control");
  await shot(page, "02b-modal-keyboard");
  await page.keyboard.press("Escape");
  assert.equal(await page.getByRole("dialog").count(), 0);
  await page.waitForTimeout(250);
  report.modal_focus = await page.evaluate(() => ({ tag: document.activeElement?.tagName, label: document.activeElement?.getAttribute("aria-label"), text: document.activeElement?.textContent?.trim().slice(0, 120) }));
  assert(await trigger.evaluate((element) => document.activeElement === element), "Keyboard-opened modal must restore trigger focus");
}

async function verifyMobileAccounting(page) {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(origin + "/app/tools/accounting");
  await page.getByText("Synthetic operating cash", { exact: true }).waitFor();
  assert(await page.getByText("84250.3750", { exact: true }).isVisible());
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert(await page.locator(".lm-wb-table").evaluateAll((tables) => tables.length > 0 && tables.every((table) => table.scrollWidth <= table.clientWidth + 1)), "Mobile accounting records must fit their surface");
  const heading = await page.getByRole("heading", { name: "Accounting", exact: true }).boundingBox();
  assert(heading && heading.width > 60 && heading.x >= 0 && heading.x + heading.width <= 391, "Mobile accounting heading must retain usable width");
  assert(await page.locator(".fu-pageheader-actions button, .fu-pageheader-actions a").evaluateAll((actions) => actions.length >= 3 && actions.every((action) => { const rect = action.getBoundingClientRect(); return rect.width > 0 && rect.left >= 0 && rect.right <= innerWidth + 1; })), "Every mobile accounting page action must fit the viewport");
  const title = await page.getByText("Accounts", { exact: true }).boundingBox();
  const search = await page.getByPlaceholder("Search accounts…").boundingBox();
  assert(title && search && (title.x + title.width <= search.x + 1 || title.y + title.height <= search.y + 1 || search.y + search.height <= title.y + 1), "Mobile accounting title and search must not overlap");
  await shot(page, "07b-mobile-accounting");
}

async function verifyEmptyMobileCopilot(page) {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(origin + "/app/ask");
  await page.getByRole("textbox", { name: /message|question|ask/i }).waitFor();
  await page.waitForTimeout(250);
  const heading = await page.getByRole("heading", { name: "What can I help with?", exact: true }).boundingBox();
  const context = await page.locator(".lm-contextbar").boundingBox();
  assert(heading && context && heading.y >= context.y + context.height - 1, "Empty mobile Copilot heading must start below its context bar");
  assert(await page.getByRole("textbox", { name: /message|question|ask/i }).isVisible());
  await shot(page, "08-mobile-copilot");
  await page.getByRole("textbox", { name: /message|question|ask/i }).fill("Review synthetic cash and show the source.");
  await page.keyboard.press("Control+Enter");
  await page.getByText(/Synthetic verification result/).first().waitFor();
  await page.getByText("Synthetic overview source", { exact: true }).waitFor();
  await page.getByText("Financial overview", { exact: true }).waitFor();
  await shot(page, "05b-mobile-copilot-result");
  const toolDetails = page.getByText("View tool details", { exact: true });
  await toolDetails.click();
  await page.getByText(/reporting\.overview/).first().waitFor();
  await shot(page, "05c-mobile-tool-details");
  await toolDetails.click();
  await page.setViewportSize({ width: 1440, height: 1000 });
  await shot(page, "05-copilot-result");
  await page.setViewportSize({ width: 390, height: 844 });
}

async function recordLightCss(page, key) {
  report.computed_css ??= {};
  report.computed_css[key] = await page.evaluate(() => {
    const result = {};
    for (const selector of [".lm-page-date", ".fu-field", ".lm-navlink"]) {
      const element = document.querySelector(selector);
      if (!element) continue;
      const style = getComputedStyle(element);
      let surface = element;
      while (surface && ["rgba(0, 0, 0, 0)", "transparent"].includes(getComputedStyle(surface).backgroundColor)) surface = surface.parentElement;
      result[selector] = { color: style.color, background: style.backgroundColor, opaqueAncestorBackground: surface ? getComputedStyle(surface).backgroundColor : null, border: style.borderTopColor, fontSize: style.fontSize, fontWeight: style.fontWeight };
    }
    return result;
  });
}

async function verifyGiantExactAmount(page) {
  const raw = "999999999999999999999999.9999";
  state.amountOverride = raw;
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(origin + "/app/home");
    const amount = page.locator(`[data-exact-amount="${raw}"]`);
    await amount.waitFor();
    const displayed = await amount.textContent();
    assert(displayed.includes(","), "Giant exact amount needs presentation grouping");
    assert.equal(displayed.replaceAll(",", ""), raw, "Grouping must preserve every wire digit and four decimals");
    await page.getByText("Exact amount in INR", { exact: true }).click();
    const output = page.getByLabel("Unformatted exact amount");
    await output.waitFor({ state: "visible" });
    assert.equal(await output.textContent(), raw);
    await output.focus();
    assert(await output.evaluate((element) => document.activeElement === element && getComputedStyle(element).userSelect !== "none"), "Raw exact value must be focusable and selectable without clipboard side effects");
    assert(await page.locator("[data-exact-amount], .lm-exact-inspector output").evaluateAll((elements) => elements.every((element) => {
      const host = element.closest(".lm-balance-main") || element.parentElement;
      const bounds = host.getBoundingClientRect();
      const range = document.createRange();range.selectNodeContents(element);
      return element.scrollWidth <= element.clientWidth + 1 && Array.from(range.getClientRects()).every((rect) => rect.left >= bounds.left - 1 && rect.right <= bounds.right + 1);
    })), "Grouped and raw exact values must fit their metric surface");
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await recordLightCss(page, "light_home");
    await shot(page, "08b-mobile-money-precision");
  } finally { state.amountOverride = null; }
}

async function verifyMobilePaymentAction(page) {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(origin + "/app/money");
  const action = page.getByRole("button", { name: "Prepare a payment", exact: true });
  await action.waitFor();
  await action.scrollIntoViewIfNeeded();
  const bounds = await action.boundingBox();
  const nav = await page.locator(".lm-mobile-nav").boundingBox();
  assert(bounds && nav && bounds.height >= 40 && bounds.y + bounds.height <= nav.y + 1, "Payment action must remain above fixed navigation with a usable touch target");
  await shot(page, "07c-mobile-payment-action");
  await action.click();
  await page.waitForURL("**/app/tools/payments");
  await page.goto(origin + "/app/money");
}

(async () => {
  try {
    console.log("Starting isolated Chrome");
    browser = await chromium.launch({
      channel: "chrome",
      headless: true,
      args: ["--no-proxy-server"],
    });
    console.log("Chrome ready");
    const context = await browser.newContext({
      viewport: { width: 1440, height: 1000 },
      reducedMotion: "reduce",
    });
    context.setDefaultTimeout(7000);
    await setup(context);
    const page = await context.newPage();
    activePage = page;
    page.setDefaultNavigationTimeout(45000);
    page.on("pageerror", (e) => report.page_errors.push(e.message));
    page.on("requestfailed", (r) => {
      if (new URL(r.url()).origin === origin)
        console.log("ASSET FAILED " + r.url() + " " + r.failure()?.errorText);
    });
    page.on("console", (m) => {
      if (m.type() === "error") console.log("BROWSER " + m.text());
    });
    await page.goto(origin + "/app/home", { waitUntil: "domcontentloaded" });
    await page.getByRole("main").waitFor({ timeout: 45000 });
    await page.waitForTimeout(1200);
    if (
      (await page.evaluate(() =>
        localStorage.getItem("ledgermind.access_token"),
      )) !== "synthetic-browser-token"
    )
      throw new Error(
        "Synthetic session fixture did not establish a browser token; application checks aborted.",
      );
    if (process.env.UI_TOOL_LEGIBILITY_ONLY === "1") {
      report.mode = "SYNTHETIC targeted tool and source disclosure verification";
      await check("Mobile welcome, result, source and tool disclosure stay legible", async () => verifyEmptyMobileCopilot(page));
      await check("Tool/source flow avoids uncaught browser exceptions", async () => assert.deepEqual(report.page_errors, []));
      return;
    }
    if (process.env.UI_REFINEMENTS_ONLY === "1") {
      report.mode = "SYNTHETIC targeted browser refinements; stable full-flow evidence is in prior report";
      await check("Pointer and keyboard modal journeys return focus and trap Tab", async () => verifyModalJourneys(page));
      await check("Mobile accounting heading, actions, records and filter fit", async () => verifyMobileAccounting(page));
      await check("Empty mobile Copilot welcome starts below context bar", async () => verifyEmptyMobileCopilot(page));
      await check("Giant amounts keep grouped digits, currency and selectable raw value", async () => verifyGiantExactAmount(page));
      await check("Mobile payment action stays above navigation and opens preparation", async () => verifyMobilePaymentAction(page));
      await check("Targeted routes avoid uncaught browser exceptions", async () => assert.deepEqual(report.page_errors, []));
      return;
    }
    await check(
      "Home displays exact synthetic amounts and task decisions",
      async () => {
        assert((await page.locator("body").innerText()).includes("84250.3750"));
        assert(
          (await page.locator("body").innerText()).includes("12,500.0000"),
          "Recent activity must retain the exact grouped rollup amount",
        );
        assert(
          (await page.locator("body").innerText()).includes("Juniper Studio"),
        );
      },
    );
    await shot(page, "01-home-desktop");
    await check(
      "Accounting connection failure has a working retry",
      async () => {
        state.overviewFail = true;
        await page.reload();
        await page.getByRole("alert").waitFor();
        await shot(page, "01b-overview-recovery");
        state.overviewFail = false;
        await page
          .getByRole("button", { name: "Try again", exact: true })
          .click();
        await page.getByText("84250.3750", { exact: true }).first().waitFor();
      },
    );
    await check(
      "Global search keyboard opens, filters, Escape returns focus",
      async () => {
        await page.keyboard.press("Control+k");
        await page.getByRole("dialog").waitFor();
        await page
          .getByRole("searchbox", { name: "Search pages and chats" })
          .fill("Accounting");
        assert(
          await page
            .getByRole("button", { name: "Accounting", exact: true })
            .isVisible(),
        );
        await page.keyboard.press("Escape");
        assert.equal(await page.getByRole("dialog").count(), 0);
      },
    );
    await check(
      "Accounting list renders and filters exact balances",
      async () => {
        await page.goto(origin + "/app/tools/accounting");
        await page
          .getByText("Synthetic operating cash", { exact: true })
          .waitFor();
        await page.getByPlaceholder("Search accounts…").fill("4000");
        assert.equal(
          await page
            .getByText("Synthetic operating cash", { exact: true })
            .count(),
          0,
        );
        assert(
          await page
            .getByText("Synthetic service revenue", { exact: true })
            .isVisible(),
        );
        await page.getByPlaceholder("Search accounts…").fill("");
      },
    );
    await shot(page, "02-accounting-desktop");
    await check("Account modal traps Tab, closes on Escape and restores trigger", async () => verifyModalJourneys(page));
    await check(
      "Evidence empty state offers a real document upload path",
      async () => {
        await page.goto(origin + "/app/money/evidence");
        await page.getByText("No evidence yet", { exact: true }).waitFor();
        await page
          .getByRole("button", { name: "Add a document", exact: true })
          .first()
          .click();
        await page
          .getByRole("heading", { name: "Add a document", exact: true })
          .waitFor();
      },
    );
    await shot(page, "03-document-upload");
    await check(
      "Upload failure preserves selected file; retry registers evidence",
      async () => {
        await page.locator("input[type=file]").setInputFiles({
          name: "synthetic-receipt.txt",
          mimeType: "text/plain",
          buffer: Buffer.from(
            "SYNTHETIC ONLY\nJuniper test receipt\nAmount 1250.0000 INR\n",
          ),
        });
        state.uploadFail = true;
        await page
          .getByRole("button", {
            name: "Upload and extract details",
            exact: true,
          })
          .click();
        await page.getByRole("alert").waitFor();
        assert(
          (await page.locator("body").innerText()).includes(
            "synthetic-receipt.txt",
          ),
        );
        state.uploadFail = false;
        await page
          .getByRole("button", {
            name: "Upload and extract details",
            exact: true,
          })
          .click();
        await page.waitForTimeout(800);
        assert.equal(state.media.length, 1);
        assert.equal(state.evidence.length, 1);
        assert.equal(state.media[0].size_bytes, 57);
      },
    );
    await shot(page, "04-upload-recovery");
    await check(
      "Pending model catalog keeps draft editable and blocks sending",
      async () => {
        state.modelsHold = true;
        try {
          await page.goto(origin + "/app/ask");
          const box = page.getByRole("textbox", {
            name: /message|question|ask/i,
          });
          await box.waitFor();
          await box.fill("Synthetic draft while checking models");
          assert(await box.isEnabled());
          assert(
            await page
              .getByRole("button", { name: "Send message", exact: true })
              .isDisabled(),
          );
        } finally {
          state.modelsHold = false;
          state.releaseModels?.();
          state.releaseModels = null;
        }
        await page.waitForFunction(
          () => !document.querySelector('[aria-label="Send message"]').disabled,
        );
      },
    );
    await check(
      "Copilot prompt, keyboard send, result and source render",
      async () => {
        await page.goto(origin + "/app/ask");
        await page
          .getByRole("textbox", { name: /message|question|ask/i })
          .waitFor();
        await shot(page, "04b-copilot-empty");
        await page
          .getByRole("textbox", { name: /message|question|ask/i })
          .fill("Review synthetic cash position.");
        await page.keyboard.press("Control+Enter");
        await page
          .getByText(/Synthetic verification result/)
          .first()
          .waitFor({ timeout: 7000 });
        assert(state.messages[0].content.includes("synthetic cash"));
        assert(
          (await page.locator("body").innerText()).includes(
            "Synthetic overview source",
          ),
        );
      },
    );
    await shot(page, "05-copilot-result");
    await check(
      "Model connection failure preserves draft and reconnects",
      async () => {
        state.modelsFail = true;
        await page.goto(origin + "/app/ask");
        await page
          .getByRole("button", { name: "Retry connection", exact: true })
          .waitFor();
        assert(
          await page
            .getByRole("textbox", { name: /message|question|ask/i })
            .isEnabled(),
        );
        await page
          .getByRole("textbox", { name: /message|question|ask/i })
          .fill("Keep this synthetic draft");
        assert(
          await page
            .getByRole("button", { name: "Send message", exact: true })
            .isDisabled(),
        );
        state.modelsFail = false;
        await page
          .getByRole("button", { name: "Retry connection", exact: true })
          .click();
        await page
          .getByRole("textbox", { name: /message|question|ask/i })
          .waitFor({ state: "visible" });
        await page.waitForTimeout(250);
        assert(
          await page
            .getByRole("textbox", { name: /message|question|ask/i })
            .isEnabled(),
        );
        assert.equal(
          await page
            .getByRole("textbox", { name: /message|question|ask/i })
            .inputValue(),
          "Keep this synthetic draft",
        );
      },
    );
    await check(
      "Copilot failed submission retains draft and permits retry",
      async () => {
        await page.goto(origin + "/app/ask");
        state.runFail = true;
        const box = page.getByRole("textbox", {
          name: /message|question|ask/i,
        });
        await box.fill("Synthetic failure retry question");
        await page.keyboard.press("Control+Enter");
        await page.getByRole("alert").waitFor();
        assert.equal(
          await box.inputValue(),
          "Synthetic failure retry question",
        );
        state.runFail = false;
        await page
          .getByRole("button", { name: "Try sending again", exact: true })
          .click();
        await page
          .getByText(/Synthetic verification result/)
          .first()
          .waitFor();
      },
    );
    await check(
      "Settings preferences save and theme changes render",
      async () => {
        await page.goto(origin + "/app/settings");
        await page.getByRole("combobox", { name: "Base currency" }).waitFor();
        await page
          .getByRole("combobox", { name: "Base currency" })
          .selectOption("EUR");
        await page
          .getByRole("button", { name: "Save preferences", exact: true })
          .click();
        await page.waitForTimeout(300);
        assert.equal(state.prefs.base_currency, "EUR");
        await page.getByRole("tab", { name: "Dark", exact: true }).click();
        assert.equal(
          await page.locator("html").getAttribute("data-theme"),
          "dark",
        );
        await page.reload();
        await page.getByRole("tab", { name: "Dark", exact: true }).waitFor();
        assert.equal(await page.locator("html").getAttribute("data-theme"), "dark",
          "Dark appearance must survive navigation and reload");
        await shot(page, "06-settings-dark");
        await page.getByRole("tab", { name: "Light", exact: true }).click();
        assert.equal(await page.locator("html").getAttribute("data-theme"), "light");
        await shot(page, "06b-settings-light");
      },
    );
    await check(
      "Mobile routes fit viewport and navigation operates",
      async () => {
        await page.setViewportSize({ width: 390, height: 844 });
        await page.goto(origin + "/app/home");
        await page.waitForTimeout(500);
        assert(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= innerWidth,
          ),
        );
        await page
          .getByRole("button", { name: "Open sidebar", exact: true })
          .click();
        await page.getByRole("dialog").waitFor();
        await page.getByRole("dialog")
          .getByRole("link", { name: "Money", exact: true })
          .click();
        await page.waitForTimeout(500);
        assert(page.url().includes("/app/money"));
        assert(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= innerWidth,
          ),
        );
        await verifyMobileAccounting(page);
        await verifyEmptyMobileCopilot(page);
        await page.goto(origin + "/app/money");
        await page.waitForTimeout(300);
      },
    );
    await shot(page, "07-mobile-money");

    await check("Mobile exact maximum-precision money fits without clipping", async () => {
      await verifyGiantExactAmount(page);
      await page.goto(origin + "/app/ask");
      await page.getByRole("textbox", { name: /message|question|ask/i }).waitFor();
    });
    await check(
      "Mobile composer supports multiline and keyboard focus",
      async () => {
        const box = page.getByRole("textbox", {
          name: /message|question|ask/i,
        });
        await box.fill("First line");
        await box.press("Shift+Enter");
        await box.press("KeyA");
        assert((await box.inputValue()).includes("\n"));
        await box.focus();
        assert(await box.evaluate((el) => document.activeElement === el));
      },
    );
    await check(
      "Task, money and tool hubs navigate without blank content",
      async () => {
        for (const route of [
          "/app/tasks",
          "/app/money",
          "/app/tools",
          "/app/money/bank",
          "/app/ask/settings",
        ]) {
          await page.goto(origin + route);
          await page.waitForTimeout(400);
          assert(
            (await page.locator("main").innerText()).trim().length > 20,
            route + " had no meaningful content",
          );
          if (route === "/app/money") {
            assert(
              (await page.locator("main").innerText()).includes("12,500.0000"),
              "Money activity must retain the exact grouped rollup amount",
            );
          }
          assert(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= innerWidth,
            ),
            route + " overflowed horizontally",
          );
        }
      },
    );
    await check(
      "Workspace switching uses the new tenant and drops prior chat state",
      async () => {
        await page.setViewportSize({ width: 1440, height: 1000 });
        await page.goto(origin + "/app/home");
        await page
          .getByRole("button", { name: "Switch workspace", exact: true })
          .click();
        await page
          .getByRole("dialog", { name: "Switch workspace", exact: true })
          .getByRole("button", { name: /Juniper Sandbox/ })
          .click();
        await page.goto(origin + "/app/home");
        await page.getByText("29000.0000", { exact: true }).first().waitFor();
        assert(
          report.requests.some(
            (r) =>
              r.path.includes("/reporting/overview") &&
              r.tenant === "10000000-0000-4000-8000-000000000002",
          ),
        );
      },
    );
    await check(
      "All mounted routes avoid uncaught browser exceptions",
      async () => assert.deepEqual(report.page_errors, []),
    );
    await context.close();
    state.local = false;
    state.signedIn = false;
    const authContext = await browser.newContext({
      viewport: { width: 1280, height: 900 },
      reducedMotion: "reduce",
    });
    authContext.setDefaultTimeout(7000);
    await setup(authContext);
    const authPage = await authContext.newPage();
    authPage.setDefaultNavigationTimeout(30000);
    if (process.env.UI_STATIC_BUILD === "1") {
      await check(
        "Production signed-out gate explicitly reports unconfigured sign-in",
        async () => {
          await authPage.goto(origin + "/app/sign-in");
          await authPage
            .getByText("Sign-in is unavailable", { exact: true })
            .waitFor();
          assert.equal(
            await authPage.getByRole("textbox", { name: "Work email" }).count(),
            0,
          );
        },
      );
      await check(
        "Synthetic session can reach production onboarding form",
        async () => {
          await authPage.evaluate(() =>
            localStorage.setItem(
              "ledgermind.access_token",
              "synthetic-browser-token",
            ),
          );
          await authPage.goto(origin + "/app/onboarding");
          await authPage
            .getByRole("textbox", { name: "Business name" })
            .waitFor();
        },
      );
    } else {
      await check(
        "Development auth preview is labelled and code flow reaches onboarding",
        async () => {
          await authPage.goto(origin + "/app/sign-in");
          await authPage.evaluate(() =>
            sessionStorage.setItem(
              "ledgermind.after_sign_in",
              "/app/onboarding",
            ),
          );
          await authPage.getByRole("textbox", { name: "Work email" }).waitFor();
          assert(
            (await authPage.locator("body").innerText()).includes(
              "No email is sent",
            ),
          );
          await authPage
            .getByRole("textbox", { name: "Work email" })
            .fill("synthetic-tester@example.invalid");
          await authPage
            .getByRole("button", {
              name: "Continue to development preview",
              exact: true,
            })
            .click();
          await authPage
            .getByRole("textbox", { name: "Development code" })
            .fill("123456");
          await authPage
            .getByRole("button", {
              name: /Open development workspace|Verify|Continue/i,
            })
            .first()
            .click();
          await authPage
            .getByRole("textbox", { name: "Business name" })
            .waitFor();
        },
      );
    }
    await shot(authPage, "09-onboarding");
    await check(
      "Onboarding validates and creates synthetic workspace",
      async () => {
        assert(
          await authPage
            .getByRole("button", { name: "Create workspace", exact: true })
            .isDisabled(),
        );
        await authPage
          .getByRole("textbox", { name: "Business name" })
          .fill("Juniper Synthetic Workspace");
        await authPage
          .getByRole("combobox", { name: "Base currency" })
          .selectOption("INR");
        await authPage
          .getByRole("button", { name: "Create workspace", exact: true })
          .click();
        await authPage.waitForURL("**/app/welcome");
      },
    );
    await shot(authPage, "10-welcome");
    await authContext.close();
  } catch (e) {
    report.fatal = e.stack;
    console.error(e.stack);
    if (activePage && !activePage.isClosed())
      await shot(activePage, "failure-visible").catch(() => {});
  } finally {
    report.finished_at = new Date().toISOString();
    fs.writeFileSync(
      path.join(out, "report.json"),
      JSON.stringify(report, null, 2),
    );
    if (browser) await browser.close();
    clearTimeout(watchdog);
    console.log("EVIDENCE " + out);
    if (report.fatal || report.checks.some((c) => c.status === "FAIL"))
      process.exitCode = 1;
  }
})();
