import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { ApiError } from "./errors";
import {
  CHART_ACCOUNT_TYPES,
  OPTIONAL_SETUP_STEPS,
  canImportChart,
  chartTypeLabel,
  commandResult,
  onboardingApi,
  openingTotals,
  type ChartImportPreview,
  type ChartPlanRow,
  type FirmTemplate,
  type OpeningBatch,
  type SetupChecklist,
  type StarterChartApplied,
} from "./onboarding";

interface Sent {
  method: string;
  path: string;
  search: string;
  body: unknown;
}

let sent: Sent[];
let answers: Response[];

function reply(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json" },
  });
}

/** A read as the server sends it: `{ok, data}`. */
const read = (data: unknown): Response => reply({ ok: true, data });

/** A command's answer: its receipt, with `result` as the handler returned it. */
const receipt = (operation: string, result: unknown): Response =>
  reply({
    receipt: { operation, state: "SUCCEEDED", result },
    effects: [],
  });

beforeEach(() => {
  sent = [];
  answers = [];
  configureClientEnvironment({
    apiBaseUrl: "https://ledger.example",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-open",
    fetchImpl: vi.fn(
      async (input: RequestInfo | URL, init: RequestInit = {}) => {
        const url = new URL(String(input));
        sent.push({
          method: init.method ?? "GET",
          path: url.pathname,
          search: url.search,
          body: typeof init.body === "string" ? JSON.parse(init.body) : null,
        });
        return answers.shift() ?? reply({});
      },
    ) as typeof fetch,
  });
});
afterEach(resetClientEnvironment);

const ROW: ChartPlanRow = {
  row: 2,
  code: "1010",
  name: "Petty cash",
  type: "ASSET",
  parent: "1000",
  parent_given: true,
  action: "create",
  changes: [],
  messages: [],
};

const COUNTS = { create: 1, update: 0, unchanged: 0, keep: 0, invalid: 0 };

describe("chart words", () => {
  it("reads the stored types as a person does", () => {
    expect(CHART_ACCOUNT_TYPES.map(chartTypeLabel)).toEqual([
      "Asset",
      "Liability",
      "Equity",
      "Income",
      "Expense",
    ]);
    expect(chartTypeLabel("Bogus")).toBe("Bogus");
  });
});

describe("starter chart", () => {
  it("previews with the country and mode in the query", async () => {
    const preview = {
      chart: "in",
      country: "IN",
      replace_unused: true,
      rows: [ROW],
      counts: COUNTS,
    };
    answers = [read(preview), read({ ...preview, chart: "generic" })];
    expect(
      await onboardingApi.starterChart({ country: "IN", replace_unused: true }),
    ).toEqual(preview);
    await onboardingApi.starterChart();
    expect(sent[0]).toEqual({
      method: "GET",
      path: "/api/v2/finance/reads/setup/starter_chart",
      search: "?country=IN&replace_unused=true",
      body: null,
    });
    expect(sent[1]?.search).toBe("");
  });

  it("applies as a command with the caller's key", async () => {
    const applied: StarterChartApplied = {
      chart: "in",
      country: "IN",
      created: ["1010"],
      updated: [],
      unchanged: 9,
      kept: 1,
      account_ids: ["a1"],
      kept_rows: [],
    };
    answers = [receipt("setup.chart.apply_starter", applied)];
    const execution = await onboardingApi.applyStarterChart(
      { country: "IN" },
      "key-1",
    );
    expect(commandResult<StarterChartApplied>(execution)).toEqual(applied);
    expect(sent[0]).toEqual({
      method: "POST",
      path: "/api/v2/finance/commands/setup.chart.apply_starter",
      search: "",
      body: { idempotency_key: "key-1", payload: { country: "IN" } },
    });
  });
});

