import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { docLine, draftPreview, taxLine, GST18, GST5, IGST18 } from "../suite/lineTaxFixtures";
import { InvoiceReviewPage } from "./InvoiceReviewPage";

const TENANT = "review-tax-tenant";
const HEADER_ID = "header-1";
const BOOK_ID = "book-1";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const receipt = (state: string, extra: Record<string, unknown> = {}) =>
  json({ ok: true, receipt: { state, ...extra }, effects: [] });

const HEADER = {
  header_id: HEADER_ID,
  entity_id: "e1",
  kind: "INVOICE",
  status: "DRAFT",
  party_id: "p1",
  book_id: BOOK_ID,
  series_id: null,
  document_number: null,
  temporary_ref: "DRAFT-0042",
  sequence_number: null,
  accounting_date: null,
  issue_date: null,
  due_date: "2026-12-02",
  currency: "INR",
  payment_terms_id: null,
  extended_total: "0.0000",
  discount_total: "0.0000",
  net_total: "0.0000",
  tax_total: "0.0000",
  gross_total: "0.0000",
  rounding_residual: "0.0000",
  memo: "",
  source_channel: "WEB",
  issued_at: null,
  journal_id: null,
  row_version: 3,
};

const unresolved = (key: string) =>
  taxLine({
    line_key: key,
    tax_source: "UNRESOLVED",
    outcome: "unresolved",
    outcome_reason: "missing_fact:item_category",
    tax_code: null,
    components: [],
    tax: "0.0000",
    candidates: [GST5, GST18],
    other_codes: [IGST18],
    determined_tax_code: null,
  });

let client: QueryClient;
let preview: ReturnType<typeof draftPreview>;
let issueReply: () => Response;
let commands: { op: string; payload: Record<string, unknown> }[];
let version: number;
let previewGate: Promise<void> | null;
let previewReads: number;

