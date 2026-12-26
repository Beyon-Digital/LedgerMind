import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { workspaceKeys } from "../../lib/query";
import { DocumentReviewPage } from "./DocumentReviewPage";
import type { EvidenceObject, ExtractionRun } from "./api";

const TENANT = "tenant-document-review";
const EVIDENCE = "evidence-document-review";
const ORIGINAL_MEDIA = "11111111-1111-1111-1111-111111111111";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const read = (data: unknown) => json({ ok: true, data });

function evidence(documentType = "SUPPLIER_BILL"): EvidenceObject {
  return {
    evidence_id: EVIDENCE,
    entity_id: "entity-1",
    book_id: "book-1",
    document_type: documentType,
    origin_channel: "WEB",
    received_at: "2026-10-20T10:00:00+00:00",
    retention_class: "ACCOUNTING",
    source_media_object_id: null,
    source_bucket: "media",
    source_object_key: "source.pdf",
    checksum_sha256: "a".repeat(64),
    source_owner_kind: "USER",
    source_owner_id: "reviewer",
    encryption_status: "UNKNOWN",
    scan_status: "UNKNOWN",
    detail: {},
    legal_hold: false,
    redacted_at: null,
    redaction_reason: null,
    created_by_kind: "USER",
    created_by_id: "reviewer",
    created_at: "2026-10-20T10:00:00+00:00",
    row_version: 1,
  };
}
function run(
  fields: ExtractionRun["extracted_fields"] = { text: "Source document text" },
): ExtractionRun {
  return {
    run_id: "run-1",
    evidence_id: EVIDENCE,
    evidence_version_id: "version-1",
    entity_id: "entity-1",
    parser_name: "pdf-text",
    parser_version: "1",
    model_name: null,
    model_version: null,
    status: "COMPLETED",
    extracted_fields: fields,
    field_confidences: {},
    source_refs: {},
    warnings: [],
    corrected_fields: null,
    review_decision: null,
    reviewed_at: null,
    created_by_kind: "WORKER",
    created_by_id: "worker-1",
    created_at: "2026-10-20T10:01:00+00:00",
  };
}

let object: EvidenceObject;
let runs: ExtractionRun[];
let pinnedRun: ExtractionRun | undefined;
let jobError: number | null;
let sourceError: number | null;
let jobState: "QUEUED" | "SUCCEEDED";
let failRegistration: boolean;
let failDraft: boolean;
let profileResponse: Promise<Response> | undefined;
let clients: QueryClient[];
let requests: { path: string; init: RequestInit }[];

