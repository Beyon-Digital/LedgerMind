import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { IncomingPage } from "../money-in/IncomingPage";
import { BillsPage } from "../money-out/BillsPage";
import { ItemsPage } from "../items/ItemsPage";
import { AllContactsPage } from "./AllContactsPage";
import { CreditNotesPage } from "./CreditNotesPage";
import { PaymentsReceivedPage } from "./PaymentsReceivedPage";
import { QuotesPage } from "./QuotesPage";
import { data, done, json, mount, page, receipt, serve } from "./testTransport";

const at = (address: string) => window.history.replaceState({}, "", address);

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  at("/");
});

function doc(over: Record<string, unknown> = {}) {
  return {
    header_id: "h1",
    document_kind: "INVOICE",
    status: "ISSUED",
    document_number: "INV-7",
    temporary_ref: "DRAFT-1",
    party_id: "p1",
    party_name: "Orbit Traders",
    currency: "INR",
    issue_date: "2026-11-01",
    due_date: "2026-11-10",
    gross_total: "99999999999999999999.1234",
    lines_gross_total: "99999999999999999999.1234",
    memo: "",
    created_at: "2026-11-01T00:00:00Z",
    row_version: 1,
    display_status: "OVERDUE",
    outstanding_amount: "99999999999999999999.0001",
    bill_id: null,
    ...over,
  };
}

const TOTALS = [
  { currency: "INR", bucket: "OVERDUE", count: 1, total: "99999999999999999999.0001" },
  { currency: "USD", bucket: "OVERDUE", count: 2, total: "10.5000" },
  { currency: "INR", bucket: "PAID", count: 3, total: "30.0000" },
];

