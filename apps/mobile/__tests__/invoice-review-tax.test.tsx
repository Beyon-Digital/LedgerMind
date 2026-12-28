import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react-native";
import Svg from "react-native-svg";
import { SafeAreaProvider } from "react-native-safe-area-context";
import fc from "fast-check";
import { ThemeProvider } from "@finops/ui-native";
import type {
  DocumentTaxCodeOption,
  DocumentTaxSource,
  DraftTaxPreview,
  DraftTaxPreviewLine,
} from "@finops/api-client";

import { InvoiceReviewScreen } from "../src/screens/money/InvoiceReviewScreen";
import { LineTaxCard } from "../src/screens/money/LineTaxCard";
import {
  WEB_POINTER,
  billRefusalNotice,
  failureNotice,
  taxView,
} from "../src/screens/money/lineTaxView";
import type { DocumentHeader, DocumentLine } from "../src/screens/money/api";
import * as moneyApi from "../src/screens/money/api";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush }),
  useLocalSearchParams: () => ({ headerId: "header-1" }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "tax-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/screens/money/api", () => ({
  ...jest.requireActual("../src/screens/money/api"),
  getDocumentHeader: jest.fn(),
  listDocumentLines: jest.fn(),
  listCommercialContacts: jest.fn(),
  getDraftTaxPreview: jest.fn(),
  issueInvoice: jest.fn(),
  saveLineTaxChoice: jest.fn(),
  discardInvoiceDraft: jest.fn(),
}));

const api = jest.mocked(moneyApi);

// ---------------------------------------------------------------------------
// fixtures, shaped like the wire; money stays text
// ---------------------------------------------------------------------------

const GST18: DocumentTaxCodeOption = {
  code: "GST18",
  name: "GST 18%",
  jurisdiction: "IN",
  components: [
    { name: "CGST", rate: "9.0000" },
    { name: "SGST", rate: "9.0000" },
  ],
};
const IGST18: DocumentTaxCodeOption = {
  code: "IGST18",
  name: "IGST 18%",
  jurisdiction: "IN",
  components: [{ name: "IGST", rate: "18.0000" }],
};
const GST5: DocumentTaxCodeOption = {
  code: "GST5",
  name: "GST 5%",
  jurisdiction: "IN",
  components: [
    { name: "CGST", rate: "2.5000" },
    { name: "SGST", rate: "2.5000" },
  ],
};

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
  memo: "",
  source_channel: "WEB",
  issued_at: null,
  journal_id: null,
  row_version: 7,
};

function docLine(over: Partial<DocumentLine> = {}): DocumentLine {
  return {
    line_id: "line-1",
    header_id: "header-1",
    ordinal: 1,
    description: "Consulting services",
    catalog_item_id: "item-1",
    quantity: "1",
    unit_price: "1000.0000",
    discount_percent: "0",
    extended: "1000.0000",
    line_discount: "0.0000",
    tax_base: "1000.0000",
    net_amount: "1000.0000",
    tax_amount: "180.0000",
    gross_amount: "1180.0000",
    tax_code: "GST18",
    tax_mode: null,
    uom_code: "HR",
    account_id: "account-9",
    dimension_set_id: null,
    source_line_ref: "ref-1",
    ...over,
  };
}

function taxLine(over: Partial<DraftTaxPreviewLine> = {}): DraftTaxPreviewLine {
  return {
    line_key: "line-1",
    extended: "1000.0000",
    line_discount: "0.0000",
    doc_discount_share: "0.0000",
    tax_base: "1000.0000",
    net: "1000.0000",
    tax: "180.0000",
    gross: "1180.0000",
    tax_code: "GST18",
    components: [
      {
        name: "CGST",
        rate: "9",
        account_number: "2210",
        tax_amount: "90.0000",
      },
      {
        name: "SGST",
        rate: "9",
        account_number: "2211",
        tax_amount: "90.0000",
      },
    ],
    tax_source: "DETERMINED",
    determined_tax_code: "GST18",
    tax_reason: null,
    outcome: "determined",
    outcome_reason: null,
    place_of_supply: {
      country: "IN",
      region: "27",
      source: "shipping_address",
    },
    supply: "intra_state",
    jurisdiction: "IN",
    unknown: [],
    candidates: [GST18],
    other_codes: [IGST18, GST5],
    stale: false,
    ...over,
  };
}

