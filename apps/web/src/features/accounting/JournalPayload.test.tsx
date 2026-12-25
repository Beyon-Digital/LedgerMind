//! What the journal entry form posts, to the byte, and when it may post. The
//! texts were recorded from the form before it was rebuilt on the kit.

import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { done, mount, page, receipt, serve, type Call } from "../lists/testTransport";
import { JournalEntryDialog } from "./JournalEntryDialog";

const HUGE = "99999999999999999999.1234";
type User = ReturnType<typeof userEvent.setup>;

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

function open(extra: (call: Call) => Response | undefined = () => undefined) {
  const server = serve((call) => {
    const own = extra(call);
    if (own) return own;
    if (call.name === "journal.post") return done({ journal_id: "j1" });
    if (call.name === "core/search_accounts")
      return page([
        { id: "a1", account_number: "1000", account_name: "Bank", is_active: true },
        { id: "a2", account_number: "4000", account_name: "Sales", is_active: true },
        { id: "a3", account_number: "2100", account_name: "GST payable", is_active: true },
      ]);
    return undefined;
  });
  const onClose = vi.fn();
  mount(<JournalEntryDialog bookId="book-7" onClose={onClose} onSaved={() => undefined} />);
  return { server, onClose };
}

// How a person works the form. Only these may follow the screen as it changes.
async function chooseAccount(user: User, index: number, number: string) {
  await user.click(screen.getAllByRole("combobox", { name: /^Account/ })[index]!);
  await user.click(await screen.findByRole("option", { name: new RegExp(`^${number}`) }));
}
async function setDate(user: User, iso: string) {
  const date = screen.getByRole("textbox", { name: /^Date/ });
  await user.clear(date);
  await user.type(date, iso);
}
const debit = (index: number) => screen.getAllByLabelText(/^Debit/)[index]!;
const credit = (index: number) => screen.getAllByLabelText(/^Credit/)[index]!;

describe("the journal entry form", () => {
  it("posts what was typed, exactly, and leaves the empty side at zero", async () => {
    const { server, onClose } = open();
    const user = userEvent.setup();
    const dialog = screen.getByRole("dialog", { name: "Journal entry" });
    await user.type(within(dialog).getByLabelText(/^Description/), " December sales ");
    await setDate(user, "2026-12-20");
    await user.click(within(dialog).getByRole("button", { name: "Add line" }));
    await chooseAccount(user, 0, "1000");
    await user.type(debit(0), HUGE);
    await chooseAccount(user, 1, "4000");
    await user.type(credit(1), "99999999999999999999.12");
    await chooseAccount(user, 2, "2100");
    await user.type(credit(2), "0.0034");
    await user.click(within(dialog).getByRole("button", { name: "Post entry" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    const [post] = server.commands("journal.post");
    expect(JSON.stringify(post!.body)).toMatchInlineSnapshot(
      `"{"idempotency_key":"journal.post:layout-tenant-457455b5d26bbee3072f331c8de6c7accb257315cd8798ace5340c373bbe9735","payload":{"book_id":"book-7","accounting_date":"2026-12-20","description":"December sales","lines":[{"account_number":"1000","debit":"99999999999999999999.1234","credit":"0.0000"},{"account_number":"4000","debit":"0.0000","credit":"99999999999999999999.12"},{"account_number":"2100","debit":"0.0000","credit":"0.0034"}]}}"`,
    );
  });

  it("keeps what was typed when the server refuses, and says why", async () => {
    const { server, onClose } = open((call) =>
      call.name === "journal.post"
        ? receipt("DENIED", { error_reason: "period_closed" })
        : undefined,
    );
    const user = userEvent.setup();
    await user.type(screen.getByLabelText(/^Description/), "Late entry");
    await chooseAccount(user, 0, "1000");
    await user.type(debit(0), "5");
    await chooseAccount(user, 1, "4000");
    await user.type(credit(1), "5");
    await user.click(screen.getByRole("button", { name: "Post entry" }));
    await waitFor(() => expect(server.commands("journal.post")).toHaveLength(1));
    expect(onClose).not.toHaveBeenCalled();
    // The old form took this answer for a success and closed.
    expect(await screen.findByRole("alert")).toHaveTextContent("That period is closed.");
    expect(debit(0)).toHaveValue("5");
    await user.click(screen.getByRole("button", { name: "Post entry" }));
    await waitFor(() => expect(server.commands("journal.post")).toHaveLength(2));
    const [first, again] = server.commands("journal.post");
    expect(again!.body!.payload).toEqual(first!.body!.payload);
    expect(again!.body!.idempotency_key).not.toBe(first!.body!.idempotency_key);
  });

  it("asks for what is missing and leaves out a line left blank", async () => {
    const { server, onClose } = open();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Post entry" }));
    expect(screen.getByLabelText(/^Description/)).toHaveAccessibleDescription(
      "Enter a description.",
    );
    expect(screen.getAllByText("Choose an account.")).toHaveLength(2);
    expect(server.commands()).toHaveLength(0);
    await user.type(screen.getByLabelText(/^Description/), "Fee");
    await chooseAccount(user, 0, "1000");
    await user.type(debit(0), "5");
    await chooseAccount(user, 1, "4000");
    await user.type(credit(1), "5");
    await user.click(screen.getByRole("button", { name: "Add line" }));
    await user.click(screen.getByRole("button", { name: "Post entry" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(server.commands("journal.post")[0]!.body!.payload!.lines).toHaveLength(2);
  });
});
