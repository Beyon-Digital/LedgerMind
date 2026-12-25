import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  configureClientEnvironment,
  resetClientEnvironment,
  type LineInputCredit,
} from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import {
  docLine,
  draftPreview,
  gstRegistration,
  inputCredit,
  taxLine,
} from "../suite/lineTaxFixtures";
import { BillApprovedPage } from "./BillApprovedPage";
import { BillReviewPage } from "./BillReviewPage";

const TENANT = "bill-review-tenant";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });

const BILL = {
  bill_id: "bill-1",
  entity_id: "e1",
  header_id: "hdr-1",
  party_id: "v-1",
  book_id: "book-1",
  vendor_reference: "INV-1001",
  vendor_ref_norm: "inv-1001",
  ref_serial: 1,
  vendor_invoice_date: "2026-11-10",
  received_channel: "WEB",
  evidence_id: null,
  currency: "INR",
  declared_total: "1180.0000",
  beneficiary_id: null,
  beneficiary_revision: null,
  lifecycle: "RECEIVED",
  duplicate_state: "NONE",
  duplicate_work_item_id: null,
  duplicate_of_bill_id: null,
  approval_id: null,
  planned_accounting_date: null,
  request_nonce: 0,
  document_number: null,
  issue_journal_id: null,
  snapshot_digest: null,
  open_item_id: null,
  event_seq: 1,
  created_command_id: "c1",
  created_at: null,
  updated_at: null,
  row_version: 1,
};

const issuedLine = (description: string, tax: string, why: string) => ({
  line_id: description,
  description,
  tax,
  why,
  input_credit: null,
});

let headerStatus: string;
let lifecycle: string;
let openItem: string | null;
let owed: string;
let credit: LineInputCredit | null;
let paths: string[];
let client: QueryClient;

beforeEach(() => {
  headerStatus = "DRAFT";
  lifecycle = "RECEIVED";
  openItem = null;
  owed = "OPEN";
  credit = null;
  paths = [];
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL) => {
      const url = new URL(String(input));
      const name = url.pathname.replace("/api/v2/finance/", "");
      paths.push(name);
      switch (name) {
        case "reads/payables/get_bill":
          return ok({ bill: { ...BILL, lifecycle, open_item_id: openItem }, events: [] });
        case "reads/context/active_primary_book":
          return ok("book-1");
        case "reads/commercial/get_header":
          return ok({
            header_id: "hdr-1",
            kind: "BILL",
            status: headerStatus,
            book_id: "book-1",
            currency: "INR",
            row_version: 4,
          });
        case "reads/commercial/list_lines":
          return ok({
            items: [docLine({ line_id: "line-1", header_id: "hdr-1" })],
            next_cursor: null,
          });
        case "reads/commercial/preview_totals":
          return ok(draftPreview([taxLine({ line_key: "line-1", input_credit: credit })]));
        case "reads/tax/registrations":
          return ok({ registrations: [gstRegistration()], can_configure: true });
        case "reads/payables/get_open_item":
          return ok({ open_item_id: "oi-1", lifecycle: owed });
        case "reads/commercial/issued_input_credit":
          return ok({
            header_id: "hdr-1",
            currency: "INR",
            document_currency: "INR",
            input_credit_checked: true,
            claimed: "180.0000",
            to_cost: "36.0000",
            lines: [
              issuedLine("Paper", "180.0000", "NO_RULE_BLOCKS"),
              issuedLine("Taxi fares", "36.0000", "UNDECIDED"),
              issuedLine("Postage", "0.0000", "NO_TAX"),
            ],
          });
        default:
          if (url.pathname === "/api/v1/preferences")
            return json({ base_currency: "INR", country: "IN" });
          return json({ error: { message: `unmocked ${name}` } }, 404);
      }
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});
afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
});

const mount = (page = <BillReviewPage billId="bill-1" />) =>
  render(<QueryClientProvider client={client}>{page}</QueryClientProvider>);

it("locks a bill's tax once it is out for approval", async () => {
  lifecycle = "SUBMITTED";
  mount();
  const heading = await screen.findByRole("heading", { name: "Tax by line" });
  const section = heading.closest("section")!;
  expect(await within(section).findByText("This bill’s tax is locked.")).toBeVisible();
  expect(await within(section).findByText("Set from item and place of supply")).toBeVisible();
  expect(within(section).queryByRole("button")).toBeNull();
});

it("does not recalculate the tax of a bill that is already posted", async () => {
  headerStatus = "ISSUED";
  mount();
  await screen.findByText("Next step");
  await vi.waitFor(() => expect(paths).toContain("reads/commercial/get_header"));
  await vi.waitFor(() => expect(paths).toContain("reads/commercial/list_lines"));
  expect(screen.queryByRole("heading", { name: "Tax by line" })).toBeNull();
  expect(paths).not.toContain("reads/commercial/preview_totals");
});

it("still lets a line's credit change before approval is asked for", async () => {
  credit = inputCredit({ eligibility: "INELIGIBLE", blocked: true, reason: "motor_vehicles" });
  mount();
  expect(await screen.findByText(/^Not creditable: 17\(5\) motor vehicles/)).toBeVisible();
  expect(screen.getByText("Tax codes are locked.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Change GST credit for line 1" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Change tax for line 1" })).toBeNull();
});

it("says what a posted bill claimed and what went to cost, line by line", async () => {
  headerStatus = "ISSUED";
  lifecycle = "POSTED";
  mount();
  const lines = within(await screen.findByRole("list", { name: "GST on this document" }));
  expect(lines.getByText("Paper")).toBeVisible();
  expect(lines.getByText("Claimed as input credit.")).toBeVisible();
  expect(lines.getByText("Added to the cost: nobody said what was bought.")).toBeVisible();
  // A line with no GST has nothing to say.
  expect(lines.queryByText("Postage")).toBeNull();
  const claimed = screen.getByText("Claimed as credit").parentElement!;
  expect(claimed).toHaveTextContent("₹180.00");
});

it("asks nothing about credit before a bill is posted", async () => {
  mount();
  await screen.findByText("Submit for approval");
  expect(paths).not.toContain("reads/commercial/issued_input_credit");
});

it.each([
  ["the bill", <BillReviewPage key="review" billId="bill-1" />],
  ["the approved bill", <BillApprovedPage key="approved" billId="bill-1" />],
])("pays the bill from %s, whoever the vendor is", async (_name, page) => {
  lifecycle = "POSTED";
  headerStatus = "ISSUED";
  openItem = "oi-1";
  mount(page);
  fireEvent.click(await screen.findByRole("button", { name: "Pay this bill" }));
  expect(window.location.pathname + window.location.search).toBe(
    "/app/money/payments/prepare?party=v-1&open_item=oi-1",
  );
  window.history.replaceState({}, "", "/");
});

it("offers no payment of a bill that is paid", async () => {
  lifecycle = "POSTED";
  headerStatus = "ISSUED";
  openItem = "oi-1";
  owed = "SETTLED";
  mount(<BillApprovedPage billId="bill-1" />);
  expect(await screen.findByText("Paid")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Pay this bill" })).toBeNull();
});

it("offers no payment while nothing is owed on the bill yet", async () => {
  mount();
  await screen.findByText("Submit for approval");
  expect(screen.queryByRole("button", { name: "Pay this bill" })).toBeNull();
});