function unresolvedLine(
  over: Partial<DraftTaxPreviewLine> = {},
): DraftTaxPreviewLine {
  return taxLine({
    line_key: "line-2",
    tax_code: null,
    components: [],
    tax: "0.0000",
    gross: "500.0000",
    tax_source: "UNRESOLVED",
    determined_tax_code: null,
    outcome: "unresolved",
    outcome_reason: "missing_fact:item_category",
    unknown: ["item_category"],
    candidates: [GST18, GST5],
    other_codes: [IGST18],
    ...over,
  });
}

function preview(
  lines: DraftTaxPreviewLine[],
  engaged = true,
): DraftTaxPreview {
  return {
    header_id: "header-1",
    tax: {
      engaged,
      tax_date: "2026-11-19",
      tax_date_source: "today",
      place_of_supply_override: null,
    },
    lines,
    extended_total: "1500.0000",
    discount_total: "0.0000",
    net_total: "1500.0000",
    tax_total: "180.0000",
    gross_total: "1680.0000",
    residual_net: "0.0000",
  };
}

const LINES = [
  docLine(),
  docLine({
    line_id: "line-2",
    ordinal: 2,
    description: "Design review",
    catalog_item_id: null,
    unit_price: "500.0000",
    tax_code: null,
    gross_amount: "500.0000",
    source_line_ref: null,
  }),
];

const succeeded = { receipt: { state: "SUCCEEDED" }, effects: [] };
const failed = (reason: string) => ({
  receipt: { state: "FAILED", error_reason: reason },
  effects: [],
});

const clients: QueryClient[] = [];

const METRICS = {
  frame: { x: 0, y: 0, width: 375, height: 812 },
  insets: { top: 0, left: 0, right: 0, bottom: 0 },
};

function Screen(): React.JSX.Element {
  return (
    <SafeAreaProvider initialMetrics={METRICS}>
      <ThemeProvider>
        <InvoiceReviewScreen />
      </ThemeProvider>
    </SafeAreaProvider>
  );
}

function mount(lines = LINES, tax = preview([taxLine(), unresolvedLine()])) {
  api.getDocumentHeader.mockResolvedValue(HEADER);
  api.listDocumentLines.mockResolvedValue(lines);
  api.listCommercialContacts.mockResolvedValue([]);
  api.getDraftTaxPreview.mockResolvedValue(tax);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <Screen />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  clients.forEach((c) => c.clear());
  clients.length = 0;
  jest.resetAllMocks();
});

// ---------------------------------------------------------------------------
// the screen
// ---------------------------------------------------------------------------

it("shows each line's tax and how it was settled as text, and what is left to choose", async () => {
  mount();

  const first = await screen.findByLabelText("Tax for line 1");
  expect(within(first).getByText("GST18")).toBeTruthy();
  expect(within(first).getByText("CGST 9% + SGST 9%")).toBeTruthy();
  expect(
    within(first).getByText("Set from item and place of supply"),
  ).toBeTruthy();
  expect(within(first).getAllByText(/₹180\.00/).length).toBeGreaterThan(0);

  const second = screen.getByLabelText("Tax for line 2");
  expect(
    within(second).getByText("Choose a tax code for this line"),
  ).toBeTruthy();
  expect(
    within(second).getByText("The item has no tax category."),
  ).toBeTruthy();
  expect(screen.getByText("Tax worked out for 19 Nov 2026.")).toBeTruthy();
  expect(
    screen.getByText(
      "Place of supply: Maharashtra (27), from the shipping address.",
    ),
  ).toBeTruthy();
});