beforeEach(() => {
  vi.stubGlobal(
    "matchMedia",
    vi.fn((media: string) => ({
      matches: true,
      media,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  );
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", "/app/money/documents/review");
  failRegistration = false;
  failDraft = false;
  profileResponse = undefined;
  object = evidence();
  runs = [run()];
  pinnedRun = undefined;
  jobError = null;
  sourceError = null;
  jobState = "SUCCEEDED";
  clients = [];
  requests = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "review-token",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const path = new URL(String(input)).pathname;
      requests.push({ path, init });
      if (path.endsWith("/context/active_primary_book")) return read("book-1");
      if (path === "/api/v1/preferences")
        return json({ base_currency: "INR", country: "IN", fiscal_year_start_month: 4 });
      if (path.endsWith("/tax/registrations"))
        return read({ registrations: [], can_configure: true });
      if (path.endsWith("/context/get_entity_profile"))
        return profileResponse ?? read({ functional_currency: "INR" });
      if (path.endsWith("/evidence/get_object")) return read(object);
      if (path.endsWith("/evidence/list_extraction_runs")) return read({ runs, next_cursor: null });
      if (path.endsWith("/evidence/get_extraction_run")) return read(pinnedRun ?? runs[0] ?? null);
      if (path.endsWith("/evidence/list_versions"))
        return read({
          versions: [
            ...(pinnedRun
              ? [
                  {
                    version_id: pinnedRun.evidence_version_id,
                    evidence_id: EVIDENCE,
                    media_object_id: "22222222-2222-2222-2222-222222222222",
                    content_checksum: "reviewed",
                  },
                ]
              : []),
            {
              version_id: "version-1",
              evidence_id: EVIDENCE,
              media_object_id: object.source_media_object_id,
              content_checksum: object.checksum_sha256,
            },
          ],
          next_cursor: null,
        });
      if (path.endsWith("/commercial/list_contacts"))
        return read({
          items: [{ party_id: "vendor-1", name: "Paper Supply", kind: "VENDOR" }],
          next_cursor: null,
        });
      if (path.endsWith("/treasury/list_cash_accounts")) return read({ cash_accounts: [] });
      if (path.endsWith("/commercial/list_beneficiaries"))
        return read({
          items: [
            {
              beneficiary_id: "ben-1",
              party_id: "vendor-1",
              label: "Main account",
              currency: "INR",
              account_display: "****7890",
              status: "ACTIVE",
              current_revision: 1,
              row_version: 1,
            },
          ],
        });
      if (path.endsWith("/evidence/extraction_status")) {
        return jobError
          ? json({ error: "Not found" }, jobError)
          : read({
              job_id: "job-1",
              evidence_id: EVIDENCE,
              evidence_version_id: "version-1",
              state: jobState,
              run_id: runs[0]?.run_id ?? null,
              attempts: 1,
            });
      }
      if (path.endsWith("/download")) return json({ error: "Source missing" }, sourceError ?? 404);
      if (path.endsWith("/commands/extraction.review"))
        return json({ receipt: { result: {} }, effects: [] });
      if (path.endsWith("/commands/commercial.document.draft")) {
        if (failDraft) throw new TypeError("Draft response lost");
        return json({ receipt: { result: { header_id: "header-accepted" } }, effects: [] });
      }
      if (path.includes("/outcomes/commercial.document.draft/")) return json({ found: false });
      if (path.endsWith("/commands/payables.bill.register"))
        return failRegistration
          ? json(
              {
                error: {
                  code: "REGISTRATION_INTERRUPTED",
                  reason: "Bill registration interrupted",
                },
              },
              400,
            )
          : json({ receipt: { result: { bill: { bill_id: "bill-1" } } }, effects: [] });
      if (path.endsWith("/commands/commercial.contacts.import"))
        return json({ receipt: { result: {} }, effects: [] });
      throw new Error(`Unexpected transport call: ${path}`);
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  clients.forEach((client) => client.clear());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  clearWorkspace();
});
function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  const review = (evidenceId = EVIDENCE) => (
    <QueryClientProvider client={client}>
      <DocumentReviewPage evidenceId={evidenceId} />
    </QueryClientProvider>
  );
  const view = render(review());
  return { ...view, client, reviewEvidence: (id: string) => view.rerender(review(id)) };
}

/** A bill's form carries its values; the raw text read from it is one tap away. */
async function openReadout() {
  fireEvent.click(await screen.findByRole("button", { name: "Text read from the document" }));
}

describe("document review against the shared REST transport", () => {
  it("waits for a known currency before confirming instead of guessing while the profile loads", async () => {
    let resolveProfile!: (response: Response) => void;
    profileResponse = new Promise((resolve) => {
      resolveProfile = resolve;
    });
    runs = [
      run({
        suggestions: {
          vendor_reference: "PPS-208",
          vendor_invoice_date: "2026-10-01",
          declared_total: "1000.0000",
        },
      }),
    ];
    mount();
    await screen.findByRole("option", { name: "Paper Supply" });
    fireEvent.change(screen.getByRole("combobox", { name: "Vendor" }), {
      target: { value: "vendor-1" },
    });
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Declared total" })).toHaveValue("1000.0000"),
    );
    const confirm = screen.getByRole("button", { name: "Confirm details" });
    expect(screen.getByRole("region", { name: "Register bill" })).toContainElement(confirm);
    expect(screen.getByRole("textbox", { name: "Currency" })).toHaveValue("");
    expect(confirm).toBeDisabled();
    expect(
      requests.filter(
        ({ path }) =>
          path.endsWith("/commands/commercial.document.draft") ||
          path.endsWith("/commands/extraction.review"),
      ),
    ).toHaveLength(0);
    await act(async () => resolveProfile(read({ functional_currency: "USD" })));
    await waitFor(() => expect(confirm).toBeEnabled());
    expect(screen.getByRole("textbox", { name: "Currency" })).toHaveValue("USD");
  });

  it("preserves confirmed fields across an unknown draft outcome, late suggestions, profile refresh, and remount", async () => {
    failDraft = true;
    runs = [];
    jobState = "QUEUED";
    const first = mount();
    await screen.findByRole("option", { name: "Paper Supply" });
    fireEvent.change(screen.getByRole("combobox", { name: "Vendor" }), {
      target: { value: "vendor-1" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Vendor reference" }), {
      target: { value: "PPS-208" },
    });
    fireEvent.change(screen.getByLabelText("Invoice date"), {
      target: { value: "2026-10-01" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Declared total" }), {
      target: { value: "1000.0000" },
    });
    const confirm = screen.getByRole("button", { name: "Confirm details" });
    await waitFor(() => expect(confirm).toBeEnabled());
    fireEvent.click(confirm);
    expect(await screen.findByText(/Draft response lost/)).toBeVisible();
    expect(
      JSON.parse(localStorage.getItem(`lm.money-out.doc-review.${TENANT}.${EVIDENCE}`) ?? "null"),
    ).toMatchObject({
      currency: "INR",
      touched_fields: expect.arrayContaining([
        "vendor_party_id",
        "vendor_reference",
        "vendor_invoice_date",
        "declared_total",
        "currency",
        "memo",
        "due_date",
        "line_items",
      ]),
    });
    runs = [
      run({
        text: "Late extracted source",
        suggestions: {
          vendor_reference: "PPS-208",
          vendor_invoice_date: "2026-10-01",
          declared_total: "1000.0000",
          currency: "USD",
          memo: "Late suggested memo",
          due_date: "2026-11-01",
          line_items: [{ description: "Late line", quantity: "1", unit_price: "1000.0000" }],
        },
      }),
    ];
    jobState = "SUCCEEDED";
    await act(async () => {
      first.client.setQueryData([...workspaceKeys.tenant(TENANT), "money-out", "entity-profile"], {
        functional_currency: "USD",
      });
      first.client.setQueryData(
        [...workspaceKeys.tenant(TENANT), "money-out", "extraction-runs", EVIDENCE],
        { runs, next_cursor: null },
      );
    });
    await openReadout();
    expect(await screen.findByText("Late extracted source")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Currency" })).toHaveValue("INR");
    expect(screen.getByRole("textbox", { name: "Memo" })).toHaveValue("");
    expect(screen.getByLabelText("Due date")).toHaveValue("");
    expect(screen.queryByRole("textbox", { name: "Line 1 description" })).not.toBeInTheDocument();
    first.unmount();
    profileResponse = Promise.resolve(read({ functional_currency: "USD" }));
    failDraft = false;
    failRegistration = true;
    mount();
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Confirm details" })).toBeEnabled(),
    );
    fireEvent.click(screen.getByRole("button", { name: "Confirm details" }));
    expect(await screen.findByText(/Bill registration interrupted/)).toBeVisible();
    const draftCommands = requests
      .filter(({ path }) => path.endsWith("/commands/commercial.document.draft"))
      .map(({ init }) => JSON.parse(String(init.body)));
    expect(draftCommands).toHaveLength(3);
    expect(draftCommands[0]).toEqual(draftCommands[1]);
    expect(draftCommands[0]).toEqual(draftCommands[2]);
    expect(draftCommands[2].payload.currency).toBe("INR");
    expect(screen.getByRole("textbox", { name: "Currency" })).toHaveValue("INR");
    expect(screen.getByRole("textbox", { name: "Currency" })).toBeDisabled();
    expect(
      JSON.parse(localStorage.getItem(`lm.money-out.doc-review.${TENANT}.${EVIDENCE}`) ?? "null"),
    ).toMatchObject({
      header_id: "header-accepted",
      currency: "INR",
      memo: "",
      due_date: "",
      line_items: [],
    });
  });

  it("remounts the scoped bill review when evidence changes so accepted fields and source cannot carry over", async () => {
    runs = [
      run({
        text: "First source",
        suggestions: { vendor_reference: "FIRST-REF", declared_total: "100.0000" },
      }),
    ];
    localStorage.setItem(
      `lm.money-out.doc-review.${TENANT}.${EVIDENCE}`,
      JSON.stringify({
        header_id: "first-header",
        reviewed_run_id: "run-1",
        vendor_party_id: "vendor-1",
        vendor_reference: "FIRST-REF",
        vendor_invoice_date: "2026-10-01",
        declared_total: "100.0000",
        currency: "INR",
        due_date: "",
        memo: "",
        line_items: [],
      }),
    );
    const view = mount();
    await openReadout();
    expect(await screen.findByText("First source")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Vendor reference" })).toBeDisabled();
    object = { ...evidence(), evidence_id: "evidence-next" };
    runs = [
      {
        ...run({
          text: "Second source",
          suggestions: { vendor_reference: "SECOND-REF", declared_total: "200.0000" },
        }),
        evidence_id: "evidence-next",
        run_id: "run-next",
        evidence_version_id: "version-next",
      },
    ];
    view.reviewEvidence("evidence-next");
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Vendor reference" })).toHaveValue("SECOND-REF"),
    );
    expect(screen.getByRole("textbox", { name: "Vendor reference" })).toBeEnabled();
    expect(screen.getByRole("textbox", { name: "Declared total" })).toHaveValue("200.0000");
    await openReadout();
    expect(screen.getByText("Second source")).toBeVisible();
    expect(screen.queryByText("First source")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Finish bill registration" }),
    ).not.toBeInTheDocument();
  });

  it("keeps an accepted draft's source on its reviewed run when a newer extraction exists", async () => {
    const reviewedMedia = "22222222-2222-2222-2222-222222222222";
    const newerMedia = "33333333-3333-3333-3333-333333333333";
    object = { ...evidence(), source_media_object_id: ORIGINAL_MEDIA };
    runs = [
      {
        ...run({ text: "Newer source text", suggestions: { vendor_name: "Newer supplier" } }),
        run_id: "run-newer",
        evidence_version_id: "version-newer",
        source_refs: [{ page: 1, media_id: newerMedia }],
      },
    ];
    pinnedRun = {
      ...run({ text: "Reviewed source text", suggestions: { vendor_name: "Reviewed supplier" } }),
      run_id: "run-reviewed",
      evidence_version_id: "version-reviewed",
      source_refs: [{ page: 1, media_id: reviewedMedia }],
    };
    localStorage.setItem(
      `lm.money-out.doc-review.${TENANT}.${EVIDENCE}`,
      JSON.stringify({
        header_id: "accepted-header",
        reviewed_run_id: "run-reviewed",
        vendor_party_id: "vendor-1",
        vendor_reference: "MANUAL",
        vendor_invoice_date: "2026-10-01",
        declared_total: "100.0000",
        currency: "INR",
        due_date: "",
        memo: "",
        line_items: [],
      }),
    );
    mount();
    await waitFor(
      () =>
        expect(
          requests.some((request) => request.path.endsWith(`/${reviewedMedia}/download`)),
        ).toBe(true),
      { timeout: 5000 },
    );
    const downloads = requests.filter((request) => request.path.endsWith("/download"));
    await openReadout();
    expect(await screen.findByText("Reviewed source text")).toBeVisible();
    expect(screen.getByText(/Vendor on source: Reviewed supplier/)).toBeVisible();
    expect(screen.queryByText("Newer source text")).not.toBeInTheDocument();
    expect(downloads.length).toBeGreaterThan(0);
    expect(downloads.every((request) => request.path.endsWith(`/${reviewedMedia}/download`))).toBe(
      true,
    );
    fireEvent.click(screen.getByRole("button", { name: "Finish bill registration" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    expect(requests.some((request) => request.path.endsWith("/commands/extraction.review"))).toBe(
      false,
    );
    expect(
      JSON.parse(localStorage.getItem(`lm.money-out.doc-review.${TENANT}.${EVIDENCE}`) ?? "null"),
    ).toMatchObject({ reviewed_run_id: "run-reviewed" });
  });

  it("shows the pinned statement's source text and balances rather than a newer extraction's metadata", async () => {
    object = { ...evidence("BANK_STATEMENT"), source_media_object_id: ORIGINAL_MEDIA };
    runs = [
      {
        ...run({
          text: "Newer statement text",
          suggestions: {
            statement: {
              account_reference: "Newer account",
              opening_balance: "900.0000",
              period_start: "2026-10-01",
            },
          },
        }),
        run_id: "run-newer",
        evidence_version_id: "version-newer",
      },
    ];
    pinnedRun = {
      ...run({
        text: "Reviewed statement text",
        suggestions: {
          statement: {
            account_reference: "Reviewed account",
            opening_balance: "12.0000",
            period_start: "2026-09-01",
          },
        },
      }),
      run_id: "run-reviewed",
      evidence_version_id: "version-reviewed",
    };
    localStorage.setItem(
      `lm.statement-review.${TENANT}.${EVIDENCE}`,
      JSON.stringify({
        runId: "run-reviewed",
        accountId: "bank-1",
        rows: [
          {
            date: "2026-09-01",
            description: "Reviewed row",
            reference: "REF",
            amount: "-1.5000",
            currency: "INR",
          },
        ],
      }),
    );
    mount();
    expect(await screen.findByText("Reviewed statement text")).toBeVisible();
    expect(await screen.findByText("Account on source: Reviewed account")).toBeVisible();
    expect(screen.getByText("Opening balance: ₹12.00")).toBeVisible();
    expect(screen.getByText(/Period: 2026-09-01/)).toBeVisible();
    expect(screen.queryByText("Newer statement text")).not.toBeInTheDocument();
    expect(screen.queryByText("Opening balance: ₹900.00")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Transaction 1 amount" })).toHaveValue("-1.5000");
  });

  it("routes a bank statement to transaction review even when suggestions contain bill fields", async () => {
    object = evidence("BANK_STATEMENT");
    runs = [
      run({
        suggestions: {
          vendor_reference: "NOT-A-BILL",
          declared_total: "350.0000",
          statement: {
            transactions: [
              {
                date: "2026-10-01",
                amount: "-350.0000",
                currency: "INR",
                description: "Bank fee",
                reference: "FEE-1",
              },
            ],
          },
        },
      }),
    ];
    mount();
    expect(await screen.findByText("Statement transactions")).toBeVisible();
    expect(await screen.findByRole("textbox", { name: "Transaction 1 amount" })).toHaveValue(
      "-350.0000",
    );
    expect(screen.queryByRole("region", { name: "Register bill" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Confirm details" })).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Vendor reference" })).not.toBeInTheDocument();
  });

  it("keeps a general document as evidence rather than offering bill creation", async () => {
    object = evidence("OTHER");
    mount();
    expect(await screen.findByText("Document saved")).toBeVisible();
    expect(await screen.findByText("Source document text")).toBeVisible();
    expect(screen.getByRole("button", { name: "Open Documents" })).toBeEnabled();
    expect(screen.queryByRole("region", { name: "Register bill" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Confirm details" })).not.toBeInTheDocument();
  });

  it("keeps review usable when downloading the original returns 404 and offers a real retry", async () => {
    object = { ...evidence(), source_media_object_id: ORIGINAL_MEDIA };
    sourceError = 404;
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The original could not load. Your review is still available.",
    );
    expect(screen.getByRole("textbox", { name: "Vendor reference" })).toBeEnabled();
    const previous = requests.filter((request) => request.path.endsWith("/download")).length;
    fireEvent.click(screen.getByRole("button", { name: "Retry original" }));
    await waitFor(() =>
      expect(requests.filter((request) => request.path.endsWith("/download")).length).toBe(
        previous + 1,
      ),
    );
  });

  it("explains a missing extraction endpoint without losing the saved document", async () => {
    jobError = 404;
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "This server does not expose document extraction",
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Your uploaded document is saved");
    expect(screen.getByRole("textbox", { name: "Vendor reference" })).toBeEnabled();
    expect(screen.queryByText("Could not load live data (404).")).not.toBeInTheDocument();
  });

  it("fills untouched bill suggestions while preserving edits and intentionally cleared values", async () => {
    runs = [];
    jobState = "QUEUED";
    const { client } = mount();
    const reference = await screen.findByRole("textbox", { name: "Vendor reference" });
    fireEvent.change(reference, { target: { value: "Manual reference" } });
    fireEvent.change(reference, { target: { value: "" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Declared total" }), {
      target: { value: "9007199254740993.1234" },
    });
    await act(async () => {
      client.setQueryData(
        [...workspaceKeys.tenant(TENANT), "money-out", "extraction-runs", EVIDENCE],
        {
          runs: [
            run({
              suggestions: {
                vendor_reference: "AI-NEW",
                declared_total: "4.0000",
                currency: "USD",
              },
            }),
          ],
          next_cursor: null,
        },
      );
    });
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Currency" })).toHaveValue("USD"),
    );
    expect(reference).toHaveValue("");
    expect(screen.getByRole("textbox", { name: "Declared total" })).toHaveValue(
      "9007199254740993.1234",
    );
  });

  it("restores a deliberately cleared bill field without reapplying the extracted suggestion", async () => {
    runs = [run({ suggestions: { vendor_reference: "AI-REF", declared_total: "4.0000" } })];
    const first = mount();
    const reference = await screen.findByRole("textbox", { name: "Vendor reference" });
    await waitFor(() => expect(reference).toHaveValue("AI-REF"));
    fireEvent.change(reference, { target: { value: "" } });
    await waitFor(() =>
      expect(
        JSON.parse(localStorage.getItem(`lm.money-out.doc-review.${TENANT}.${EVIDENCE}`) ?? "null"),
      ).toMatchObject({
        vendor_reference: "",
        touched_fields: expect.arrayContaining(["vendor_reference"]),
      }),
    );
    first.unmount();
    mount();
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Declared total" })).toHaveValue("4.0000"),
    );
    expect(screen.getByRole("textbox", { name: "Vendor reference" })).toHaveValue("");
  });
  it("retains complete confirmed bill fields and source data when another device opens the review", async () => {
    failRegistration = true;
    runs = [
      run({
        text: "Original invoice source",
        pages: [{ page: 1, text: "Source line and total" }],
        suggestions: {
          vendor_name: "Paper Supply",
          vendor_reference: "PPS-208",
          vendor_invoice_date: "2026-10-01",
          declared_total: "9007199254740993.1234",
          currency: "INR",
          line_items: [
            {
              description: "Suggested description",
              quantity: "2",
              unit_price: "4503599627370496.5617",
            },
          ],
        },
      }),
    ];
    const first = mount();
    await screen.findByRole("option", { name: "Paper Supply" });
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Line 1 description" })).toHaveValue(
        "Suggested description",
      ),
    );
    fireEvent.change(screen.getByRole("combobox", { name: "Vendor" }), {
      target: { value: "vendor-1" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Vendor reference" }), {
      target: { value: "MANUAL-REF" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Currency" }), {
      target: { value: "USD" },
    });
    fireEvent.change(screen.getByLabelText("Due date"), { target: { value: "2026-11-01" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Memo" }), {
      target: { value: "Confirmed memo" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Line 1 description" }), {
      target: { value: "Confirmed source line" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Confirm details" }));
    await screen.findByRole("alert");
    const review = requests.find((request) => request.path.endsWith("/commands/extraction.review"));
    const corrected = (
      JSON.parse(String(review?.init.body)) as {
        payload: { corrected_fields: ExtractionRun["extracted_fields"] };
      }
    ).payload.corrected_fields;
    expect(corrected).toMatchObject({
      text: "Original invoice source",
      pages: [{ page: 1, text: "Source line and total" }],
      suggestions: {
        vendor_name: "Paper Supply",
        vendor_party_id: "vendor-1",
        vendor_reference: "MANUAL-REF",
        vendor_invoice_date: "2026-10-01",
        declared_total: "9007199254740993.1234",
        currency: "USD",
        due_date: "2026-11-01",
        memo: "Confirmed memo",
        line_items: [
          {
            description: "Confirmed source line",
            quantity: "2",
            unit_price: "4503599627370496.5617",
          },
        ],
      },
    });
    first.unmount();
    localStorage.clear();
    runs = [{ ...runs[0]!, corrected_fields: corrected, review_decision: "CORRECTED" }];
    mount();
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Vendor reference" })).toHaveValue("MANUAL-REF"),
    );
    expect(screen.getByRole("textbox", { name: "Line 1 description" })).toHaveValue(
      "Confirmed source line",
    );
    expect(screen.getByRole("textbox", { name: "Line 1 unit_price" })).toHaveValue(
      "4503599627370496.5617",
    );
    expect(screen.getByRole("textbox", { name: "Currency" })).toHaveValue("USD");
    expect(screen.getByLabelText("Due date")).toHaveValue("2026-11-01");
    await openReadout();
    expect(screen.getByText("Original invoice source")).toBeVisible();
  });

  it("reuses the accepted bill header after registration fails without redrafting or repeating review", async () => {
    failRegistration = true;
    runs = [
      run({
        suggestions: {
          vendor_reference: "PPS-208",
          vendor_invoice_date: "2026-10-01",
          declared_total: "1000.0000",
          currency: "INR",
        },
      }),
    ];
    mount();
    await screen.findByRole("option", { name: "Paper Supply" });
    fireEvent.change(screen.getByRole("combobox", { name: "Vendor" }), {
      target: { value: "vendor-1" },
    });
    const confirm = screen.getByRole("button", { name: "Confirm details" });
    await waitFor(() => expect(confirm).toBeEnabled());
    fireEvent.click(confirm);
    expect(await screen.findByRole("alert")).toHaveTextContent("Bill registration interrupted");
    expect(screen.getByRole("textbox", { name: "Vendor reference" })).toBeDisabled();
    expect(screen.getByRole("textbox", { name: "Declared total" })).toBeDisabled();
    expect(
      JSON.parse(localStorage.getItem(`lm.money-out.doc-review.${TENANT}.${EVIDENCE}`) ?? "null"),
    ).toMatchObject({ header_id: "header-accepted", reviewed_run_id: "run-1" });
    failRegistration = false;
    fireEvent.click(screen.getByRole("button", { name: "Finish bill registration" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    const commands = (operation: string) =>
      requests
        .filter((request) => request.path.endsWith(`/commands/${operation}`))
        .map(
          (request) =>
            JSON.parse(String(request.init.body)) as {
              idempotency_key: string;
              payload: Record<string, unknown>;
            },
        );
    expect(commands("commercial.document.draft")).toHaveLength(1);
    expect(commands("extraction.review")).toHaveLength(1);
    const registrations = commands("payables.bill.register");
    expect(registrations).toHaveLength(2);
    expect(registrations[0]?.payload).toMatchObject({
      header_id: "header-accepted",
      evidence_id: EVIDENCE,
    });
    expect(registrations[0]).toEqual(registrations[1]);
  });

  it("pins the chosen payee bank account to the registered bill, and registers without one when none is chosen", async () => {
    runs = [
      run({
        suggestions: {
          vendor_reference: "PPS-208",
          vendor_invoice_date: "2026-10-01",
          declared_total: "1000.0000",
          currency: "INR",
        },
      }),
    ];
    mount();
    await screen.findByRole("option", { name: "Paper Supply" });
    expect(screen.getByRole("combobox", { name: /Payee bank account/ })).toBeDisabled();
    fireEvent.change(screen.getByRole("combobox", { name: "Vendor" }), {
      target: { value: "vendor-1" },
    });
    expect(screen.getByRole("combobox", { name: /Payee bank account/ })).toBeEnabled();
    await userEvent.click(screen.getByRole("combobox", { name: /Payee bank account/ }));
    await userEvent.click(await screen.findByText("Main account, ****7890, INR"));
    const confirm = screen.getByRole("button", { name: "Confirm details" });
    await waitFor(() => expect(confirm).toBeEnabled());
    fireEvent.click(confirm);
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    const registration = requests
      .filter((request) => request.path.endsWith("/commands/payables.bill.register"))
      .map(
        (request) => JSON.parse(String(request.init.body)) as { payload: Record<string, unknown> },
      );
    expect(registration).toHaveLength(1);
    expect(registration[0]?.payload).toMatchObject({ beneficiary_id: "ben-1" });
  });

  it("leaves the payee unset when the bill is confirmed without choosing one", async () => {
    runs = [
      run({
        suggestions: {
          vendor_reference: "PPS-209",
          vendor_invoice_date: "2026-10-01",
          declared_total: "1000.0000",
          currency: "INR",
        },
      }),
    ];
    mount();
    await screen.findByRole("option", { name: "Paper Supply" });
    fireEvent.change(screen.getByRole("combobox", { name: "Vendor" }), {
      target: { value: "vendor-1" },
    });
    const confirm = screen.getByRole("button", { name: "Confirm details" });
    await waitFor(() => expect(confirm).toBeEnabled());
    fireEvent.click(confirm);
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    const registration = requests
      .filter((request) => request.path.endsWith("/commands/payables.bill.register"))
      .map(
        (request) => JSON.parse(String(request.init.body)) as { payload: Record<string, unknown> },
      );
    expect(registration[0]?.payload).toMatchObject({ beneficiary_id: null });
  });
});
