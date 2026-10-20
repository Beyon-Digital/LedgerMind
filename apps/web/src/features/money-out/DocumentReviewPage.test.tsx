import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { workspaceKeys } from "../../lib/query";
import { DocumentReviewPage } from "./DocumentReviewPage";
import type { EvidenceObject, ExtractionRun } from "./api";

const TENANT = "tenant-document-review";
const EVIDENCE = "evidence-document-review";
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
let jobError: number | null;
let sourceError: number | null;
let jobState: "QUEUED" | "SUCCEEDED";
let failRegistration: boolean;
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
  object = evidence();
  runs = [run()];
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
      if (path.endsWith("/context/get_entity_profile")) return read({ functional_currency: "INR" });
      if (path.endsWith("/evidence/get_object")) return read(object);
      if (path.endsWith("/evidence/list_extraction_runs")) return read({ runs, next_cursor: null });
      if (path.endsWith("/commercial/list_contacts"))
        return read({
          items: [{ party_id: "vendor-1", name: "Paper Supply", kind: "VENDOR" }],
          next_cursor: null,
        });
      if (path.endsWith("/treasury/list_cash_accounts")) return read({ cash_accounts: [] });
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
      if (path.endsWith("/commands/commercial.document.draft"))
        return json({ receipt: { result: { header_id: "header-accepted" } }, effects: [] });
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
  const view = render(
    <QueryClientProvider client={client}>
      <DocumentReviewPage evidenceId={EVIDENCE} />
    </QueryClientProvider>,
  );
  return { ...view, client };
}

describe("document review against the shared REST transport", () => {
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
    expect(screen.queryByText("Bill details")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Confirm details" })).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Vendor reference" })).not.toBeInTheDocument();
  });

  it("keeps a general document as evidence rather than offering bill creation", async () => {
    object = evidence("OTHER");
    mount();
    expect(await screen.findByText("Document saved")).toBeVisible();
    expect(screen.getByText(/This document type does not/)).toHaveTextContent(
      "does not create a supplier bill",
    );
    expect(await screen.findByText("Source document text")).toBeVisible();
    expect(screen.getByRole("button", { name: "Open Documents" })).toBeEnabled();
    expect(screen.queryByText("Bill details")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Confirm details" })).not.toBeInTheDocument();
  });

  it("keeps review usable when downloading the original returns 404 and offers a real retry", async () => {
    object = { ...evidence(), source_media_object_id: "media-1" };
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
});