describe("the invoice list", () => {
  function world(rows: unknown[] = [doc()]) {
    return serve((call) => {
      if (call.name === "commercial/status_totals") return data({ items: TOTALS });
      if (call.name === "commercial/list_with_status") {
        return call.url.searchParams.get("cursor")
          ? page([doc({ header_id: "h2", party_name: "Second Co" })])
          : page(rows, rows.length ? "next" : null);
      }
      return undefined;
    });
  }

  it("shows totals per currency as the server's text, never added together", async () => {
    at("/app/money/incoming");
    world();
    mount(<IncomingPage />);
    const tile = await screen.findByRole("button", { name: /Overdue · 3/ });
    expect(tile).toHaveTextContent("₹9,99,99,99,99,99,99,99,99,999.0001");
    expect(tile).toHaveTextContent("$10.50");
    const link = await screen.findByRole("link", { name: "Orbit Traders" });
    const row = link.closest("tr");
    expect(row).toHaveTextContent("₹9,99,99,99,99,99,99,99,99,999.0001");
    expect(row).toHaveTextContent("of ₹9,99,99,99,99,99,99,99,99,999.1234");
    expect(row).toHaveTextContent("Overdue");
    expect(row).toHaveTextContent("INV-7");
    expect(link).toHaveAttribute("href", "/app/money/invoices/h1");
    expect(screen.getByRole("link", { name: "Receive payment for INV-7" })).toHaveAttribute(
      "href",
      "/app/money/receipts/new?invoice=h1",
    );
    // Only the statuses that have something are offered.
    expect(screen.getAllByRole("tab").map((t) => t.textContent)).toEqual([
      "All",
      "Overdue",
      "Paid",
    ]);
  });

  it("filters from a total, searches on the server and pages by cursor", async () => {
    at("/app/money/incoming");
    const server = world();
    mount(<IncomingPage />);
    await userEvent.click(await screen.findByRole("button", { name: /Overdue · 3/ }));
    expect(window.location.search).toBe("?status=OVERDUE");
    await waitFor(() =>
      expect(
        server.reads("commercial/list_with_status").at(-1)!.url.searchParams.get("bucket"),
      ).toBe("OVERDUE"),
    );
    await userEvent.type(screen.getByRole("searchbox", { name: "Search invoices" }), "orb");
    await waitFor(() =>
      expect(server.reads("commercial/list_with_status").at(-1)!.url.searchParams.get("q")).toBe(
        "orb",
      ),
    );
    await userEvent.click(await screen.findByRole("button", { name: "Show more" }));
    expect(await screen.findByRole("link", { name: /Second Co/ })).toBeVisible();
  });

  it("is ordered by the server, from the first page, keeping the rows meanwhile", async () => {
    at("/app/money/incoming");
    const server = world();
    const user = userEvent.setup();
    mount(<IncomingPage />);
    await user.click(await screen.findByRole("button", { name: "Show more" }));
    await screen.findByRole("link", { name: /Second Co/ });
    const heading = screen.getByRole("columnheader", { name: "Due" });
    await user.click(within(heading).getByRole("button"));
    expect(screen.getByRole("link", { name: "Orbit Traders" })).toBeVisible();
    const asked = () => server.reads("commercial/list_with_status").at(-1)!.url.searchParams;
    await waitFor(() => expect(asked().get("sort")).toBe("due"));
    const first = asked().get("direction");
    expect(asked().get("cursor")).toBeNull();
    await user.click(within(heading).getByRole("button"));
    await waitFor(() => expect(asked().get("direction")).not.toBe(first));
    // Back to the list's own order, and the next page goes with it.
    await user.click(within(heading).getByRole("button"));
    expect(heading).toHaveAttribute("aria-sort", "none");
    await user.click(await screen.findByRole("button", { name: "Show more" }));
    expect(asked().get("sort")).toBeNull();
  });

  it("has one action when empty", async () => {
    at("/app/money/incoming");
    serve((call) =>
      call.name === "commercial/status_totals"
        ? data({ items: [] })
        : call.name === "commercial/list_with_status"
          ? page([])
          : undefined,
    );
    mount(<IncomingPage />);
    expect(await screen.findByText("No invoices yet.")).toBeVisible();
    expect(screen.queryByRole("tab")).toBeNull();
  });

  it("says why it could not load, and retries", async () => {
    at("/app/money/incoming");
    let fail = true;
    serve((call) => {
      if (call.name === "commercial/status_totals") return data({ items: [] });
      if (call.name === "commercial/list_with_status")
        return fail ? json({ error: { message: "down" } }, 500) : page([doc()]);
      return undefined;
    });
    mount(<IncomingPage />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load invoices.");
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("link", { name: /Orbit Traders/ })).toBeVisible();
  });
});

describe("the bill list", () => {
  it("flags a possible duplicate and opens the screen the bill's state calls for", async () => {
    at("/app/money/bills");
    serve((call) => {
      if (call.name === "commercial/status_totals") return data({ items: [] });
      if (call.name === "commercial/list_with_status")
        return page([
          doc({
            header_id: "a",
            bill_id: "b-dup",
            status: "DRAFT",
            display_status: "DRAFT",
            outstanding_amount: null,
            party_name: "Dup Vendor",
          }),
          doc({ header_id: "b", bill_id: "b-posted", party_name: "Posted Vendor" }),
        ]);
      if (call.name === "payables/list_bills")
        return page([
          {
            bill_id: "b-dup",
            vendor_reference: "VR-1",
            vendor_invoice_date: "2026-11-02",
            duplicate_state: "SUSPECT",
            lifecycle: "RECEIVED",
          },
          {
            bill_id: "b-posted",
            vendor_reference: "VR-2",
            vendor_invoice_date: "2026-11-02",
            duplicate_state: "NONE",
            lifecycle: "POSTED",
          },
        ]);
      return undefined;
    });
    mount(<BillsPage />);
    const dup = await screen.findByRole("link", { name: /Dup Vendor/ });
    await waitFor(() => expect(dup.closest("tr")).toHaveTextContent("Possible duplicate"));
    expect(dup.closest("tr")).toHaveTextContent("VR-1");
    expect(dup).toHaveAttribute("href", "/app/money/bills/b-dup/duplicate");
    expect(screen.getByRole("link", { name: /Posted Vendor/ })).toHaveAttribute(
      "href",
      "/app/money/bills/b-posted/approved",
    );
    expect(screen.getByRole("link", { name: "Add a bill document" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "New bill" }));
    expect(window.location.pathname).toBe("/app/money/bills/new");
  });
});

