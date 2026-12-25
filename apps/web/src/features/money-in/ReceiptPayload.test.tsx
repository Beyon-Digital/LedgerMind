//! What "Receive payment" sends, to the byte. Recorded from the form before it
//! was rebuilt on the kit.

import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import {
  data,
  done,
  json,
  mount,
  page,
  receipt,
  serve,
  type Call,
  TENANT,
} from "../lists/testTransport";
import { ReceiptPage } from "./ReceiptPage";

type User = ReturnType<typeof userEvent.setup>;
const item = (over: Record<string, unknown> = {}) => ({
  open_item_id: "oi-1",
  origin_header_id: "h1",
  document_number: "INV-7",
  party_id: "c1",
  book_id: "book-2",
  currency: "INR",
  original_amount: "99999999999999999999.1234",
  allocated_total: "0.0000",
  open_amount: "99999999999999999999.1234",
  due_date: "2026-12-31",
  lifecycle: "OPEN",
  dispute_state: "NONE",
  ...over,
});

beforeEach(() => window.history.replaceState({}, "", "/app/money/receipts/new"));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

function world(extra: (call: Call) => Response | undefined = () => undefined) {
  return serve((call) => {
    const own = extra(call);
    if (own) return own;
    if (call.name.endsWith("list_open_items"))
      return page([
        item(),
        item({
          open_item_id: "oi-2",
          document_number: "INV-8",
          origin_header_id: "h2",
          open_amount: "250.5000",
          currency: "USD",
        }),
      ]);
    if (call.name.endsWith("get_open_item")) return data(item());
    if (call.name === "commercial/list_contacts")
      return page([{ id: "c1", party_id: "c1", name: "Orbit Traders" }]);
    if (call.name === "core/accounts")
      return page([
        {
          id: "a1",
          account_number: "1000",
          account_name: "Bank",
          account_type: "ASSET",
          balance: "0.0000",
          is_active: true,
        },
      ]);
    if (call.name === "payments.receipt.record") return done({ settlement_id: "s1" });
    return undefined;
  });
}

// How a person works the form. Only these may follow the screen as it changes.
async function chooseInvoice(user: User, number: string) {
  await user.click(await screen.findByRole("combobox", { name: /^Invoice/ }));
  await user.click(await screen.findByRole("option", { name: new RegExp(number) }));
}
async function chooseAccount(user: User) {
  await user.click(screen.getByRole("combobox", { name: /^Received into/ }));
  await user.click(await screen.findByRole("option", { name: /Bank/ }));
}
const setDate = async (user: User, iso: string) => {
  const date = screen.getByRole("textbox", { name: /^Payment date/ });
  await user.clear(date);
  await user.type(date, iso);
};

describe("what Receive payment sends", () => {
  it("settles the invoice in the address with what is owed", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<ReceiptPage tenant={TENANT} openItemId="oi-1" />);
    const amount = await screen.findByLabelText(/^Amount received/);
    await waitFor(() => expect(amount).toHaveValue("99999999999999999999.1234"));
    await user.type(screen.getByLabelText(/^Reference/), " NEFT 22 ");
    await chooseAccount(user);
    await user.click(screen.getByRole("button", { name: "More details" }));
    await setDate(user, "2026-12-20");
    await user.click(screen.getByRole("button", { name: "Receive payment" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/receipts/s1"));
    expect(server.commands("payments.receipt.record").map((c) => JSON.stringify(c.body!.payload)))
      .toMatchInlineSnapshot(`
      [
        "{"source_ref":"NEFT 22","amount":"99999999999999999999.1234","currency":"INR","party_id":"c1","book_id":"book-2","funding_account_id":"a1","accounting_date":"2026-12-20","channel":"MANUAL","evidence_id":null,"provider_source":null,"beneficiary_id":null,"targets":[{"open_item_id":"oi-1","amount":"99999999999999999999.1234"}]}",
      ]
    `);
  });

  it("takes part of another invoice, in its own currency", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<ReceiptPage tenant={TENANT} />);
    await chooseInvoice(user, "INV-8");
    const amount = screen.getByLabelText(/^Amount received/);
    await waitFor(() => expect(amount).toHaveValue("250.5000"));
    await user.clear(amount);
    await user.type(amount, "100.5");
    await user.type(screen.getByLabelText(/^Reference/), "R-2");
    await chooseAccount(user);
    await user.click(screen.getByRole("button", { name: "More details" }));
    await setDate(user, "2026-12-21");
    await user.click(screen.getByRole("button", { name: "Receive payment" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/receipts/s1"));
    expect(server.commands("payments.receipt.record").map((c) => JSON.stringify(c.body!.payload)))
      .toMatchInlineSnapshot(`
      [
        "{"source_ref":"R-2","amount":"100.5","currency":"USD","party_id":"c1","book_id":"book-2","funding_account_id":"a1","accounting_date":"2026-12-21","channel":"MANUAL","evidence_id":null,"provider_source":null,"beneficiary_id":null,"targets":[{"open_item_id":"oi-2","amount":"100.5"}]}",
      ]
    `);
  });

  it("says why it was refused and stays", async () => {
    world((call) =>
      call.name === "payments.receipt.record"
        ? receipt("DENIED", { error_reason: "The period is closed." })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<ReceiptPage tenant={TENANT} openItemId="oi-1" />);
    await user.type(await screen.findByLabelText(/^Reference/), "R-3");
    await chooseAccount(user);
    await user.click(screen.getByRole("button", { name: "Receive payment" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The period is closed.");
    expect(window.location.pathname).toBe("/app/money/receipts/new");
  });

  async function receive(user: User) {
    await user.type(await screen.findByLabelText(/^Reference/), "R-9");
    await chooseAccount(user);
    await user.click(screen.getByRole("button", { name: "Receive payment" }));
  }
  const keyOf = (call: Call) => call.body!.idempotency_key;

  it("records two equal payments as two, and one sent again after a lost answer as one", async () => {
    let lost = true;
    const server = world((call) =>
      call.name === "payments.receipt.record" && lost
        ? json({ error: { message: "gateway" } }, 502)
        : undefined,
    );
    const user = userEvent.setup();
    mount(<ReceiptPage tenant={TENANT} openItemId="oi-1" />);
    await receive(user);
    await screen.findByRole("alert");
    lost = false;
    await user.click(screen.getByRole("button", { name: "Receive payment" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/receipts/s1"));
    const first = server.commands("payments.receipt.record");
    expect(new Set(first.map(keyOf)).size).toBe(1);

    cleanup();
    window.history.replaceState({}, "", "/app/money/receipts/new");
    mount(<ReceiptPage tenant={TENANT} openItemId="oi-1" />);
    await receive(user);
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/receipts/s1"));
    const again = server.commands("payments.receipt.record").at(-1)!;
    expect(again.body!.payload).toEqual(first[0]!.body!.payload);
    expect(keyOf(again)).not.toBe(keyOf(first[0]!));
  });
});