it("says what a person changed, with the reason and what the books suggested", async () => {
  mount(
    [docLine()],
    preview([
      taxLine({
        tax_code: "GST5",
        tax_source: "OVERRIDE",
        tax_reason: "Reduced rate agreed with the customer",
        determined_tax_code: "GST18",
        components: [
          {
            name: "CGST",
            rate: "2.5",
            account_number: "2210",
            tax_amount: "25.0000",
          },
          {
            name: "SGST",
            rate: "2.5",
            account_number: "2211",
            tax_amount: "25.0000",
          },
        ],
        tax: "50.0000",
      }),
    ]),
  );
  const row = await screen.findByLabelText("Tax for line 1");
  expect(within(row).getByText("Changed by you")).toBeTruthy();
  expect(
    within(row).getByText("Reason: Reduced rate agreed with the customer"),
  ).toBeTruthy();
  expect(
    within(row).getByText("The books suggested GST18 (CGST 9% + SGST 9%)."),
  ).toBeTruthy();
  expect(within(row).queryByText(/Use /)).toBeNull();
});

it("says why no tax applies and when a line is out of date, pointing to the web to fix it", async () => {
  mount(
    [docLine(), LINES[1] as DocumentLine],
    preview([
      taxLine({
        tax_code: null,
        components: [],
        tax: "0.0000",
        tax_source: "NOT_TAXABLE",
        outcome: "not_taxable",
        outcome_reason: "supplier_not_charging_gst",
        stale: true,
      }),
      taxLine({
        line_key: "line-2",
        tax_source: "ORIGINAL",
        outcome: "original",
      }),
    ]),
  );
  const row = await screen.findByLabelText("Tax for line 1");
  expect(within(row).getByText("No tax")).toBeTruthy();
  expect(
    within(row).getByText("The supplier does not charge GST."),
  ).toBeTruthy();
  expect(
    within(row).getByText(
      /out of date for its tax date\. Open this invoice on the web/,
    ),
  ).toBeTruthy();
  expect(
    within(screen.getByLabelText("Tax for line 2")).getByText(
      "Same as the original document",
    ),
  ).toBeTruthy();
});

it("picks a candidate for an unresolved line, saves it as one line-set update and keeps every other line as it was", async () => {
  api.saveLineTaxChoice.mockResolvedValue(succeeded as never);
  mount();

  const second = await screen.findByLabelText("Tax for line 2");
  const save = within(second).getByText("Choose a code above");
  // nothing is preselected for the person
  expect(save).toBeTruthy();
  fireEvent.press(save);
  expect(api.saveLineTaxChoice).not.toHaveBeenCalled();

  fireEvent.press(within(second).getByText("GST5"));
  fireEvent.press(within(second).getByText("Use GST5 for line 2"));

  await waitFor(() => expect(api.saveLineTaxChoice).toHaveBeenCalledTimes(1));
  const [tenant, input, book] = api.saveLineTaxChoice.mock.calls[0] ?? [];
  expect(tenant).toBe("tax-tenant");
  expect(book).toBe("book-1");
  expect(input).toMatchObject({
    header_id: "header-1",
    expected_version: 7,
    ordinal: 2,
    code: "GST5",
  });
  // the figures are read again after the save
  await waitFor(() =>
    expect(api.getDraftTaxPreview.mock.calls.length).toBeGreaterThan(1),
  );
});

it("searches the codes when there are too many to read at a glance", async () => {
  const many = Array.from({ length: 8 }, (_, n) => ({
    ...GST18,
    code: `CODE${n + 1}`,
  }));
  mount(LINES, preview([taxLine(), { ...unresolvedLine(), candidates: many }]));
  const second = await screen.findByLabelText("Tax for line 2");
  expect(within(second).queryByText("CODE8")).toBeNull();
  fireEvent.press(within(second).getByText("Choose a tax code"));
  fireEvent.press(await screen.findByText("CODE8"));
  expect(within(second).getByText("Use CODE8 for line 2")).toBeTruthy();
});

