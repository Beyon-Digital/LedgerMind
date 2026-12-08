//! "Save and approve": who is offered it, what runs, and where it stops.

import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, receipt, serve, type Call } from "../lists/testTransport";
import { BillNewPage } from "./BillNewPage";

beforeEach(() => window.history.replaceState({}, "", "/app/money/bills/new"));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

const ALL = ["bill:draft", "bill:approve", "bill:post"];

function world(granted: string[], extra: (call: Call) => Response | undefined = () => undefined) {
  let lifecycle = "RECEIVED";
  const server = serve((call) => {
    const own = extra(call);
    if (own) return own;
    if (call.url.pathname === "/api/v2/finance/capabilities")
      return json({ scope: { granted_capabilities: granted } });
    if (call.name === "commercial/search_parties")
      return page([{ party_id: "v-1", display_name: "Acme Supplies", email: null }]);
    if (call.name === "commercial.document.draft") return done({ header_id: "hdr-1" });
    if (call.name === "payables.bill.register")
      return done({ bill: { bill_id: "bill-1", duplicate_state: "NONE" }, created: true });
    if (call.name === "payables/get_bill")
      return data({
        bill: {
          bill_id: "bill-1",
          header_id: "hdr-1",
          book_id: "book-1",
          lifecycle,
          duplicate_state: "NONE",
          planned_accounting_date: null,
        },
        events: [],
      });
    if (call.name === "commercial/get_header") return data({ row_version: 2 });
    if (call.name === "payables.bill.submit") {
      lifecycle = "SUBMITTED";
      return done();
    }
    if (call.name === "payables.bill.decide") {
      lifecycle = "APPROVED";
      return done();
    }
    if (call.name === "payables.bill.post") {
      lifecycle = "POSTED";
      return done();
    }
    return undefined;
  });
  return server;
}

async function fill(user: ReturnType<typeof userEvent.setup>) {
  await waitFor(() => expect(screen.getByRole("button", { name: "Save" })).toBeEnabled());
  await user.click(screen.getByRole("combobox", { name: /Vendor$|Vendor \(required\)/ }));
  await user.click(await screen.findByRole("option", { name: /Acme/ }));
  await user.type(screen.getByLabelText(/Vendor invoice number/), "INV-9");
  fireEvent.change(screen.getByLabelText(/Invoice date/), { target: { value: "2026-11-10" } });
  const line = within(screen.getByRole("group", { name: "Line 1" }));
  await user.type(line.getByLabelText(/Description/), "Paper");
  await user.type(line.getByLabelText(/Unit price/), "12.50");
}

const steps = (server: ReturnType<typeof world>) => server.commands().map((c) => c.name);

describe("Save and approve", () => {
  it("is not offered to someone who cannot do every step", async () => {
    world(["bill:draft", "bill:post"]);
    mount(<BillNewPage />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save" })).toBeEnabled());
    expect(screen.queryByRole("button", { name: "Save and approve" })).toBeNull();
  });

  it("runs the existing commands in order with the bill date", async () => {
    const server = world(ALL);
    const user = userEvent.setup();
    mount(<BillNewPage />);
    await fill(user);
    await user.click(await screen.findByRole("button", { name: "Save and approve" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1/approved"));
    expect(steps(server)).toEqual([
      "commercial.document.draft",
      "payables.bill.register",
      "payables.bill.submit",
      "payables.bill.decide",
      "payables.bill.post",
    ]);
    expect(server.commands("payables.bill.submit")[0]!.body!.payload).toEqual({
      bill_id: "bill-1",
      accounting_date: "2026-11-10",
    });
    expect(server.commands("payables.bill.post")[0]!.body!.payload).toMatchObject({
      accounting_date: "2026-11-10",
      expected_version: 2,
    });
  });

  it("stops where another person is needed, says so, and a retry repeats nothing", async () => {
    const server = world(ALL, (call) =>
      call.name === "payables.bill.decide"
        ? receipt("DENIED", { error_code: "FORBIDDEN", error_reason: "self_approval" })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<BillNewPage />);
    await fill(user);
    await user.click(await screen.findByRole("button", { name: "Save and approve" }));
    expect(
      await screen.findByText("Saved and sent for approval. Another person has to approve it."),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Open the bill" })).toBeVisible();
    expect(screen.getByLabelText(/Vendor invoice number/)).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(server.commands("payables.bill.decide")).toHaveLength(2));
    // The saved bill is never drafted, registered or submitted again.
    expect(server.commands("commercial.document.draft")).toHaveLength(1);
    expect(server.commands("payables.bill.register")).toHaveLength(1);
    expect(server.commands("payables.bill.submit")).toHaveLength(1);
    expect(server.commands("payables.bill.post")).toHaveLength(0);
  });

  it("keeps a step's key when its outcome is unknown", async () => {
    let posts = 0;
    const server = world(ALL, (call) => {
      if (call.name !== "payables.bill.post") return undefined;
      posts += 1;
      return posts <= 2 ? json({ error: { message: "gateway" } }, 502) : undefined;
    });
    const user = userEvent.setup();
    mount(<BillNewPage />);
    await fill(user);
    await user.click(await screen.findByRole("button", { name: "Save and approve" }));
    expect(await screen.findByText(/^Approved, not posted\./)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1/approved"));
    const keys = server.commands("payables.bill.post").map((c) => c.body!.idempotency_key);
    expect(new Set(keys).size).toBe(1);
  });
});
