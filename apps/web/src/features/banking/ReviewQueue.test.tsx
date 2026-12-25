import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, receipt, serve, type Call } from "../lists/testTransport";
import { gstRegistration } from "../suite/lineTaxFixtures";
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

const suggested = (over: Record<string, unknown> = {}) =>
  line({
    description: "NEFT charges",
    rule_suggestion: {
      rule_id: "r1",
      name: "Bank charges",
      row_version: 3,
      auto_apply: false,
      account_id: "a1",
      tax_code: null,
      party_id: null,
      memo: null,
    },
    ...over,
  });
const applied = (lines: unknown[]) => done({ lines });

describe("a line a bank rule covers", () => {
  const rules = (call: Call) =>
    call.name === "banking/list_rules"
      ? data({ items: [{ rule_id: "r1", name: "Bank charges", account_name: "Bank fees" }] })
      : undefined;

  it("posts by the rule in one click, at the version on screen", async () => {
    const server = world(
      [suggested()],
      (call) =>
        rules(call) ??
        (call.name === "banking.rule.apply"
          ? applied([{ bank_line_id: "line-1", outcome: "CATEGORISED" }])
          : undefined),
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    expect((await screen.findAllByText("Bank charges · Bank fees"))[0]).toBeVisible();
    const accept = screen.getByRole("button", { name: "Accept Bank charges for NEFT charges" });
    await waitFor(() => expect(accept).toBeEnabled());
    await user.click(accept);
    await waitFor(() => expect(server.commands()).toHaveLength(1));
    expect(server.commands("banking.rule.apply")[0]!.body!.payload).toEqual({
      book_id: "book-1",
      lines: [{ bank_line_id: "line-1", rule_id: "r1", expected_rule_version: 3 }],
    });
    // The person can still choose another account.
    await user.click(screen.getByRole("button", { name: "More for NEFT charges" }));
    expect(await screen.findByRole("menuitem", { name: "Categorize" })).toBeVisible();
    expect(screen.queryByRole("menuitem", { name: "Exclude" })).toBeNull();
  });

  it("says why the rule was refused, and asks again under a new key", async () => {
    const server = world([suggested()], (call) =>
      call.name === "banking.rule.apply"
        ? applied([{ bank_line_id: "line-1", outcome: "REFUSED", reason: "rule_changed" }])
        : rules(call),
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    const accept = await screen.findByRole("button", { name: /^Accept Bank charges/ });
    await waitFor(() => expect(accept).toBeEnabled());
    await user.click(accept);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The rule changed since this list was loaded. Reload the list.",
    );
    await user.click(accept);
    await waitFor(() => expect(server.commands()).toHaveLength(2));
    const [first, again] = server.commands();
    expect(first!.body!.idempotency_key).not.toBe(again!.body!.idempotency_key);
  });

  it("keeps a match in the books ahead of a rule", async () => {
    world([suggested({ suggestion: { match_id: "m1", session_id: "s1", label: "Bill B-7" } })]);
    mount(<ReviewQueuePage />);
    expect(await screen.findByRole("button", { name: "Match NEFT charges" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Accept/ })).toBeNull();
  });

  it("sends chosen lines a hundred at a time and lists the ones refused", async () => {
    const many = Array.from({ length: 101 }, (_, index) =>
      suggested({ bank_line_id: `l${index}`, description: `Fee ${index}` }),
    );
    let refuse = true;
    const server = world([...many, line({ description: "No rule" })], (call) => {
      if (call.name !== "banking.rule.apply") return rules(call);
      const sent = call.body!.payload!.lines as { bank_line_id: string }[];
      return applied(
        sent.map(({ bank_line_id }) =>
          refuse && bank_line_id === "l100"
            ? { bank_line_id, outcome: "REFUSED", reason: "FORBIDDEN:already_recorded:j1" }
            : { bank_line_id, outcome: "CATEGORISED" },
        ),
      );
    });
    const user = userEvent.setup({ delay: null });
    mount(<ReviewQueuePage />);
    await user.click(await screen.findByRole("checkbox", { name: /Select all/ }));
    await user.click(screen.getByRole("button", { name: /^Accept 101/ }));
    const dialog = await screen.findByRole("dialog", { name: "Accept 101 lines?" });
    expect(dialog).toHaveTextContent("101 of the 102 selected.");
    await user.click(within(dialog).getByRole("button", { name: "Accept" }));
    expect(await within(dialog).findByText("100 lines posted, 1 not")).toBeVisible();
    expect(within(dialog).getByRole("alert")).toHaveTextContent(
      "This payment is already in the books.",
    );
    refuse = false;
    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const sent = server.commands("banking.rule.apply");
    expect(sent.map((c) => (c.body!.payload!.lines as unknown[]).length)).toEqual([100, 1, 1]);
    // The same one line again, but its refusal was recorded under the old key.
    expect(sent[1]!.body!.payload).toEqual(sent[2]!.body!.payload);
    expect(sent[1]!.body!.idempotency_key).not.toBe(sent[2]!.body!.idempotency_key);
  }, 30_000);
});

describe("GST on a bank line", () => {
  it("shows what is claimed for the vendor's bill, puts a refusal in words, and sends what was bought", async () => {
    let refuse = true;
    const server = world([line()], (call) => {
      if (call.url.pathname === "/api/v1/preferences")
        return json({ base_currency: "INR", country: "IN" });
      if (call.name === "tax/registrations")
        return data({ registrations: [gstRegistration()], can_configure: true });
      if (call.name === "tax/profile")
        return data({ profile: { codes: [{ code: "GST18", name: "GST 18%", is_active: true }] } });
      if (call.name === "commercial/search_parties")
        return page([{ party_id: "v-1", display_name: "Harbour Lane" }]);
      if (call.name === "commercial/list_catalog_items")
        return page([
          { catalog_item_id: "i-1", label: "Office rent", sku: "RENT", hsn_sac: "997212" },
        ]);
      if (call.name === "banking/preview_line") {
        if (refuse)
          return json({ error: { code: "FORBIDDEN", message: "party_role_required:VENDOR" } }, 403);
        return data({
          makes: "BILL",
          currency: "INR",
          amount: "118.0000",
          net: "100.0000",
          tax_code: "GST18",
          tax: "18.0000",
          self_assessed: "0.0000",
          components: [],
          claimed: "18.0000",
          to_cost: "0.0000",
          cost: "100.0000",
          why: "NO_RULE_BLOCKS",
          input_credit: null,
        });
      }
      return call.name === "banking.line.categorize" ? done({ journal_id: "j1" }) : undefined;
    });
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    const dialog = within(await categorize(user));
    expect(dialog.getByText(/Any GST in this goes to cost/)).toBeVisible();
    await user.click(dialog.getByRole("combobox", { name: "Vendor" }));
    await user.click(await screen.findByRole("option", { name: "Harbour Lane" }));
    await user.click(await dialog.findByRole("combobox", { name: "Tax code" }));
    await user.click(await screen.findByRole("option", { name: /GST18/ }));
    expect(await dialog.findByText(/That contact is not a vendor/)).toBeVisible();
    refuse = false;
    await user.click(dialog.getByRole("combobox", { name: "What was bought" }));
    await user.click(await screen.findByRole("option", { name: /Office rent/ }));
    expect(await dialog.findByText("Claimed as input credit.")).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "Post" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const payload = server.commands()[0]!.body!.payload!;
    expect(payload).toMatchObject({ party_id: "v-1", tax_code: "GST18", catalog_item_id: "i-1" });
    expect(payload).not.toHaveProperty("itc_override");
  });
});

describe("the order of the lines", () => {
  it("comes from the server, except for suggestions, which are ordered here", async () => {
    const server = world([line()]);
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    const sort = async (name: string) =>
      user.click(within(await screen.findByRole("columnheader", { name })).getByRole("button"));
    const asked = () => server.reads("banking/review_queue").map((c) => c.url.searchParams);
    await sort("Bank account");
    await waitFor(() => expect(asked().at(-1)!.get("sort")).toBe("account"));
    await sort("Suggestion");
    expect(asked().some((params) => params.get("sort") === "suggestion")).toBe(false);
  });
});

describe("a line that is an exported payment", () => {
  const paid = () =>
    suggested({
      payment_suggestions: [
        {
          payment_run_line_id: "rl-1",
          run_id: "run-1",
          party_name: "Dune Logistics",
          pay_date: "2026-11-19",
          payment_reference: "LM1",
          by_reference: true,
        },
      ],
    });

  it("records the payment only after a yes, ahead of any bank rule", async () => {
    const server = world([paid()], (call) =>
      call.name === "banking.line.categorize" ? done({ journal_id: "j1" }) : undefined,
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    expect((await screen.findAllByText("Payment to Dune Logistics · Nov 19"))[0]).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Accept/ })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Confirm payment NEFT charges" }));
    const dialog = await screen.findByRole("dialog", { name: "Is this the payment?" });
    expect(server.commands()).toHaveLength(0);
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Confirm payment" })).toBeEnabled(),
    );
    await user.click(within(dialog).getByRole("button", { name: "Confirm payment" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands()[0]!.body!.payload).toEqual({
      bank_line_id: "line-1",
      book_id: "book-1",
      payment_run_line_id: "rl-1",
    });
  });

  it("can be posted to an account when it is another payment", async () => {
    const server = world([paid()], (call) =>
      call.name === "banking.line.categorize" ? done({ journal_id: "j1" }) : undefined,
    );
    const user = userEvent.setup();
    mount(<ReviewQueuePage />);
    await user.click(
      await screen.findByRole("button", { name: "Not the same payment: NEFT charges" }),
    );
    await user.click(await screen.findByRole("button", { name: "Continue" }));
    const dialog = await screen.findByRole("dialog", { name: "Categorize" });
    await user.click(within(dialog).getByRole("combobox", { name: /Account/ }));
    await user.click(await screen.findByRole("option", { name: /Rent/ }));
    await user.click(within(dialog).getByRole("button", { name: "Post" }));
    await waitFor(() => expect(server.commands()).toHaveLength(1));
    expect(server.commands()[0]!.body!.payload).toMatchObject({ confirm_separate_entry: true });
  });
});
