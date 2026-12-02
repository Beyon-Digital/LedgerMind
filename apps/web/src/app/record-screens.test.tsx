//! Each record screen puts the record it shows in Copilot's context once it has
//! loaded, and takes it out when it goes (requirement 7.3): the invoice, the
//! bill, the contact, the item (the stock screen registers it; the modal item
//! dialog hands it over in the address), the bank line and the GST return.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { gstApi } from "@finops/api-client";

import { accountingApi } from "../lib/accounting-api";
import { moneyOutReads } from "../features/money-out/api";
import { InvoiceDetailPage } from "../features/money-in/InvoiceDetailPage";
import { BillReviewPage } from "../features/money-out/BillReviewPage";
import { PartyRecordPage } from "../features/contacts/PartyRecordPage";
import { ItemsPage } from "../features/items/ItemsPage";
import { InventoryItemPage } from "../features/inventory/InventoryItemPage";
import { BankMatchPage } from "../features/banking/BankMatchPage";
import { GstReturnPanel } from "../features/tax/GstReturnPanel";
import { CopilotContextProvider, useCopilotRecordChip } from "./copilot-context";
import { recordFromSearch } from "./copilot-record";

const ID = "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f";

vi.mock("../lib/finance", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/finance")>()),
  usePrimaryBook: () => ({ data: "book-1" }),
  listBookAccounts: vi.fn(async () => []),
}));
vi.mock("../features/money-in/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../features/money-in/api")>()),
  getDocumentHeader: vi.fn(async () => ({
    header_id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f",
    status: "ISSUED",
    party_id: "party-1",
    currency: "USD",
    document_number: "INV-0007",
    temporary_ref: "T-1",
  })),
  listDocumentLines: vi.fn(async () => []),
  getOpenItemDetailByHeader: vi.fn(async () => ({ item: null, allocations: [] })),
  getSchedule: vi.fn(async () => null),
  listCommercialContacts: vi.fn(async () => []),
}));
vi.mock("../features/suite/api", async (importOriginal) => {
  const real = await importOriginal<typeof import("../features/suite/api")>();
  return {
    ...real,
    getParty: vi.fn(async () => ({
      party_id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f",
      display_name: "Acme Traders",
      party_kind: "ORGANIZATION",
      status: "ACTIVE",
      external_ref: null,
      notes: "",
      row_version: 1,
      roles: ["CUSTOMER"],
      default_payment_terms_id: null,
      credit_limit: null,
      default_currency: null,
      tax_treatment: null,
      warnings: [],
      duplicates: [],
      merged_into: null,
      merged_from: [],
      default_payment_terms: null,
      addresses: [],
      channels: [],
      tax_identities: [],
    })),
    listPaymentTerms: vi.fn(async () => []),
    listBeneficiaries: vi.fn(async () => ({ items: [] })),
    listCatalogItems: vi.fn(async () => ({
      items: [
        {
          catalog_item_id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f",
          sku: "WID-1",
          label: "Blue widget",
          description: "",
          item_kind: "GOOD",
          uom_code: "EA",
          status: "ACTIVE",
          row_version: 1,
          hsn_sac: null,
          tax_category: null,
          inv_item_id: null,
          stock_name: null,
          prices: [],
        },
      ],
      next_cursor: null,
    })),
  };
});
vi.mock("../lib/preferences", () => ({
  getPreferences: vi.fn(async () => ({ country: "IN", base_currency: "INR" })),
}));
vi.mock("../lib/workbench", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/workbench")>()),
  getInventoryItem: vi.fn(async () => ({
    item_id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f",
    sku: "WID-001",
    name: "Blue widget",
    base_uom: "EA",
    stock_policy: "NON_NEGATIVE",
    inventory_account_id: null,
    cogs_account_id: null,
    adjustment_account_id: null,
    lifecycle: "ACTIVE",
  })),
  listStockBalances: vi.fn(async () => ({ items: [], next_cursor: null })),
  listStockMovements: vi.fn(async () => ({ items: [], next_cursor: null })),
}));
vi.mock("../features/banking/bankingLib", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../features/banking/bankingLib")>()),
  fetchBankLine: vi.fn(async () => ({
    bank_line_id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f",
    import_id: "i",
    bank_account_id: "a",
    source_row_key: "k",
    provider_ref: null,
    booking_date: "2026-06-18",
    value_date: null,
    amount: "75.2500",
    currency: "USD",
    direction: "CREDIT",
    description: "NEFT credit",
    reference: null,
    payee: null,
    ambiguous: false,
  })),
  fetchSession: vi.fn(async () => null),
  sessionMatches: vi.fn(async () => ({ items: [], next_cursor: null })),
}));

