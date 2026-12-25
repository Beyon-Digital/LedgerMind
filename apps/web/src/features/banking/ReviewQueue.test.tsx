import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, receipt, serve, type Call } from "../lists/testTransport";
import { BankingPage } from "./BankingPage";
import { ReviewQueuePage } from "./ReviewQueuePage";

const line = (over: Record<string, unknown> = {}) => ({
  bank_line_id: "line-1",
  bank_account_id: "bank-1",
  bank_account_name: "Current account",
  booking_date: "2026-11-20",
  value_date: null,
  amount: "99999999999999999999.1234",
  direction: "OUT",
  currency: "INR",
  description: "Office rent",
  reference: null,
  payee: null,
  row_version: 1,
  open_session_id: null,
  suggestion: null,
  ...over,
});

beforeEach(() => window.history.replaceState({}, "", "/app/money/bank/review"));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

function world(lines: unknown[], extra: (call: Call) => Response | undefined = () => undefined) {
  return serve((call) => {
    const own = extra(call);
    if (own) return own;
    if (call.name === "banking/account_summaries") return data({ items: [] });
    if (call.name === "banking/review_queue") return page(lines);
    if (call.name === "core/search_accounts")
      return page([{ id: "acc-1", account_number: "6100", account_name: "Rent", is_active: true }]);
    return undefined;
  });
}

async function categorize(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Categorize Office rent" }));
  const dialog = await screen.findByRole("dialog", { name: "Categorize" });
  await user.click(within(dialog).getByRole("combobox", { name: /Account/ }));
  await user.click(await screen.findByRole("option", { name: /Rent/ }));
  return dialog;
}

