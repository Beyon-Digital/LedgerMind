import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { docLine, draftPreview, GST5, taxLine } from "../suite/lineTaxFixtures";
import { InvoiceNewPage } from "./InvoiceNewPage";

const TENANT = "edit-tax-tenant";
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
  due_date: null,
  currency: "INR",
  payment_terms_id: null,
  extended_total: "0.0000",
  discount_total: "0.0000",
  net_total: "0.0000",
  tax_total: "0.0000",
  gross_total: "0.0000",
  rounding_residual: "0.0000",
  memo: "March",
  source_channel: "WEB",
  issued_at: null,
  journal_id: null,
  row_version: 3,
};

let client: QueryClient;
let commands: { op: string; payload: Record<string, unknown> }[];
let previewFails: boolean;

beforeEach(() => {
  commands = [];
  previewFails = false;
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const name = url.pathname.replace("/api/v2/finance/", "");
      if (name.startsWith("commands/")) {
        const body = JSON.parse(String(init.body ?? "{}")) as { payload: Record<string, unknown> };
        commands.push({ op: name.slice("commands/".length), payload: body.payload });
        return receipt("SUCCEEDED", { result: {} });
      }
      switch (name) {
        case "reads/context/active_primary_book":
          return ok(BOOK_ID);
        case "reads/context/get_entity_profile":
          return ok({ functional_currency: "INR" });
        case "reads/commercial/get_header":
          return ok(HEADER);
        case "reads/commercial/list_lines":
          return ok({
            items: [
              docLine({
                line_id: "line-1",
                ordinal: 1,
                description: "Consulting",
                tax_code: "GST5",
                discount_percent: "10",
                tax_mode: "EXCLUSIVE",
                account_id: "acct-1",
                dimension_set_id: "dims-1",
                source_line_ref: "src-1",
              }),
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
          return previewFails
            ? json({ error: { message: "The tax service is unavailable." } }, 500)
            : ok(
                draftPreview([
                  taxLine({
                    line_key: "line-1",
                    tax_code: "GST5",
                    tax_source: "OVERRIDE",
                    tax_reason: "Exempt supplier letter",
                    candidates: [GST5],
                  }),
                  taxLine({ line_key: "line-2" }),
                ]),
              );
        default:
          return json({ error: { message: `unmocked ${name}` } }, 404);
      }
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  window.history.pushState({}, "", `/app/money/invoices/${HEADER_ID}/edit`);
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

const mount = () =>
  render(
    <QueryClientProvider client={client}>
      <InvoiceNewPage tenant={TENANT} headerId={HEADER_ID} />
    </QueryClientProvider>,
  );

it("keeps each line's override, reason, discount and account when the edit is saved", async () => {
  mount();
  const quantity = (await screen.findAllByLabelText(/^Qty/))[0]!;
  await userEvent.clear(quantity);
  await userEvent.type(quantity, "2");
  await userEvent.click(screen.getByRole("button", { name: "Preview" }));
  await new Promise((r) => setTimeout(r, 300));
  console.log("DBG", document.body.textContent, JSON.stringify(commands));

  await waitFor(() =>
    expect(commands.find((c) => c.op === "commercial.document.update")).toBeDefined(),
  );
  const update = commands.find((c) => c.op === "commercial.document.update")!;
  expect(update.payload).toMatchObject({
    header_id: HEADER_ID,
    expected_version: 3,
    lines: [
      {
        description: "Consulting",
        quantity: "2",
        tax_code: "GST5",
        tax_reason: "Exempt supplier letter",
        discount_percent: "10",
        tax_mode: "EXCLUSIVE",
        account_id: "acct-1",
        dimension_set_id: "dims-1",
        source_line_ref: "src-1",
      },
      { description: "Hosting", tax_code: null, discount_percent: null },
    ],
  });
});

it("sends a line added in the edit with no tax choice, to be settled by the books", async () => {
  mount();
  await screen.findAllByLabelText(/^Qty/);
  await userEvent.click(screen.getByRole("button", { name: "Add line" }));
  const descriptions = await screen.findAllByLabelText(/^Line \d/);
  await userEvent.type(descriptions[2]!, "Support");
  const prices = screen.getAllByLabelText(/^Unit price/);
  await userEvent.type(prices[2]!, "500");
  await userEvent.click(screen.getByRole("button", { name: "Preview" }));

  await waitFor(() =>
    expect(commands.find((c) => c.op === "commercial.document.update")).toBeDefined(),
  );
  const lines = (
    commands.find((c) => c.op === "commercial.document.update")!.payload as {
      lines: Record<string, unknown>[];
    }
  ).lines;
  expect(lines[0]).toMatchObject({ tax_code: "GST5", tax_reason: "Exempt supplier letter" });
  expect(lines[2]).toMatchObject({
    description: "Support",
    tax_code: null,
    discount_percent: null,
    source_line_ref: null,
  });
  expect(lines[2]).not.toHaveProperty("tax_reason");
});

it("saves nothing when the tax already set on the lines cannot be read", async () => {
  previewFails = true;
  mount();
  await screen.findAllByLabelText(/^Qty/);
  await waitFor(() =>
    expect(
      client
        .getQueryCache()
        .findAll()
        .some((q) => q.queryKey.includes("preview-totals") && q.state.status === "error"),
    ).toBe(true),
  );
  await userEvent.click(screen.getByRole("button", { name: "Preview" }));

  expect(
    await screen.findByText(
      "The tax already set on these lines couldn’t be read, so nothing was saved. Try again.",
    ),
  ).toBeVisible();
  expect(commands).toHaveLength(0);
});

it("keeps the currency, due date and memo behind more details, and still sends them", async () => {
  mount();
  await screen.findAllByLabelText(/^Qty/);
  expect(screen.queryByLabelText(/^Currency/)).toBeNull();
  expect(screen.queryByLabelText(/^Due date/)).toBeNull();
  expect(screen.queryByLabelText(/^Memo/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "More details" }));
  expect(screen.getByLabelText(/^Currency/)).toHaveValue("INR");
  expect(screen.getByLabelText(/^Memo/)).toHaveValue("March");
  expect(screen.getByRole("combobox", { name: "Item for line 1" })).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Preview" }));
  await waitFor(() =>
    expect(commands.find((c) => c.op === "commercial.document.update")).toBeDefined(),
  );
  expect(commands.find((c) => c.op === "commercial.document.update")!.payload).toMatchObject({
    currency: "INR",
    memo: "March",
    due_date: null,
  });
});

it("opens the details when the currency is missing, so it can be filled in", async () => {
  mount();
  await screen.findAllByLabelText(/^Qty/);
  await userEvent.click(screen.getByRole("button", { name: "More details" }));
  await userEvent.clear(screen.getByLabelText(/^Currency/));
  await userEvent.click(screen.getByRole("button", { name: "More details" }));
  expect(screen.queryByLabelText(/^Currency/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Preview" }));
  expect(await screen.findByText("A currency is required.")).toBeVisible();
  expect(screen.getByLabelText(/^Currency/)).toHaveValue("");
});
