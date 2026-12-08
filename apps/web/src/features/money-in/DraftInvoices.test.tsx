//! Drafts as rows of the invoice list: they reopen in the editor, show their
//! lines' total as the server's text, and are discarded only after a yes.

import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, mount, page, receipt, serve } from "../lists/testTransport";
import { IncomingPage } from "./IncomingPage";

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
  display_status: "DRAFT",
  outstanding_amount: null,
  bill_id: null,
};

beforeEach(() => window.history.replaceState({}, "", "/app/money/incoming"));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

function world(discard?: Response) {
  return serve((call) => {
    if (call.name === "commercial/list_with_status") return page([DRAFT]);
    if (call.name === "commercial/status_totals") return data({ items: [] });
    if (call.name === "commercial.document.discard") return discard?.clone();
    return undefined;
  });
}

it("shows a draft with customer, reference, date and total, reopening the draft", async () => {
  world();
  mount(<IncomingPage />);
  const link = await screen.findByRole("link", { name: /Harbour Cafe/ });
  expect(link).toHaveAttribute(
    "href",
    "/app/money/invoices/11111111-1111-4111-8111-111111111111/edit",
  );
  expect(link).toHaveTextContent("DRAFT-0007");
  expect(link).toHaveTextContent("Nov 2");
  expect(link).toHaveTextContent("$1,250.50");
  expect(link).toHaveTextContent("Draft");
});

it("discards a draft only after confirmation, sending the row version", async () => {
  const server = world(receipt("SUCCEEDED"));
  mount(<IncomingPage />);
  await userEvent.click(await screen.findByRole("button", { name: "Discard draft DRAFT-0007" }));
  expect(
    await screen.findByRole("dialog", { name: "Permanently discard this draft?" }),
  ).toBeInTheDocument();
  expect(server.commands()).toHaveLength(0);
  await userEvent.click(screen.getByRole("button", { name: "Discard draft" }));
  await waitFor(() => expect(server.commands()).toHaveLength(1));
  expect(server.commands()[0]!.body!.payload).toMatchObject({
    expected_version: 3,
    header_id: DRAFT.header_id,
  });
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
});

it("keeps the draft and shows why when discarding is denied", async () => {
  world(receipt("DENIED", { error_reason: "document_not_draft:ISSUED" }));
  mount(<IncomingPage />);
  await userEvent.click(await screen.findByRole("button", { name: "Discard draft DRAFT-0007" }));
  await userEvent.click(await screen.findByRole("button", { name: "Discard draft" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("document_not_draft:ISSUED");
  expect(screen.getByRole("dialog")).toBeInTheDocument();
});