it("sends the full line set with the picked code, each line's own fields kept", async () => {
  const actual = jest.requireActual<typeof moneyApi>(
    "../src/screens/money/api",
  );
  const commands: { op: string; payload: Record<string, unknown> }[] = [];
  const { financeV2Api } =
    jest.requireActual<typeof import("@finops/api-client")>(
      "@finops/api-client",
    );
  jest
    .spyOn(financeV2Api, "commandWithRecovery")
    .mockImplementation(async (op, payload) => {
      commands.push({ op, payload });
      return succeeded as never;
    });
  await actual.saveLineTaxChoice(
    "tax-tenant",
    {
      header_id: "header-1",
      expected_version: 7,
      lines: LINES,
      preview: preview([taxLine(), unresolvedLine()]),
      ordinal: 2,
      code: "GST5",
    },
    "book-1",
  );
  expect(commands).toHaveLength(1);
  expect(commands[0]?.op).toBe("commercial.document.update");
  expect(commands[0]?.payload).toMatchObject({
    header_id: "header-1",
    expected_version: 7,
  });
  const sent = commands[0]?.payload["lines"] as Record<string, unknown>[];
  expect(sent).toHaveLength(2);
  // line 1 is settled by the books again, with its own fields kept
  expect(sent[0]).toMatchObject({
    catalog_item_id: "item-1",
    description: "Consulting services",
    uom_code: "HR",
    account_id: "account-9",
    source_line_ref: "ref-1",
    tax_code: null,
  });
  // line 2 carries the picked code, a manual choice with no reason
  expect(sent[1]).toMatchObject({
    description: "Design review",
    tax_code: "GST5",
  });
  expect(sent[1]).not.toHaveProperty("tax_reason");
  expect(sent[1]).not.toHaveProperty("tax_choice");
  jest.restoreAllMocks();
});

it("shows the sentence when saving a choice is refused, and never the token", async () => {
  api.saveLineTaxChoice.mockResolvedValue(
    failed("tax_code_not_in_force:2:GST5:2026-11-19") as never,
  );
  mount();
  const second = await screen.findByLabelText("Tax for line 2");
  fireEvent.press(within(second).getByText("GST5"));
  fireEvent.press(within(second).getByText("Use GST5 for line 2"));

  await screen.findByText(
    /Tax code GST5 on line 2 was not in force on 19 Nov 2026\./,
  );
  expect(screen.queryByText(/tax_code_not_in_force/)).toBeNull();
  expect(screen.getByText(new RegExp(WEB_POINTER))).toBeTruthy();
});

it("explains an issue refused for an unresolved line and points at the choice below", async () => {
  api.issueInvoice.mockResolvedValue(failed("tax_unresolved:2") as never);
  mount();
  await screen.findByLabelText("Tax for line 2");
  fireEvent.press(screen.getByText("Issue invoice"));

  await screen.findByText(
    "Line 2 needs a tax code before you can issue. Choose a tax code for each line marked below.",
  );
  expect(screen.queryByText(/tax_unresolved/)).toBeNull();
});

it("explains a changed determination in words and points at the web", async () => {
  api.issueInvoice.mockResolvedValue(
    failed("tax_determination_changed:1:GST18:IGST18:2026-11-20") as never,
  );
  mount();
  await screen.findByLabelText("Tax for line 1");
  fireEvent.press(screen.getByText("Issue invoice"));

  await screen.findByText(
    /Line 1's tax for 20 Nov 2026 is IGST 18%, not CGST 9% \+ SGST 9%\. Review the tax for that date before issuing\. Open this invoice on the web to change it\./,
  );
  expect(screen.queryByText(/tax_determination_changed/)).toBeNull();
});