describe("chart import", () => {
  const preview: ChartImportPreview = {
    file_problems: [],
    ignored_columns: ["Notes"],
    rows: [ROW],
    counts: COUNTS,
    can_apply: true,
    has_changes: true,
    digest: "d".repeat(64),
  };

  it("previews the file in a POST body and imports it with the digest", async () => {
    answers = [read(preview), receipt("core.accounts.import_csv", {})];
    const csv = "Code,Name,Type,Parent\n1010,Petty cash,Asset,1000\n";
    expect(await onboardingApi.previewChartImport(csv)).toEqual(preview);
    await onboardingApi.importChart(
      { csv, preview_digest: preview.digest ?? "" },
      "key-2",
    );
    expect(sent).toEqual([
      {
        method: "POST",
        path: "/api/v2/finance/reads/accounts/preview_import",
        search: "",
        body: { csv },
      },
      {
        method: "POST",
        path: "/api/v2/finance/commands/core.accounts.import_csv",
        search: "",
        body: {
          idempotency_key: "key-2",
          payload: { csv, preview_digest: preview.digest },
        },
      },
    ]);
  });

  it("says when a previewed file can be imported", () => {
    expect(canImportChart(preview)).toBe(true);
    expect(canImportChart({ ...preview, has_changes: false })).toBe(false);
    expect(canImportChart({ ...preview, can_apply: false })).toBe(false);
    expect(
      canImportChart({
        ...preview,
        file_problems: ["The file needs a column named Type."],
        rows: [],
        can_apply: false,
        digest: null,
      }),
    ).toBe(false);
  });

  it("surfaces a refused import as an error", async () => {
    answers = [
      reply(
        {
          error: {
            code: "FORBIDDEN",
            reason: "preview_out_of_date",
            next_action: "",
          },
        },
        403,
      ),
    ];
    await expect(
      onboardingApi.importChart({ csv: "x", preview_digest: "d" }, "key-3"),
    ).rejects.toBeInstanceOf(ApiError);
  });
});

describe("opening balances", () => {
  const batch: OpeningBatch = {
    as_of_date: "2026-04-01",
    lines: [
      { account_number: "1100", debit: "700.0000" },
      { account_number: "1200", debit: "500.5000" },
      { account_number: "2000", credit: "300.0000" },
      { account_number: "3000", credit: "900.2500" },
    ],
    receivables: [
      {
        party_id: "p1",
        reference: "INV-7",
        document_date: "2026-03-01",
        due_date: "2026-03-31",
        amount: "450.0000",
      },
      {
        party_id: "p2",
        reference: "INV-9",
        document_date: "2026-03-10",
        due_date: "2026-04-09",
        amount: "250.0000",
      },
    ],
  };

  it("adds a batch up exactly, without floats", () => {
    expect(openingTotals(batch)).toEqual({
      debit: "1200.5000",
      credit: "1200.2500",
      difference: "0.2500",
      receivables: "700.0000",
      payables: "0.0000",
    });
    // 0.1 + 0.2 is exactly 0.3 here, and a blank amount is nothing.
    expect(
      openingTotals({
        as_of_date: "2026-04-01",
        lines: [
          { account_number: "1", debit: "0.1" },
          { account_number: "2", debit: "0.2" },
          { account_number: "3", credit: "" },
          { account_number: "4", credit: "1" },
        ],
      }),
    ).toMatchObject({
      debit: "0.3000",
      credit: "1.0000",
      difference: "-0.7000",
    });
  });

  it("previews, reads, posts and reverses", async () => {
    answers = [
      read({
        can_post: false,
        problems: ["The trial balance is out by 0.2500"],
      }),
      read({ posted: null, batches: [] }),
      receipt("setup.opening.post", { batch_id: "b1", status: "POSTED" }),
      receipt("setup.opening.reverse", { batch_id: "b1", status: "REVERSED" }),
    ];
    const preview = await onboardingApi.previewOpening(batch);
    expect(preview.can_post).toBe(false);
    expect((await onboardingApi.opening()).posted).toBeNull();
    const posted = await onboardingApi.postOpening(batch, "key-4");
    expect(commandResult<{ batch_id: string }>(posted).batch_id).toBe("b1");
    await onboardingApi.reverseOpening(
      { batch_id: "b1", reason: "Wrong year" },
      "key-5",
    );
    expect(sent.map((s) => [s.method, s.path])).toEqual([
      ["POST", "/api/v2/finance/reads/setup/preview_opening"],
      ["GET", "/api/v2/finance/reads/setup/opening"],
      ["POST", "/api/v2/finance/commands/setup.opening.post"],
      ["POST", "/api/v2/finance/commands/setup.opening.reverse"],
    ]);
    expect(sent[0]?.body).toEqual(batch);
    expect(sent[2]?.body).toEqual({ idempotency_key: "key-4", payload: batch });
    expect(sent[3]?.body).toEqual({
      idempotency_key: "key-5",
      payload: { batch_id: "b1", reason: "Wrong year" },
    });
  });
});