function Chip(): React.JSX.Element {
  const { record } = useCopilotRecordChip();
  return (
    <output aria-label="chip">
      {record ? `${record.kind}|${record.id}|${record.label}` : "none"}
    </output>
  );
}

const clients: QueryClient[] = [];
function mount(screenUnderTest: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <CopilotContextProvider>
        <Chip />
        {screenUnderTest}
      </CopilotContextProvider>
    </QueryClientProvider>,
  );
}
const chip = () => screen.getByLabelText("chip");

beforeEach(() => {
  window.history.replaceState({}, "", "/app/money");
  vi.spyOn(moneyOutReads, "getBill").mockResolvedValue({
    bill: {
      bill_id: ID,
      party_id: "party-1",
      vendor_reference: "VB-77",
      document_number: null,
      lifecycle: "RECEIVED",
      currency: "USD",
      declared_total: "200.0000",
      vendor_invoice_date: "2026-06-16",
    },
  } as unknown as Awaited<ReturnType<typeof moneyOutReads.getBill>>);
  vi.spyOn(moneyOutReads, "listBillEvents").mockResolvedValue({ items: [], next_cursor: null });
  vi.spyOn(accountingApi, "contacts").mockResolvedValue({
    contacts: [{ party_id: "party-1", name: "Harbour Supplies" }],
  } as unknown as Awaited<ReturnType<typeof accountingApi.contacts>>);
  vi.spyOn(gstApi, "draft").mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.restoreAllMocks();
});

describe("record screens register their record", () => {
  it("an invoice, by its header id and number", async () => {
    mount(<InvoiceDetailPage tenant="tenant-a" headerId={ID} />);
    await waitFor(() => expect(chip()).toHaveTextContent(`invoice|${ID}|INV-0007`));
  });

  it("a bill, by its bill id, naming its number and supplier", async () => {
    mount(<BillReviewPage billId={ID} />);
    await waitFor(() => expect(chip()).toHaveTextContent(`bill|${ID}|VB-77 from Harbour Supplies`));
  });

  it("a contact, by its party id and name", async () => {
    mount(<PartyRecordPage partyId={ID} kind="CUSTOMER" />);
    await waitFor(() => expect(chip()).toHaveTextContent(`party|${ID}|Acme Traders`));
  });

  it("an item, from its dialog: the modal hides the Copilot control, so the dialog carries the item in the address", async () => {
    mount(<ItemsPage />);
    await userEvent.click(await screen.findByRole("button", { name: "Edit Blue widget" }));
    await userEvent.click(await screen.findByRole("button", { name: "Ask Copilot" }));
    expect(window.location.pathname).toBe("/app/ask");
    expect(recordFromSearch(window.location.search)).toEqual({
      kind: "item",
      id: ID,
      label: "Blue widget",
    });
    window.history.replaceState({}, "", "/");
  });

  it("a stock item, by its id and code", async () => {
    mount(<InventoryItemPage id={ID} />);
    await waitFor(() => expect(chip()).toHaveTextContent(`item|${ID}|WID-001 Blue widget`));
  });

  it("a bank line, by its id and what it says", async () => {
    window.history.replaceState({}, "", `/app/money/bank/match?session=s1&line=${ID}`);
    mount(<BankMatchPage />);
    await waitFor(() =>
      expect(chip()).toHaveTextContent(`bank_line|${ID}|NEFT credit, 2026-06-18`),
    );
  });

  it("a GST return, once a revision is saved, under the registration it was saved with", async () => {
    const input = {
      period: "2026-04",
      expected_version: 1,
      business_name: "Harbour Traders",
      gstin: "06AAACM5586C1ZL",
      registration_confirmed: true,
      sales_complete: true,
      purchases_complete: false,
      records: [],
    };
    vi.mocked(gstApi.draft).mockImplementation(
      async (period: string) =>
        ({
          entity_id: "e",
          version: 1,
          input: { ...input, period },
          snapshot_digest: "d",
          created_at: "2026-06-01T00:00:00Z",
          summary: { status: "DRAFT", included: 0, needs_review: 0, issues: [] },
        }) as unknown as Awaited<ReturnType<typeof gstApi.draft>>,
    );
    mount(<GstReturnPanel tenant="tenant-a" />);
    await waitFor(() =>
      expect(chip().textContent).toMatch(
        /^gst_return\|\d{4}-\d{2}:06AAACM5586C1ZL\|GST return for /,
      ),
    );
  });

  it("no GST return before a revision exists", async () => {
    mount(<GstReturnPanel tenant="tenant-a" />);
    await screen.findByRole("heading", { name: "Step 1 of 4 · Add records" });
    expect(chip()).toHaveTextContent("none");
  });
});