it("reads the draft again when an issue attempt throws, so the next tap uses the current version", async () => {
  api.issueInvoice.mockRejectedValue(
    new Error("[VERSION_CONFLICT] The draft changed."),
  );
  mount();
  await screen.findByLabelText("Tax for line 1");
  const headerReads = api.getDocumentHeader.mock.calls.length;
  const taxReads = api.getDraftTaxPreview.mock.calls.length;
  fireEvent.press(screen.getByText("Issue invoice"));

  await screen.findByText(/This invoice changed since you opened it\./);
  await waitFor(() =>
    expect(api.getDocumentHeader.mock.calls.length).toBeGreaterThan(
      headerReads,
    ),
  );
  await waitFor(() =>
    expect(api.getDraftTaxPreview.mock.calls.length).toBeGreaterThan(taxReads),
  );
});

it("reads the draft again when an issue attempt is refused in a receipt", async () => {
  api.issueInvoice.mockResolvedValue(failed("tax_unresolved:2") as never);
  mount();
  await screen.findByLabelText("Tax for line 2");
  const taxReads = api.getDraftTaxPreview.mock.calls.length;
  fireEvent.press(screen.getByText("Issue invoice"));

  await screen.findByText(/Line 2 needs a tax code/);
  await waitFor(() =>
    expect(api.getDraftTaxPreview.mock.calls.length).toBeGreaterThan(taxReads),
  );
});

it("shows a failure that is not a tax refusal as the server worded it", async () => {
  api.issueInvoice.mockResolvedValue(failed("The period is closed.") as never);
  mount();
  await screen.findByLabelText("Tax for line 1");
  fireEvent.press(screen.getByText("Issue invoice"));
  await screen.findByText("The period is closed.");
  expect(screen.queryByText(new RegExp(WEB_POINTER))).toBeNull();
});

it("words a reverse-charge line with the tax the business assesses on itself", () => {
  const view = taxView(
    [docLine()],
    preview([
      taxLine({
        tax_code: "RCM18",
        tax: "0.0000",
        gross: "1000.0000",
        charge_basis: "REVERSE_CHARGE",
        self_assessed: "180.0000",
      }),
    ]),
  );
  expect(view.rows[0]?.tax).toBe("180.0000");
  expect(view.rows[0]?.rates).toMatch(/ · Reverse charge$/);
  // A supplier-charged line is worded as before.
  const plain = taxView([docLine()], preview([taxLine()]));
  expect(plain.rows[0]?.tax).toBe(taxLine().tax);
  expect(plain.rows[0]?.rates).not.toContain("Reverse charge");
});

it("shows code and rates with no source and no choice when the workspace does not determine", async () => {
  mount(
    [docLine(), LINES[1] as DocumentLine],
    preview(
      [
        taxLine({ tax_source: "NOT_DETERMINED", determined_tax_code: null }),
        taxLine({
          line_key: "line-2",
          tax_code: null,
          components: [],
          tax: "0.0000",
          tax_source: "NOT_DETERMINED",
          outcome: null,
          candidates: [],
          other_codes: [],
        }),
      ],
      false,
    ),
  );
  const row = await screen.findByLabelText("Tax for line 1");
  expect(within(row).getByText("GST18")).toBeTruthy();
  expect(within(row).getByText("CGST 9% + SGST 9%")).toBeTruthy();
  expect(
    within(row).queryByText("Set from item and place of supply"),
  ).toBeNull();
  expect(within(row).queryByText(/Choose a tax code/)).toBeNull();
  // a line that carries no code says nothing, as before
  expect(screen.queryByLabelText("Tax for line 2")).toBeNull();
  expect(screen.queryByText(/Tax worked out for/)).toBeNull();
});

