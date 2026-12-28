import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { ThemeProvider } from "@finops/ui-native";
import type { DraftTaxPreview } from "@finops/api-client";

import { InvoiceNewScreen } from "../src/screens/money/InvoiceNewScreen";
import * as moneyApi from "../src/screens/money/api";
import type { DocumentHeader, DocumentLine } from "../src/screens/money/api";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush }),
  useLocalSearchParams: () => ({ headerId: "header-1" }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "edit-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
}));
jest.mock("../src/screens/money/api", () => ({
  ...jest.requireActual("../src/screens/money/api"),
  getDocumentHeader: jest.fn(),
  listDocumentLines: jest.fn(),
  listCommercialContacts: jest.fn(),
  getEntityProfile: jest.fn(),
  getDraftTaxPreview: jest.fn(),
  updateInvoiceDraft: jest.fn(),
}));

const api = jest.mocked(moneyApi);

const HEADER: DocumentHeader = {
  header_id: "header-1",
  entity_id: "entity-1",
  kind: "INVOICE",
  status: "DRAFT",
  party_id: "party-1",
  book_id: "book-1",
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

const LINE: DocumentLine = {
  line_id: "line-1",
  header_id: "header-1",
  ordinal: 1,
  description: "Consulting services",
  catalog_item_id: "item-1",
  quantity: "1",
  unit_price: "1000.0000",
  discount_percent: "10.0000",
  extended: "1000.0000",
  line_discount: "100.0000",
  tax_base: "900.0000",
  net_amount: "900.0000",
  tax_amount: "45.0000",
  gross_amount: "945.0000",
  tax_code: "GST5",
  tax_mode: "EXCLUSIVE",
  uom_code: "HR",
  account_id: "account-9",
  dimension_set_id: "dims-2",
  source_line_ref: "ref-1",
};

const PREVIEW: DraftTaxPreview = {
  header_id: "header-1",
  tax: {
    engaged: true,
    tax_date: "2026-11-19",
    tax_date_source: "today",
    place_of_supply_override: null,
  },
  lines: [
    {
      line_key: "line-1",
      extended: "1000.0000",
      line_discount: "100.0000",
      doc_discount_share: "0.0000",
      tax_base: "900.0000",
      net: "900.0000",
      tax: "45.0000",
      gross: "945.0000",
      tax_code: "GST5",
      components: [],
      tax_source: "OVERRIDE",
      determined_tax_code: "GST18",
      tax_reason: "Reduced rate agreed",
      outcome: "determined",
      outcome_reason: null,
      place_of_supply: null,
      supply: "intra_state",
      jurisdiction: "IN",
      unknown: [],
      candidates: [],
      other_codes: [],
      stale: false,
    },
  ],
  extended_total: "1000.0000",
  discount_total: "100.0000",
  net_total: "900.0000",
  tax_total: "45.0000",
  gross_total: "945.0000",
  residual_net: "0.0000",
};

const clients: QueryClient[] = [];

function mount() {
  api.getDocumentHeader.mockResolvedValue(HEADER);
  api.listDocumentLines.mockResolvedValue([LINE]);
  api.listCommercialContacts.mockResolvedValue([
    { id: "party-1", party_id: "party-1", name: "Acme" } as never,
  ]);
  api.getEntityProfile.mockResolvedValue({
    functional_currency: "INR",
  } as never);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <SafeAreaProvider
        initialMetrics={{
          frame: { x: 0, y: 0, width: 375, height: 812 },
          insets: { top: 0, left: 0, right: 0, bottom: 0 },
        }}
      >
        <ThemeProvider>
          <InvoiceNewScreen />
        </ThemeProvider>
      </SafeAreaProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  clients.forEach((c) => c.clear());
  clients.length = 0;
  jest.resetAllMocks();
});

/** From the first step to the lines, or on to the end of the form. */
async function walk(...questions: string[]) {
  for (const question of questions) {
    fireEvent.press(await screen.findByText("Continue"));
    await screen.findByText(question);
  }
}
const TO_LINES = ["What are the terms?", "What are you charging for?"];
const TO_END = ["Anything to add?", "All correct?"];

it("keeps a line's item, discount, account, source and its reasoned tax override when a draft is edited on the phone", async () => {
  api.getDraftTaxPreview.mockResolvedValue(PREVIEW);
  api.updateInvoiceDraft.mockResolvedValue({
    receipt: { state: "SUCCEEDED" },
    effects: [],
  } as never);
  mount();

  await walk(...TO_LINES);
  fireEvent.press(screen.getByText("Consulting services"));
  const description = await screen.findByDisplayValue("Consulting services");
  fireEvent.changeText(description, "Consulting services, March");
  fireEvent.press(screen.getByText("Done"));
  await walk(...TO_END);
  await waitFor(() => expect(api.getDraftTaxPreview).toHaveBeenCalled());
  fireEvent.press(screen.getByText("Save draft"));

  await waitFor(() => expect(api.updateInvoiceDraft).toHaveBeenCalledTimes(1));
  const input = api.updateInvoiceDraft.mock.calls[0]?.[1];
  expect(input?.header_id).toBe("header-1");
  expect(input?.expected_version).toBe(3);
  expect(input?.lines).toHaveLength(1);
  const sent = input?.lines[0];
  expect(sent).toMatchObject({
    description: "Consulting services, March",
    quantity: "1",
    unit_price: "1000.0000",
    catalog_item_id: "item-1",
    uom_code: "HR",
  });
  expect(sent?.carried).toMatchObject({
    discount_percent: "10.0000",
    tax_mode: "EXCLUSIVE",
    account_id: "account-9",
    dimension_set_id: "dims-2",
    source_line_ref: "ref-1",
    tax_code: "GST5",
    tax_reason: "Reduced rate agreed",
  });
  expect(mockPush).toHaveBeenCalledWith("/money/invoices/header-1/review");
});

it("saves nothing and says why when the tax of the saved lines cannot be read", async () => {
  api.getDraftTaxPreview.mockRejectedValue(
    new Error("The tax is unavailable."),
  );
  mount();

  await walk(...TO_LINES, ...TO_END);
  expect(screen.getByText("Consulting services")).toBeTruthy();
  await waitFor(() => expect(api.getDraftTaxPreview).toHaveBeenCalled());
  // pressing again until the failed read has settled, so the order of the
  // two does not matter
  await waitFor(() => {
    fireEvent.press(screen.getByText("Save draft"));
    expect(
      screen.getByText(/could not be read, so nothing was saved/),
    ).toBeTruthy();
  });
  expect(api.updateInvoiceDraft).not.toHaveBeenCalled();
});