describe("setup checklist", () => {
  it("reads the checklist and sends the whole choice", async () => {
    const checklist: SetupChecklist = {
      items: [
        {
          key: "bank_account",
          title: "Add a bank account",
          state: "open",
          reason: null,
          detail: "Add the account money moves through.",
          open: { href_kind: "banking.accounts", id: null },
        },
      ],
      open_count: 1,
      complete: false,
      needs_you: [],
    };
    answers = [read(checklist), receipt("setup.checklist.choose", {})];
    expect(await onboardingApi.checklist()).toEqual(checklist);
    await onboardingApi.chooseSetupSteps(["bank_account"], "key-6");
    expect(sent[0]?.path).toBe("/api/v2/finance/reads/setup/checklist");
    expect(sent[1]).toEqual({
      method: "POST",
      path: "/api/v2/finance/commands/setup.checklist.choose",
      search: "",
      body: {
        idempotency_key: "key-6",
        payload: { not_needed: ["bank_account"] },
      },
    });
    expect(OPTIONAL_SETUP_STEPS).toEqual([
      "tax_registration",
      "opening_balances",
      "bank_account",
    ]);
  });
});

describe("firm templates", () => {
  const template: FirmTemplate = {
    id: "t1",
    name: "Trading company",
    description: "",
    status: "ACTIVE",
    version: 1,
    accounts: [{ code: "1000", name: "Cash", type: "ASSET", parent: null }],
    not_needed: ["bank_account"],
    created_at: "2026-12-25T06:00:00+00:00",
    updated_at: "2026-12-25T06:00:00+00:00",
  };
  const input = {
    name: template.name,
    accounts: template.accounts,
    not_needed: template.not_needed,
  };

  it("lists, reads, saves, replaces and archives under the firm", async () => {
    answers = [
      reply({ templates: [{ ...template, account_count: 1 }] }),
      reply(template),
      reply(template, 201),
      reply({ ...template, version: 2 }),
      new Response(null, { status: 204 }),
    ];
    expect(await onboardingApi.templates("f 1")).toHaveLength(1);
    expect(await onboardingApi.template("f 1", "t1")).toEqual(template);
    expect(await onboardingApi.createTemplate("f 1", input)).toEqual(template);
    expect(
      (await onboardingApi.updateTemplate("f 1", "t1", 1, input)).version,
    ).toBe(2);
    await onboardingApi.archiveTemplate("f 1", "t1");
    expect(sent.map((s) => [s.method, s.path])).toEqual([
      ["GET", "/api/v2/firm/firms/f%201/templates"],
      ["GET", "/api/v2/firm/firms/f%201/templates/t1"],
      ["POST", "/api/v2/firm/firms/f%201/templates"],
      ["PUT", "/api/v2/firm/firms/f%201/templates/t1"],
      ["DELETE", "/api/v2/firm/firms/f%201/templates/t1"],
    ]);
    expect(sent[2]?.body).toEqual(input);
    expect(sent[3]?.body).toEqual({ expected_version: 1, ...input });
  });

  it("exports a workspace's chart and applies a template in the workspace", async () => {
    answers = [
      read({ accounts: template.accounts, not_needed: [] }),
      receipt("setup.template.apply", { created: ["1000"] }),
    ];
    expect((await onboardingApi.chartTemplate()).accounts).toEqual(
      template.accounts,
    );
    await onboardingApi.applyTemplate(
      { firm_id: "f1", template_id: "t1" },
      "key-7",
    );
    expect(sent[0]?.path).toBe("/api/v2/finance/reads/setup/chart_template");
    expect(sent[1]).toEqual({
      method: "POST",
      path: "/api/v2/finance/commands/setup.template.apply",
      search: "",
      body: {
        idempotency_key: "key-7",
        payload: { firm_id: "f1", template_id: "t1" },
      },
    });
  });

  it("answers 404 for someone outside the firm", async () => {
    answers = [
      reply(
        { error: { code: "NOT_FOUND", message: "Template not found" } },
        404,
      ),
    ];
    await expect(onboardingApi.templates("f1")).rejects.toBeInstanceOf(
      ApiError,
    );
  });
});