it("shows nothing at all for a workspace that does not determine and has no taxed line", async () => {
  mount(
    [docLine({ tax_code: null })],
    preview(
      [
        taxLine({
          tax_code: null,
          components: [],
          tax: "0.0000",
          tax_source: "NOT_DETERMINED",
        }),
      ],
      false,
    ),
  );
  await screen.findByText("Consulting services");
  await waitFor(() => expect(api.getDraftTaxPreview).toHaveBeenCalled());
  // the only "Tax" on screen is the totals' own row, not a tax card
  expect(screen.queryAllByText("Tax")).toHaveLength(1);
  expect(screen.queryByLabelText(/Tax for line/)).toBeNull();
  expect(screen.queryByText(/Tax worked out/)).toBeNull();
});

it("offers a retry when the tax cannot be read, and the invoice can still be reviewed", async () => {
  api.getDocumentHeader.mockResolvedValue(HEADER);
  api.listDocumentLines.mockResolvedValue(LINES);
  api.listCommercialContacts.mockResolvedValue([]);
  api.getDraftTaxPreview
    .mockRejectedValueOnce(new Error("The tax is unavailable."))
    .mockResolvedValue(preview([taxLine(), unresolvedLine()]));
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  clients.push(client);
  render(
    <QueryClientProvider client={client}>
      <Screen />
    </QueryClientProvider>,
  );

  await screen.findByText("The tax is unavailable.");
  expect(screen.getByText("Issue invoice")).toBeTruthy();
  fireEvent.press(screen.getByText("Try again"));
  await screen.findByLabelText("Tax for line 1");
});

// ---------------------------------------------------------------------------
// Property 19 (roadmap Phase 5c, india-tax-determination)
// ---------------------------------------------------------------------------

const SOURCES: DocumentTaxSource[] = [
  "DETERMINED",
  "OVERRIDE",
  "MANUAL",
  "ORIGINAL",
  "NOT_TAXABLE",
  "UNRESOLVED",
  "NOT_DETERMINED",
];

const ordinalsArb = fc
  .uniqueArray(fc.integer({ min: 1, max: 40 }), { minLength: 1, maxLength: 4 })
  .map((a) => a.sort((x, y) => x - y));
const codeArb = fc.constantFrom("GST18", "IGST18", "GST5", "EXP0", "HA18");
const dateArb = fc
  .tuple(
    fc.integer({ min: 2024, max: 2030 }),
    fc.integer({ min: 1, max: 12 }),
    fc.integer({ min: 1, max: 28 }),
  )
  .map(
    ([y, m, d]) =>
      `${y}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`,
  );

const tokenArb: fc.Arbitrary<string> = fc.oneof(
  ordinalsArb.map((o) => `tax_unresolved:${o.join(",")}`),
  fc
    .tuple(ordinalsArb, codeArb, codeArb, dateArb)
    .map(
      ([o, a, b, d]) =>
        `tax_determination_changed:${o.join(",")}:${a}:${b}:${d}`,
    ),
  fc
    .tuple(ordinalsArb, fc.constantFrom("unresolved", "not_taxable", "GST18"))
    .map(([o, s]) => `tax_override_reason_required:${o.join(",")}:${s}`),
  fc
    .tuple(ordinalsArb, codeArb)
    .map(([o, c]) => `tax_code_not_applicable:${o.join(",")}:${c}`),
  ordinalsArb.map((o) => `tax_choice_conflict:${o.join(",")}`),
  fc
    .tuple(ordinalsArb, codeArb)
    .map(([o, c]) => `tax_code_unknown:${o.join(",")}:${c}`),
  fc
    .tuple(ordinalsArb, codeArb)
    .map(([o, c]) => `tax_code_inactive:${o.join(",")}:${c}`),
  fc
    .tuple(ordinalsArb, codeArb, dateArb)
    .map(([o, c, d]) => `tax_code_not_in_force:${o.join(",")}:${c}:${d}`),
  fc
    .tuple(ordinalsArb, codeArb)
    .map(([o, c]) => `tax_original_unreadable:${o.join(",")}:${c}`),
);

