import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { DraftInvoices } from "./DraftInvoices";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

const DRAFT = {
  header_id: "11111111-1111-4111-8111-111111111111",
  document_kind: "INVOICE",
  status: "DRAFT",
  document_number: null,
  temporary_ref: "DRAFT-0007",
  party_id: "p1",
  party_name: "Harbour Cafe",
  currency: "USD",
  issue_date: null,
  due_date: null,
  gross_total: "0.0000",
  lines_gross_total: "1250.5000",
  memo: "",
  created_at: "2026-11-02T12:00:00Z",
  row_version: 3,
};

let client: QueryClient;
let requests: URL[];
let bodies: Record<string, unknown>[];
let handler: (url: URL) => Response;

beforeEach(() => {
  requests = [];
  bodies = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "drafts-tenant",
    fetchImpl: vi.fn(async (input, init) => {
      const url = new URL(String(input));
      requests.push(url);
      if (typeof init?.body === "string") bodies.push(JSON.parse(init.body));
      return handler(url);
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  window.history.pushState({}, "", "/app/money/incoming");
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

const view = () =>
  render(
    <QueryClientProvider client={client}>
      <DraftInvoices />
    </QueryClientProvider>,
  );

it("lists draft invoices with customer, reference, date and total, each reopening the draft", async () => {
  handler = () => json({ ok: true, data: { items: [DRAFT], next_cursor: null } });
  view();
  expect(screen.getByRole("status", { name: "Loading drafts" })).toBeInTheDocument();

  const link = await screen.findByRole("link", { name: /Harbour Cafe/ });
  expect(link).toHaveAttribute(
    "href",
    "/app/money/invoices/11111111-1111-4111-8111-111111111111/edit",
  );
  expect(link).toHaveTextContent("DRAFT-0007");
  expect(link).toHaveTextContent("Nov 2, 2026");
  expect(link).toHaveTextContent("USD 1250.5000");
  expect(requests[0]!.pathname).toBe("/api/v2/finance/reads/commercial/list_headers");
  expect(requests[0]!.searchParams.get("kind")).toBe("INVOICE");
  expect(requests[0]!.searchParams.get("status")).toBe("DRAFT");
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
});

it("pages by cursor with Show more", async () => {
  const second = { ...DRAFT, header_id: "22222222-2222-4222-8222-222222222222", party_name: null };
  handler = (url) =>
    json({
      ok: true,
      data: url.searchParams.get("cursor")
        ? { items: [second], next_cursor: null }
        : { items: [DRAFT], next_cursor: "cursor-2" },
    });
  view();
  await screen.findByRole("link", { name: /Harbour Cafe/ });
  await userEvent.click(screen.getByRole("button", { name: "Show more" }));

  expect(await screen.findByRole("link", { name: /No customer yet/ })).toBeInTheDocument();
  const listCalls = requests.filter((u) => u.pathname.endsWith("/list_headers"));
  expect(listCalls[1]!.searchParams.get("cursor")).toBe("cursor-2");
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
});

it("shows one sentence and the New invoice action when there are no drafts", async () => {
  handler = () => json({ ok: true, data: { items: [], next_cursor: null } });
  view();
  expect(await screen.findByText(/no draft invoices/i)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "New invoice" }));
  expect(window.location.pathname).toBe("/app/money/invoices/new");
});

it("shows an inline error with a retry that recovers", async () => {
  let fail = true;
  handler = () =>
    fail
      ? json({ error: { message: "The drafts service is unavailable." } }, 500)
      : json({ ok: true, data: { items: [DRAFT], next_cursor: null } });
  view();
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t load your drafts.");
  expect(screen.queryByRole("link")).toBeNull();

  fail = false;
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(screen.getByRole("link", { name: /Harbour Cafe/ })).toBeVisible());
  expect(screen.queryByRole("alert")).toBeNull();
});

const receipt = (state: string, extra: Record<string, unknown> = {}) =>
  json({
    ok: true,
    operation: "commercial.document.discard",
    replayed: false,
    state,
    receipt: { state, ...extra },
    effects: [],
  });

it("discards a draft only after confirmation, sending the row version", async () => {
  handler = (url) =>
    url.pathname.endsWith("/commercial.document.discard")
      ? receipt("SUCCEEDED")
      : json({ ok: true, data: { items: [DRAFT], next_cursor: null } });
  view();
  await screen.findByRole("link", { name: /Harbour Cafe/ });
  await userEvent.click(screen.getByRole("button", { name: "Discard draft DRAFT-0007" }));
  expect(
    await screen.findByRole("dialog", { name: "Permanently discard this draft?" }),
  ).toBeInTheDocument();
  expect(bodies).toHaveLength(0);
  await userEvent.click(screen.getByRole("button", { name: "Discard draft" }));
  await waitFor(() => expect(bodies).toHaveLength(1));
  expect((bodies[0]!.payload as Record<string, unknown>).expected_version).toBe(3);
  expect((bodies[0]!.payload as Record<string, unknown>).header_id).toBe(DRAFT.header_id);
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
});

it("keeps the draft and shows why when discarding is denied", async () => {
  handler = (url) =>
    url.pathname.endsWith("/commercial.document.discard")
      ? receipt("DENIED", { error_reason: "document_not_draft:ISSUED" })
      : json({ ok: true, data: { items: [DRAFT], next_cursor: null } });
  view();
  await screen.findByRole("link", { name: /Harbour Cafe/ });
  await userEvent.click(screen.getByRole("button", { name: "Discard draft DRAFT-0007" }));
  await userEvent.click(await screen.findByRole("button", { name: "Discard draft" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("document_not_draft:ISSUED");
  expect(screen.getByRole("dialog")).toBeInTheDocument();
});