beforeEach(() => {
  commands = [];
  version = 3;
  previewGate = null;
  previewReads = 0;
  preview = draftPreview([taxLine({ line_key: "line-1" }), unresolved("line-2")]);
  issueReply = () => receipt("SUCCEEDED", { result: { document_number: "INV-1" } });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const name = url.pathname.replace("/api/v2/finance/", "");
      if (name.startsWith("commands/")) {
        const body = JSON.parse(String(init.body ?? "{}")) as { payload: Record<string, unknown> };
        const op = name.slice("commands/".length);
        commands.push({ op, payload: body.payload });
        if (op === "commercial.document.update") version += 1;
        return op === "commercial.document.issue"
          ? issueReply()
          : receipt("SUCCEEDED", { result: {} });
      }
      switch (name) {
        case "reads/commercial/get_header":
          return ok({ ...HEADER, row_version: version });
        case "reads/commercial/list_lines":
          return ok({
            items: [
              docLine({ line_id: "line-1", ordinal: 1 }),
              docLine({ line_id: "line-2", ordinal: 2, description: "Hosting", tax_code: null }),
            ],
            next_cursor: null,
          });
        case "reads/commercial/list_contacts":
          return ok({
            items: [{ id: "p1", kind: "CUSTOMER", name: "Harbour Cafe", party_id: "p1" }],
            next_cursor: null,
          });
        case "reads/commercial/preview_totals":
          previewReads += 1;
          if (previewGate) await previewGate;
          return ok(preview);
        default:
          return json({ error: { message: `unmocked ${name}` } }, 404);
      }
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  window.history.pushState({}, "", `/app/money/invoices/${HEADER_ID}/review`);
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

const mount = () =>
  render(
    <QueryClientProvider client={client}>
      <InvoiceReviewPage tenant={TENANT} headerId={HEADER_ID} />
    </QueryClientProvider>,
  );

it("shows the tax of each line above the totals, with the line that needs a code", async () => {
  mount();
  const heading = await screen.findByRole("heading", { name: "Tax by line" });
  const section = heading.closest("section")!;
  expect(await within(section).findAllByRole("listitem")).toHaveLength(2);
  expect(within(section).getByText("Choose a tax code for this line")).toBeVisible();
  expect(within(section).getByText("Set from item and place of supply")).toBeVisible();
  const totals = screen.getByRole("heading", { name: "Totals when you issue" });
  expect(heading.compareDocumentPosition(totals) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

it("says which lines need a tax code when issue is refused, and opens the first of them", async () => {
  issueReply = () =>
    receipt("FAILED", { error_code: "FORBIDDEN", error_reason: "tax_unresolved:2" });
  mount();
  await screen.findByText("Total due");
  await userEvent.click(screen.getByRole("button", { name: "Issue invoice" }));
  const alert = await screen.findByText("Line 2 needs a tax code before you can issue.");
  expect(alert).toBeVisible();
  expect(screen.queryByText(/tax_unresolved/)).toBeNull();

  await userEvent.click(screen.getByRole("button", { name: "Choose a tax code" }));
  const dialog = await screen.findByRole("dialog", { name: "Choose a tax code for line 2" });
  await userEvent.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
  await userEvent.click(await screen.findByRole("option", { name: /^Suggested: GST18/ }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(commands.find((c) => c.op === "commercial.document.update")).toBeDefined(),
  );
  const update = commands.find((c) => c.op === "commercial.document.update")!;
  expect(update.payload).toMatchObject({
    header_id: HEADER_ID,
    expected_version: 3,
    lines: [{ tax_code: null }, { tax_code: "GST18", description: "Hosting" }],
  });
  await waitFor(() =>
    expect(screen.queryByText("Line 2 needs a tax code before you can issue.")).toBeNull(),
  );
});

it("explains a changed tax for the issue date and sets the tax date to it on request", async () => {
  issueReply = () =>
    receipt("FAILED", {
      error_code: "FORBIDDEN",
      error_reason: "tax_determination_changed:1:GST18:IGST18:2025-08-14",
    });
  mount();
  await screen.findByText("Total due");
  await userEvent.click(screen.getByRole("button", { name: "Issue invoice" }));
  expect(
    await screen.findByText(
      "Line 1's tax for 14 Aug 2025 is IGST 18%, not CGST 9% + SGST 9%. Review the tax for that date before issuing.",
    ),
  ).toBeVisible();

  preview = {
    ...preview,
    tax: { ...preview.tax, tax_date: "2025-08-14", tax_date_source: "draft" },
  };
  await userEvent.click(screen.getByRole("button", { name: "Review tax for 14 Aug 2025" }));
  await waitFor(() =>
    expect(commands.some((c) => c.op === "commercial.document.update")).toBe(true),
  );
  const update = commands.find((c) => c.op === "commercial.document.update")!;
  expect(update.payload).toEqual({
    header_id: HEADER_ID,
    expected_version: 3,
    tax_date: "2025-08-14",
  });
  expect(
    await screen.findByText(
      "Tax is now worked out for 14 Aug 2025. Check each line below, then issue the invoice.",
    ),
  ).toBeVisible();
  expect(await screen.findByText(/Tax worked out for/)).toHaveTextContent("14 Aug 2025");
  expect(screen.queryByText(/Review the tax for that date/)).toBeNull();
});

it("shows any other refusal as the server worded it", async () => {
  issueReply = () =>
    receipt("FAILED", { error_code: "PERIOD_CLOSED", error_reason: "The period is closed." });
  mount();
  await screen.findByText("Total due");
  await userEvent.click(screen.getByRole("button", { name: "Issue invoice" }));
  expect(await screen.findByText("The period is closed.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Choose a tax code" })).toBeNull();
});

it("keeps the tax section and the totals on screen while a saved change is worked out again", async () => {
  mount();
  await screen.findByText("Total due");
  await userEvent.click(screen.getByRole("button", { name: "Choose a tax code for line 2" }));
  const dialog = await screen.findByRole("dialog", { name: "Choose a tax code for line 2" });
  await userEvent.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
  await userEvent.click(await screen.findByRole("option", { name: /^Suggested: GST18/ }));

  let release = () => {};
  previewGate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const before = previewReads;
  await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
  // The save raised the draft's version, so the preview is read afresh and held.
  await waitFor(() => expect(previewReads).toBeGreaterThan(before));

  expect(screen.queryByRole("status", { name: "Loading tax" })).toBeNull();
  expect(screen.queryByRole("status", { name: "Calculating totals" })).toBeNull();
  expect(screen.getByRole("heading", { name: "Tax by line" }).closest("section")).toBeVisible();
  expect(screen.getByText("Total due")).toBeVisible();
  // Issue waits for the figures that match the saved lines.
  expect(screen.getByRole("button", { name: "Issue invoice" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Change tax for line 1" })).toBeDisabled();

  release();
  await waitFor(() => expect(screen.getByRole("button", { name: "Issue invoice" })).toBeEnabled());
});