describe("many documents at once", () => {
  const select = async (user: ReturnType<typeof userEvent.setup>, list: string) =>
    user.click(await screen.findByRole("checkbox", { name: `Select all ${list}` }));

  it("approves and posts bills only at that step, a command each, and words a refusal", async () => {
    at("/app/money/bills");
    const bill = (id: string, lifecycle: string, over: Record<string, unknown> = {}) => ({
      bill_id: id,
      header_id: `h-${id}`,
      vendor_reference: `VR-${id}`,
      vendor_invoice_date: "2026-11-02",
      duplicate_state: "NONE",
      lifecycle,
      book_id: "book-1",
      planned_accounting_date: "2026-11-03",
      ...over,
    });
    const row = (id: string) =>
      doc({
        header_id: `h-${id}`,
        bill_id: id,
        document_kind: "BILL",
        status: "DRAFT",
        display_status: "AWAITING_APPROVAL",
        outstanding_amount: null,
        party_name: `Vendor ${id}`,
        row_version: 4,
      });
    const server = serve((call) => {
      if (call.name === "commercial/status_totals") return data({ items: [] });
      if (call.name === "commercial/list_with_status") return page([row("1"), row("2"), row("3")]);
      if (call.name === "payables/list_bills")
        return page([bill("1", "SUBMITTED"), bill("2", "SUBMITTED"), bill("3", "APPROVED")]);
      if (call.name === "payables.bill.decide")
        return call.body!.payload!.bill_id === "2"
          ? receipt("DENIED", { error_reason: "self_approval_forbidden" })
          : done();
      if (call.name === "payables.bill.post") return done();
      return undefined;
    });
    const user = userEvent.setup();
    mount(<BillsPage />);
    await select(user, "bills");
    await user.click(await screen.findByRole("button", { name: "Approve 2" }));
    await user.click(
      within(screen.getByRole("dialog", { name: "Approve 2 bills?" })).getByRole("button", {
        name: "Approve",
      }),
    );
    const failed = await screen.findByRole("dialog", { name: "1 bill approved, 1 not" });
    expect(within(failed).getByRole("listitem")).toHaveTextContent(
      "Vendor 2 VR-2Another person has to approve it.",
    );
    await user.click(within(failed).getByRole("button", { name: "Done" }));

    await user.click(screen.getByRole("button", { name: "Post 1" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Post" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands().map((c) => [c.name, c.body!.payload])).toEqual([
      ["payables.bill.decide", { bill_id: "1", decision: "APPROVE", reason: null }],
      ["payables.bill.decide", { bill_id: "2", decision: "APPROVE", reason: null }],
      [
        "payables.bill.post",
        {
          bill_id: "3",
          header_id: "h-3",
          book_id: "book-1",
          accounting_date: "2026-11-03",
          expected_version: 4,
        },
      ],
    ]);
  });

  it("issues draft invoices at the version on screen, and discards them only as drafts", async () => {
    at("/app/money/incoming");
    const draft = doc({
      status: "DRAFT",
      display_status: "DRAFT",
      document_number: null,
      outstanding_amount: null,
      row_version: 6,
    });
    const server = serve((call) => {
      if (call.name === "commercial/status_totals") return data({ items: [] });
      if (call.name === "commercial/list_with_status")
        return page([draft, doc({ header_id: "h9", party_name: "Issued Co" })]);
      if (call.name === "commercial/get_header")
        return data({ header_id: "h1", book_id: "book-7", row_version: 9, kind: "INVOICE" });
      if (call.name === "commercial.document.issue") return done();
      return undefined;
    });
    const user = userEvent.setup();
    mount(<IncomingPage />);
    await select(user, "invoices");
    expect(screen.getByRole("button", { name: "Discard 1" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Issue 1" }));
    const dialog = within(screen.getByRole("dialog", { name: "Issue 1 invoice?" }));
    expect(
      dialog.getByText(
        "1 of the 2 selected. Dated today. An issued invoice can only be voided or credited.",
      ),
    ).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "Issue" }));
    await waitFor(() => expect(server.commands("commercial.document.issue")).toHaveLength(1));
    // Edited elsewhere since: the server refuses it, rather than issuing what was not seen.
    expect(server.commands()[0]!.body!.payload).toMatchObject({
      header_id: "h1",
      expected_version: 6,
      book_id: "book-7",
    });
  });
});

describe("payments and contacts", () => {
  it("lists payments received with exact amounts and marks a reversed one", async () => {
    const server = serve((call) =>
      call.name === "settlements/list_payments"
        ? page([
            {
              payment_id: "pay-1",
              direction: "RECEIVED",
              payment_date: "2026-11-05",
              party_id: "p1",
              party_name: "Orbit Traders",
              amount: "450.1000",
              currency: "INR",
              method: "BANK_TRANSFER",
              reference: null,
              status: "REVERSED",
            },
          ])
        : undefined,
    );
    mount(<PaymentsReceivedPage />);
    const row = await screen.findByRole("link", { name: /Orbit Traders/ });
    expect(row).toHaveTextContent("₹450.10");
    expect(row).toHaveTextContent("Bank transfer");
    expect(row).toHaveTextContent("Reversed");
    expect(server.reads("settlements/list_payments")[0]!.url.searchParams.get("direction")).toBe(
      "RECEIVED",
    );
  });

  it("shows what each contact owes and is owed, per currency", async () => {
    serve((call) =>
      call.name === "commercial/search_parties"
        ? page([
            {
              party_id: "v1",
              display_name: "Acme Supplies",
              roles: ["VENDOR"],
              status: "ACTIVE",
              email: null,
              balances: [
                { currency: "INR", receivable: "0.0000", payable: "120.5000" },
                { currency: "USD", receivable: "0.0000", payable: "3.0000" },
              ],
            },
          ])
        : undefined,
    );
    mount(<AllContactsPage />);
    const row = await screen.findByRole("link", { name: /Acme Supplies/ });
    expect(row).toHaveTextContent("You owe ₹120.50, You owe $3.00");
    expect(row).not.toHaveTextContent("Owes you");
    expect(row).toHaveAttribute("href", "/app/tools/vendors/v1");
  });
});

describe("+ New", () => {
  const empty = (call: { name: string }) =>
    call.name === "commercial/status_totals"
      ? data({ items: [] })
      : call.name === "commercial/list_with_status" || call.name === "commercial/list_catalog_items"
        ? page([])
        : undefined;

  it("opens the quote form from ?new=1", async () => {
    at("/app/sales/quotes?new=1");
    serve(empty);
    mount(<QuotesPage />);
    await waitFor(() => expect(window.location.pathname).toBe("/app/sales/quotes/new"));
  });

  it("asks which invoice to credit from ?new=1, and drops the mark", async () => {
    at("/app/sales/credit-notes?new=1");
    serve((call) =>
      call.name === "commercial/list_with_status" && call.url.searchParams.get("kind") === "INVOICE"
        ? page([doc()])
        : empty(call),
    );
    mount(<CreditNotesPage />);
    const dialog = await screen.findByRole("dialog", { name: "New credit note" });
    expect(window.location.search).toBe("");
    await userEvent.click(within(dialog).getByRole("combobox", { name: "Invoice to credit" }));
    await userEvent.click(await screen.findByRole("option", { name: /INV-7/ }));
    expect(window.location.pathname + window.location.search).toBe(
      "/app/money/invoices/h1?change=credit",
    );
  });

  it("opens the new item form from ?new=1", async () => {
    at("/app/tools/items?new=1");
    serve(empty);
    mount(<ItemsPage />);
    expect(await screen.findByRole("dialog")).toBeVisible();
    expect(window.location.search).toBe("");
  });
});