function ordinalsOfToken(token: string): number[] {
  return (token.split(":")[1] ?? "")
    .split(",")
    .map((n) => Number.parseInt(n, 10));
}

/**
 * Property 19: Mobile refusals and sources read as sentences.
 * For every refusal token of sections 3 and 4 (with generated ordinals, codes
 * and dates) and every tax source, the mobile mapping returns a non-empty
 * sentence naming the line or lines, with what to do on a phone and no raw
 * token, and the rendered card shows text and an icon for every source.
 * Validates: Requirements 8.4, 8.5.
 */
it("Property 19: refusals and sources read as sentences on the phone", () => {
  fc.assert(
    fc.property(
      tokenArb,
      fc.constantFrom<"issue" | "wrapped">("issue", "wrapped"),
      (token, how) => {
        const text = how === "wrapped" ? `Request failed: ${token}.` : token;
        const notice = failureNotice(text);
        expect(notice.tax).toBe(true);
        expect(notice.sentence.length).toBeGreaterThan(0);
        expect(notice.sentence).not.toMatch(/tax_[a-z_]+:/);
        for (const ordinal of ordinalsOfToken(token)) {
          expect(notice.sentence).toMatch(new RegExp(`\\b${ordinal}\\b`));
        }
        const [name, , a, b, d] = token.split(":");
        if (name === "tax_determination_changed" && d) {
          expect(notice.sentence).toMatch(/\d{1,2} [A-Z][a-z]{2} \d{4}/);
          expect(a).toBeDefined();
          expect(b).toBeDefined();
        }
        expect(notice.hint).toBe(
          name === "tax_unresolved"
            ? "Choose a tax code for each line marked below."
            : WEB_POINTER,
        );
      },
    ),
    { numRuns: 100 },
  );

  fc.assert(
    fc.property(
      fc.constantFrom(...SOURCES),
      fc.boolean(),
      (source, reasoned) => {
        const unresolved = source === "UNRESOLVED";
        const line = taxLine({
          tax_source: source,
          tax_code: unresolved || source === "NOT_TAXABLE" ? null : "GST18",
          components:
            unresolved || source === "NOT_TAXABLE" ? [] : taxLine().components,
          tax_reason: reasoned && source === "OVERRIDE" ? "Agreed rate" : null,
          outcome: unresolved ? "unresolved" : "determined",
          outcome_reason: unresolved ? "no_candidate" : null,
          candidates: unresolved ? [GST18] : [GST18],
        });
        const view = taxView([docLine()], preview([line]));
        const { unmount } = render(
          <ThemeProvider>
            <LineTaxCard
              view={view}
              currency="INR"
              loading={false}
              error={null}
              onRetry={() => undefined}
              savingLineId={null}
              disabled={false}
              onSave={() => undefined}
            />
          </ThemeProvider>,
        );
        const row = screen.getByLabelText("Tax for line 1");
        if (source === "NOT_DETERMINED") {
          // as today: the code, no source label and no icon beside it
          expect(view.rows[0]?.source).toBeNull();
          expect(
            within(row).queryAllByText(
              /Chosen by you|Changed by you|Set from|Same as|Choose a tax code|^No tax$/,
            ).length,
          ).toBe(0);
        } else {
          const label = view.rows[0]?.source?.label ?? "";
          expect(label.length).toBeGreaterThan(0);
          expect(within(row).getAllByText(label).length).toBe(1);
          expect(within(row).UNSAFE_getAllByType(Svg).length).toBeGreaterThan(
            0,
          );
        }
        unmount();
      },
    ),
    { numRuns: 100 },
  );
});

it("says a refused bill registration in words and sends the person to the web for the tax", () => {
  expect(billRefusalNotice("tax_unresolved:2,3")).toBe(
    "Lines 2 and 3 need a tax code before you can register. Open this bill on the web to choose its tax.",
  );
  expect(billRefusalNotice("The period is closed.")).toBeNull();
});
