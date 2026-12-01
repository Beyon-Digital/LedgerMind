import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";
import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { workspaceKeys } from "../../lib/query";
import { UploadPage } from "./UploadPage";

const TENANT = "upload-tenant";
const json = (data: unknown) =>
  new Response(JSON.stringify(data), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
let client: QueryClient;
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

it("reuses the uploaded media and complete registration after lost responses and a primary book change", async () => {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  const registrations: string[] = [];
  let uploads = 0;
  let connected = false;
  let bookReads = 0;
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init = {}) => {
      const path = new URL(String(input)).pathname;
      if (path.endsWith("/context/active_primary_book")) {
        bookReads += 1;
        return json({ ok: true, data: null });
      }
      if (path === "/api/v1/media") {
        uploads += 1;
        return json({
          object: {
            id: "11111111-1111-1111-1111-111111111111",
            bucket: "media",
            object_key: "source.pdf",
            checksum_sha256: "a".repeat(64),
            size_bytes: 12,
            original_filename: "invoice.pdf",
          },
        });
      }
      if (path.endsWith("/commands/evidence.register")) {
        registrations.push(String(init.body));
        if (!connected) throw new TypeError("Response lost");
        return json({ receipt: { result: { evidence_id: "evidence-accepted" } }, effects: [] });
      }
      if (path.includes("/outcomes/evidence.register/")) return json({ found: false });
      if (path.endsWith("/commands/evidence.extract"))
        return json({ receipt: { result: { job_id: "job" } }, effects: [] });
      throw new Error(`Unexpected transport call: ${path}`);
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const view = render(
    <QueryClientProvider client={client}>
      <UploadPage />
    </QueryClientProvider>,
  );
  await waitFor(() => expect(bookReads).toBeGreaterThan(0));
  // Nothing about the book is shown: the page only asks for the file, its type and consent.
  expect(screen.queryByText(/Recording to|No active book/)).toBeNull();
  expect(screen.getByLabelText("Send extracted text to your AI provider")).not.toBeChecked();
  expect(screen.queryByText(/document automation is on/)).toBeNull();
  fireEvent.change(view.container.querySelector('input[type="file"]')!, {
    target: { files: [new File(["source"], "invoice.pdf", { type: "application/pdf" })] },
  });
  fireEvent.click(screen.getByRole("button", { name: "Upload and extract details" }));
  await screen.findByRole("alert");
  expect(registrations).toHaveLength(2);
  await act(async () =>
    client.setQueryData(workspaceKeys.financeBook(TENANT), "book-resolved-later"),
  );
  connected = true;
  fireEvent.click(screen.getByRole("button", { name: "Upload and extract details" }));
  await waitFor(() =>
    expect(window.location.pathname).toBe("/app/money/documents/evidence-accepted"),
  );
  expect(uploads).toBe(1);
  expect(registrations).toHaveLength(3);
  expect(new Set(registrations).size).toBe(1);
  expect(JSON.parse(registrations[2]!).payload).toMatchObject({
    book_id: null,
    document_type: "SUPPLIER_BILL",
  });
});