describe("To review", () => {
  it("posts a categorized line, and a retry after a lost answer repeats the same key", async () => {
    let answers = 0;
    const server = world([line()], (call) => {
      if (call.name !== "banking.line.categorize") return undefined;
      answers += 1;
      // The first attempt's outcome is unknown: both tries fail in transit.
      return answers <= 2
        ? json({ error: { message: "gateway" } }, 502)
        : done({ journal_id: "j1", deduplicated: false });
    });
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    expect(await screen.findByText("₹9,99,99,99,99,99,99,99,99,999.1234")).toBeVisible();
    const dialog = await categorize(user);
    expect(
      within(dialog).getByText("Posts ₹9,99,99,99,99,99,99,99,99,999.1234 to Rent."),
    ).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Post" }));
    await within(dialog).findByRole("alert");
    await user.click(within(dialog).getByRole("button", { name: "Post" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const sent = server.commands("banking.line.categorize");
    expect(sent.length).toBeGreaterThanOrEqual(2);
    expect(new Set(sent.map((c) => c.body!.idempotency_key)).size).toBe(1);
    expect(sent[0]!.body!.payload).toEqual({
      bank_line_id: "line-1",
      book_id: "book-1",
      account_id: "acc-1",
      memo: "Office rent",
    });
  });

  it("says a refusal in words", async () => {
    world([line()], (call) =>
      call.name === "banking.line.categorize"
        ? receipt("DENIED", { error_reason: "series_requires_approval" })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    const dialog = await categorize(user);
    await user.click(within(dialog).getByRole("button", { name: "Post" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "This needs an approval. Create the bill or invoice instead.",
    );
  });

  it("confirms then commits a suggested match, only after a yes", async () => {
    const server = world(
      [line({ suggestion: { match_id: "m1", session_id: "s1", label: "Bill B-7" } })],
      (call) => {
        if (call.name === "reconciliation/fetch_match")
          return data({ match_id: "m1", state: "PROPOSED", row_version: 4 });
        if (call.name === "recon.match.confirm") return done({ row_version: 5 });
        if (call.name === "recon.match.commit") return done();
        return undefined;
      },
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    await user.click(await screen.findByRole("button", { name: "Match Office rent" }));
    const dialog = await screen.findByRole("dialog", { name: "Match this line?" });
    expect(dialog).toHaveTextContent("₹9,99,99,99,99,99,99,99,99,999.1234 to Bill B-7");
    expect(server.commands()).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Match" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands().map((c) => [c.name, c.body!.payload!.expected_version])).toEqual([
      ["recon.match.confirm", 4],
      ["recon.match.commit", 5],
    ]);
    // Rules and policies are the machine's business.
    expect(screen.queryByText(/policy|rule/i)).toBeNull();
  });

  it("offers Set aside and Exclude only for a line in an open reconciliation", async () => {
    const server = world(
      [line({ open_session_id: "s1" }), line({ bank_line_id: "l2", description: "Loose line" })],
      (call) => (call.name === "recon.line.ignore" ? done() : undefined),
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    await user.click(await screen.findByRole("button", { name: "More for Office rent" }));
    expect(screen.queryByRole("button", { name: "More for Loose line" })).toBeNull();
    await user.click(await screen.findByRole("menuitem", { name: "Exclude" }));
    const dialog = await screen.findByRole("dialog", { name: "Exclude this line?" });
    await user.click(within(dialog).getByRole("button", { name: "Exclude" }));
    expect(within(dialog).getByText("Say why.")).toBeVisible();
    await user.type(within(dialog).getByLabelText(/Reason/), "Personal");
    await user.click(within(dialog).getByRole("button", { name: "Exclude" }));
    await waitFor(() => expect(server.commands("recon.line.ignore")).toHaveLength(1));
    expect(server.commands()[0]!.body!.payload).toEqual({
      session_id: "s1",
      bank_line_id: "line-1",
      reason: "Personal",
    });
  });
});

describe("many lines at once", () => {
  const all = [
    line({ suggestion: { match_id: "m1", session_id: "s1", label: "Bill B-7" } }),
    line({ bank_line_id: "l2", description: "Card fee" }),
    line({ bank_line_id: "l3", description: "Stamp duty" }),
  ];
  const selectAll = (user: ReturnType<typeof userEvent.setup>) =>
    screen
      .findByRole("checkbox", { name: "Select all lines to review" })
      .then((box) => user.click(box));

  it("matches the suggested ones and categorizes the rest to one account, a command each", async () => {
    const server = world(all, (call) => {
      if (call.name === "reconciliation/fetch_match")
        return data({ match_id: "m1", state: "CONFIRMED", row_version: 5 });
      if (call.name === "recon.match.commit") return done();
      if (call.name === "banking.line.categorize")
        return call.body!.payload!.bank_line_id === "l3"
          ? receipt("DENIED", { error_code: "PERIOD_CLOSED", error_reason: "period_closed" })
          : done();
      return undefined;
    });
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    await selectAll(user);
    await user.click(screen.getByRole("button", { name: "Match 1" }));
    await user.click(
      within(screen.getByRole("dialog", { name: "Match 1 line?" })).getByRole("button", {
        name: "Match",
      }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands().map((c) => c.name)).toEqual(["recon.match.commit"]);

    await user.click(screen.getByRole("button", { name: "Categorize 2" }));
    const dialog = within(screen.getByRole("dialog", { name: "Categorize 2 lines?" }));
    await user.click(dialog.getByRole("button", { name: "Categorize" }));
    expect(dialog.getByRole("alert")).toHaveTextContent("Choose an account.");
    expect(server.commands("banking.line.categorize")).toHaveLength(0);
    await user.click(dialog.getByRole("combobox", { name: /Account/ }));
    await user.click(await screen.findByRole("option", { name: /Rent/ }));
    await user.click(dialog.getByRole("button", { name: "Categorize" }));
    const after = await screen.findByRole("dialog", { name: "1 line posted, 1 not" });
    expect(within(after).getByRole("listitem")).toHaveTextContent(
      "Stamp duty Nov 20That period is closed.",
    );
    expect(server.commands("banking.line.categorize").map((c) => c.body!.payload)).toEqual([
      { bank_line_id: "l2", book_id: "book-1", account_id: "acc-1", memo: "Card fee" },
      { bank_line_id: "l3", book_id: "book-1", account_id: "acc-1", memo: "Stamp duty" },
    ]);
  });

  it("offers Set aside and Exclude only when a chosen line is in an open reconciliation", async () => {
    world([line({ open_session_id: "s1" }), line({ bank_line_id: "l2", description: "Loose" })]);
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    await user.click(await screen.findByRole("checkbox", { name: /^Select Loose/ }));
    expect(screen.queryByRole("button", { name: /^Exclude/ })).toBeNull();
    await user.click(screen.getByRole("checkbox", { name: /^Select Office rent/ }));
    expect(screen.getByRole("button", { name: "Set aside 1" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Exclude 1" })).toBeVisible();
  });
});

describe("a payment already in the books", () => {
  const recorded = line({
    recorded_entry: {
      journal_id: "j-7",
      journal_number: 7,
      accounting_date: "2026-11-19",
      label: "Payment to Acme",
    },
  });

  it("matches the line to that entry and posts nothing", async () => {
    const server = world([recorded], (call) =>
      call.name === "banking.line.categorize" ? done({ journal_id: "j-7" }) : undefined,
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    await user.click(await screen.findByRole("button", { name: "Match Office rent" }));
    const dialog = await screen.findByRole("dialog", { name: "Match this line?" });
    expect(dialog).toHaveTextContent("to Payment to Acme");
    await user.click(within(dialog).getByRole("button", { name: "Match" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands().map((c) => c.body!.payload)).toEqual([
      { bank_line_id: "line-1", book_id: "book-1", match_journal_id: "j-7" },
    ]);
  });

  it("posts a second entry only after saying so", async () => {
    const server = world([recorded], (call) =>
      call.name === "banking.line.categorize" ? done({ journal_id: "j-8" }) : undefined,
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    await user.click(
      await screen.findByRole("button", { name: "Not the same payment: Office rent" }),
    );
    const ask = await screen.findByRole("dialog", { name: "Post a second entry?" });
    await user.click(within(ask).getByRole("button", { name: "Continue" }));
    const dialog = await screen.findByRole("dialog", { name: "Categorize" });
    await user.click(within(dialog).getByRole("combobox", { name: /Account/ }));
    await user.click(await screen.findByRole("option", { name: /Rent/ }));
    expect(dialog).toHaveTextContent("Posts a second entry of");
    await user.click(within(dialog).getByRole("button", { name: "Post" }));
    await waitFor(() => expect(server.commands()).toHaveLength(1));
    expect(server.commands()[0]!.body!.payload).toMatchObject({
      account_id: "acc-1",
      confirm_separate_entry: true,
    });
  });

  it("handles a refusal for an entry the list did not know about", async () => {
    const server = world([line()], (call) =>
      call.name === "banking.line.categorize" && !call.body!.payload!.confirm_separate_entry
        ? receipt("DENIED", { error_code: "FORBIDDEN", error_reason: "already_recorded:j-9" })
        : call.name === "banking.line.categorize"
          ? done()
          : undefined,
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    const dialog = await categorize(user);
    await user.click(within(dialog).getByRole("button", { name: "Post" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "This payment is already in the books.",
    );
    expect(within(dialog).getByRole("button", { name: "View entry" })).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Not the same payment" }));
    await user.click(within(dialog).getByRole("button", { name: "Post a second entry" }));
    await waitFor(() => expect(server.commands()).toHaveLength(2));
    expect(server.commands()[1]!.body!.payload!.confirm_separate_entry).toBe(true);
  });

  it("sends a bill that needs a second person to the bill form", async () => {
    world([line()], (call) =>
      call.name === "banking.line.categorize"
        ? receipt("DENIED", {
            error_code: "APPROVAL_REQUIRED",
            error_reason: "bill_needs_second_person",
          })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    const dialog = await categorize(user);
    await user.click(within(dialog).getByRole("button", { name: "Post" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Someone else has to approve this. Enter it as a bill.",
    );
    await user.click(within(dialog).getByRole("button", { name: "Enter a bill" }));
    expect(window.location.pathname).toBe("/app/money/bills/new");
  });
});

describe("Banking accounts", () => {
  it("shows each account's book balance and what waits for review", async () => {
    window.history.replaceState({}, "", "/app/money/bank");
    serve((call) => {
      if (call.name === "banking/list_accounts")
        return page([
          {
            bank_account_id: "bank-1",
            display_name: "Current account",
            institution: null,
            currency: "INR",
            external_ref_masked: "****1234",
            connector: "CSV",
            status: "ACTIVE",
          },
        ]);
      if (call.name === "banking/account_summaries")
        return data({
          items: [
            {
              bank_account_id: "bank-1",
              currency: "INR",
              book_balance: "-999999999999999999.0001",
              to_review_count: 4,
            },
          ],
        });
      return undefined;
    });
    mount(<BankingPage />);
    expect(await screen.findByText("-₹9,99,99,99,99,99,99,99,999.0001")).toBeVisible();
    expect(screen.getByRole("link", { name: "4 to review" })).toHaveAttribute(
      "href",
      "/app/money/bank/review?account=bank-1",
    );
    expect(screen.getByRole("button", { name: "Import statement" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Start matching session" })).toBeNull();
  });
});
