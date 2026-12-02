import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { type FakeBackend, createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

function setup(backend: FakeBackend = createFakeBackend()) {
  const userId = backend.state.users[0]?.id as string;
  const view = renderApp({ backend, path: `/users/${userId}` });
  return { backend, userId, view };
}

const posts = (backend: FakeBackend) =>
  backend.calls.filter((c) => c.method === "POST" && c.path.endsWith("/credits"));

async function openAdjust() {
  await userEvent.click(await screen.findByRole("button", { name: "Grant or adjust credits" }));
  return screen.findByRole("dialog");
}

async function fill(dialog: HTMLElement, amount: string, memo: string) {
  const amountInput = within(dialog).getByRole("textbox", { name: /^amount in credits/i });
  const memoInput = within(dialog).getByRole("textbox", { name: /^memo/i });
  await userEvent.clear(amountInput);
  await userEvent.clear(memoInput);
  if (amount) await userEvent.type(amountInput, amount);
  if (memo) await userEvent.type(memoInput, memo);
}

/** Replace the credits read with fixed pages. Everything else is the fake backend. */
function serveLedger(backend: FakeBackend, pages: Record<string, unknown>) {
  const original = backend.handle;
  backend.handle = (method, target, body, bearer) => {
    const served = original(method, target, body, bearer);
    if (method !== "GET" || !/\/users\/[^/]+\/credits/.test(target)) return served;
    const cursor = new URL(target, "http://fake.local").searchParams.get("cursor") ?? "";
    return pages[cursor] ? { status: 200, body: pages[cursor] } : served;
  };
}

describe("user credits", () => {
  it("shows the balance and the recent ledger with signed amounts", async () => {
    setup();
    expect(await screen.findByRole("heading", { name: "Credits", level: 2 })).toBeInTheDocument();
    expect(await screen.findByText("100.00 credits")).toBeInTheDocument();
    const table = await screen.findByRole("table", { name: "Credit ledger" });
    for (const header of ["Kind", "When", "Amount", "Balance after", "Model", "Tokens", "Memo"]) {
      expect(within(table).getByRole("columnheader", { name: header })).toBeInTheDocument();
    }
    expect(within(table).getByText("Signup")).toBeInTheDocument();
    expect(within(table).getByText("+100.00")).toBeInTheDocument();
    expect(within(table).getByText("Welcome credits")).toBeInTheDocument();
  });

  it("renders debits with model and tokens, flags an unpriced one, and pages on demand", async () => {
    const backend = createFakeBackend();
    serveLedger(backend, {
      "": {
        balance: "97.250000",
        unit: "credits",
        enforced: false,
        recent: [
          {
            id: "e3",
            at: "2026-12-01T10:00:00+00:00",
            kind: "DEBIT",
            amount: "-2.750000",
            balance_after: "97.250000",
            run_id: "r1",
            model_id: "gpt-4o",
            prompt_tokens: 1200,
            completion_tokens: 340,
            priced: true,
            memo: null,
          },
          {
            id: "e2",
            at: "2026-12-01T09:00:00+00:00",
            kind: "DEBIT",
            amount: "0.000000",
            balance_after: "100.000000",
            model_id: "mock-1",
            prompt_tokens: 50,
            completion_tokens: 10,
            priced: false,
          },
        ],
        next_cursor: "c2",
      },
      c2: {
        balance: "97.250000",
        recent: [
          {
            id: "e1",
            at: "2026-11-30T09:00:00+00:00",
            kind: "REFUND",
            amount: "1.500000",
            balance_after: "100.000000",
            memo: "Duplicate run",
          },
        ],
        next_cursor: null,
      },
    });
    setup(backend);
    const table = await screen.findByRole("table", { name: "Credit ledger" });
    expect(await screen.findByText("97.25 credits")).toBeInTheDocument();
    expect(screen.getByText("Not enforced")).toBeInTheDocument();
    expect(within(table).getByText("-2.75")).toBeInTheDocument();
    expect(within(table).getByText("1,200 in · 340 out")).toBeInTheDocument();
    expect(within(table).getByText("50 in · 10 out · unpriced")).toBeInTheDocument();
    expect(within(table).queryByText("Duplicate run")).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Load more" }));
    expect(await within(table).findByText("Duplicate run")).toBeInTheDocument();
    expect(within(table).getByText("+1.50")).toBeInTheDocument();
    expect(backend.calls.some((c) => c.path.endsWith("/credits") && c.query.cursor === "c2")).toBe(
      true,
    );
    expect(screen.queryByRole("button", { name: "Load more" })).not.toBeInTheDocument();
  });

  it("shows an error with a way to retry when the ledger cannot be read", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    let fail = true;
    backend.handle = (method, target, body, bearer) =>
      fail && method === "GET" && /\/credits/.test(target)
        ? { status: 500, body: { error: { code: "INTERNAL", message: "Ledger is down." } } }
        : original(method, target, body, bearer);
    setup(backend);
    await expectMessage(screen, "Ledger is down.");
    expect(screen.getByRole("button", { name: "Grant or adjust credits" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    fail = false;
    await userEvent.click(screen.getAllByRole("button", { name: "Try again" })[0] as HTMLElement);
    expect(await screen.findByText("100.00 credits")).toBeInTheDocument();
  });
});

describe("grant or adjust credits", () => {
  it("refuses an empty memo, a non-decimal, too many decimals and zero, and sends nothing", async () => {
    const { backend } = setup();
    const dialog = await openAdjust();
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
    await expectMessage(within(dialog), "Enter an amount.");
    await expectMessage(within(dialog), "Enter a memo.");

    for (const [value, message] of [
      ["abc", "Use digits with an optional sign and decimal point, for example 50 or -12.5."],
      ["1e3", "Use digits with an optional sign and decimal point, for example 50 or -12.5."],
      ["1.1234567", "Use at most 6 decimal places."],
      ["0", "Amount cannot be zero."],
    ] as const) {
      await fill(dialog, value, "Goodwill");
      await expectMessage(within(dialog), message);
      await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
      expect(within(dialog).queryByRole("heading", { name: "Confirm credit change" })).toBeNull();
    }

    // A memo of spaces is empty.
    await fill(dialog, "5", "   ");
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
    await expectMessage(within(dialog), "Enter a memo.");
    expect(posts(backend)).toHaveLength(0);
  });

  it("confirms with the resulting balance, then grants and sends the amount as a string", async () => {
    const { backend } = setup();
    expect(await screen.findByText("100.00 credits")).toBeInTheDocument();
    const dialog = await openAdjust();
    await fill(dialog, "50.5", "Goodwill after outage");
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));

    const confirm = await screen.findByRole("dialog", { name: "Confirm credit change" });
    expect(within(confirm).getByText(/Grant 50\.50 credits to /)).toBeInTheDocument();
    expect(
      within(confirm).getByText(/The balance goes from 100\.00 to 150\.50 credits\./),
    ).toBeInTheDocument();
    expect(within(confirm).getByText("Memo: Goodwill after outage")).toBeInTheDocument();
    expect(posts(backend)).toHaveLength(0);

    // Back keeps what was typed.
    await userEvent.click(within(confirm).getByRole("button", { name: "Back" }));
    const again = await screen.findByRole("dialog", { name: "Grant or adjust credits" });
    expect(within(again).getByRole("textbox", { name: /^amount in credits/i })).toHaveValue("50.5");
    expect(within(again).getByRole("textbox", { name: /^memo/i })).toHaveValue(
      "Goodwill after outage",
    );
    await userEvent.click(within(again).getByRole("button", { name: "Review" }));
    const final = await screen.findByRole("dialog", { name: "Confirm credit change" });
    await userEvent.click(within(final).getByRole("button", { name: "Grant credits" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const call = posts(backend)[0];
    expect(call?.body).toEqual({ amount: "50.5", memo: "Goodwill after outage" });
    expect(typeof (call?.body as { amount: unknown }).amount).toBe("string");
    expect(await screen.findByText("150.50 credits")).toBeInTheDocument();
    const table = await screen.findByRole("table", { name: "Credit ledger" });
    expect(within(table).getByText("+50.50")).toBeInTheDocument();
    expect(within(table).getByText("Grant")).toBeInTheDocument();
    await expectMessage(screen, "Credits updated");
    expect(backend.state.audit[0]?.action).toBe("user.credits.adjust");
  });

  it("deducts with a negative amount, and drops a leading plus", async () => {
    const { backend } = setup();
    expect(await screen.findByText("100.00 credits")).toBeInTheDocument();
    let dialog = await openAdjust();
    await fill(dialog, "-30", "Refunded to the card");
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
    let confirm = await screen.findByRole("dialog", { name: "Confirm credit change" });
    expect(within(confirm).getByText(/Deduct 30\.00 credits from /)).toBeInTheDocument();
    expect(within(confirm).getByText(/goes from 100\.00 to 70\.00 credits/)).toBeInTheDocument();
    await userEvent.click(within(confirm).getByRole("button", { name: "Deduct credits" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(posts(backend)[0]?.body).toEqual({ amount: "-30", memo: "Refunded to the card" });
    expect(await screen.findByText("70.00 credits")).toBeInTheDocument();

    dialog = await openAdjust();
    await fill(dialog, "+0.000001", "Rounding fix");
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
    confirm = await screen.findByRole("dialog", { name: "Confirm credit change" });
    expect(within(confirm).getByText(/goes from 70\.00 to 70\.000001 credits/)).toBeInTheDocument();
    await userEvent.click(within(confirm).getByRole("button", { name: "Grant credits" }));
    await waitFor(() => expect(posts(backend)).toHaveLength(2));
    expect(posts(backend)[1]?.body).toEqual({ amount: "0.000001", memo: "Rounding fix" });
  });

  it("warns when a deduction leaves a negative balance", async () => {
    setup();
    expect(await screen.findByText("100.00 credits")).toBeInTheDocument();
    const dialog = await openAdjust();
    await fill(dialog, "-500", "Clawback");
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
    const confirm = await screen.findByRole("dialog", { name: "Confirm credit change" });
    expect(within(confirm).getByText(/goes from 100\.00 to -400\.00 credits/)).toBeInTheDocument();
    expect(within(confirm).getByText("This leaves a negative balance.")).toBeInTheDocument();
  });

  it("keeps the dialog open and shows the server's reason when the change fails", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      method === "POST" && target.endsWith("/credits")
        ? {
            status: 409,
            body: { error: { code: "CONFLICT", message: "Credits are frozen for this user." } },
          }
        : original(method, target, body, bearer);
    setup(backend);
    expect(await screen.findByText("100.00 credits")).toBeInTheDocument();
    const dialog = await openAdjust();
    await fill(dialog, "10", "Top up");
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
    const confirm = await screen.findByRole("dialog", { name: "Confirm credit change" });
    await userEvent.click(within(confirm).getByRole("button", { name: "Grant credits" }));

    await expectMessage(within(confirm), "Credits are frozen for this user.");
    await expectMessage(screen, /^Could not update the credits\. Credits are frozen/);
    expect(screen.getByRole("dialog", { name: "Confirm credit change" })).toBeInTheDocument();
    // Nothing changed, and the failed request can be retried or abandoned.
    expect(screen.getAllByText("100.00 credits").length).toBeGreaterThan(0);
    await userEvent.click(within(confirm).getByRole("button", { name: "Back" }));
    expect(await screen.findByRole("dialog", { name: "Grant or adjust credits" })).toBeVisible();
    expect(screen.queryByText("Credits are frozen for this user.")).not.toBeInTheDocument();
  });

  it("accepts a bare balance in the answer and refreshes the ledger", async () => {
    const backend = createFakeBackend();
    const { userId } = setup(backend);
    expect(await screen.findByText("100.00 credits")).toBeInTheDocument();
    const dialog = await openAdjust();
    await fill(dialog, "25", "Pilot credit");
    await userEvent.click(within(dialog).getByRole("button", { name: "Review" }));
    const confirm = await screen.findByRole("dialog", { name: "Confirm credit change" });
    await userEvent.click(within(confirm).getByRole("button", { name: "Grant credits" }));
    expect(await screen.findByText("125.00 credits")).toBeInTheDocument();
    expect(
      backend.calls.filter((c) => c.method === "GET" && c.path === `/users/${userId}/credits`),
    ).toHaveLength(2);
  });
});
