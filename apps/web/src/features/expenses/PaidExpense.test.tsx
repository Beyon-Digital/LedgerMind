import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { accountingApi } from "../../lib/accounting-api";
import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, receipt, serve } from "../lists/testTransport";
import { BillNewPage } from "../money-out/BillNewPage";
import { gstRegistration } from "../suite/lineTaxFixtures";
import { PaidExpensePage } from "./PaidExpensePage";

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

it("records the expense with its receipt once, however many times it is retried", async () => {
  const upload = vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue({
    id: "media-1",
    bucket: "media",
    object_key: "k",
    checksum_sha256: "abc",
    size_bytes: 3,
    original_filename: "taxi.pdf",
  } as never);
  let answers = 0;
  const server = serve((call) => {
    if (call.name === "banking/list_accounts")
      return page([
        { bank_account_id: "bank-1", display_name: "Current", currency: "INR", status: "ACTIVE" },
      ]);
    if (call.name === "core/search_accounts")
      return page([
        { id: "acc-1", account_number: "6100", account_name: "Travel", is_active: true },
      ]);
    if (call.name === "evidence.register") return done({ evidence_id: "ev-1" });
    if (call.name === "purchases.expense.record") {
      answers += 1;
      return answers <= 2
        ? json({ error: { message: "gateway" } }, 502)
        : done({ journal_id: "j-1" });
    }
    return undefined;
  });
  const user = userEvent.setup();
  mount(<PaidExpensePage />);
  await user.type(await screen.findByLabelText(/^Amount/), "1250.1000");
  await user.click(screen.getByRole("combobox", { name: /Expense account/ }));
  await user.click(await screen.findByRole("option", { name: /Travel/ }));
  await user.type(screen.getByLabelText(/What for/), "Airport taxi");
  fireEvent.change(document.querySelector('input[type="file"]')!, {
    target: { files: [new File(["abc"], "taxi.pdf", { type: "application/pdf" })] },
  });
  await user.click(screen.getByRole("button", { name: "Save expense" }));
  await screen.findByRole("alert");
  await user.click(screen.getByRole("button", { name: "Save expense" }));

  expect(await screen.findByText("Expense recorded")).toBeVisible();
  expect(screen.getByText("₹1,250.10")).toBeVisible();
  expect(upload).toHaveBeenCalledTimes(1);
  expect(server.commands("evidence.register")).toHaveLength(1);
  const sent = server.commands("purchases.expense.record");
  await waitFor(() => expect(new Set(sent.map((c) => c.body!.idempotency_key)).size).toBe(1));
  expect(sent[0]!.body!.payload).toMatchObject({
    book_id: "book-1",
    bank_account_id: "bank-1",
    currency: "INR",
    amount: "1250.1000",
    account_id: "acc-1",
    memo: "Airport taxi",
    evidence_id: "ev-1",
  });
});

it("sends an expense that needs a second person to the bill form", async () => {
  serve((call) => {
    if (call.name === "banking/list_accounts")
      return page([
        { bank_account_id: "bank-1", display_name: "Current", currency: "INR", status: "ACTIVE" },
      ]);
    if (call.name === "core/search_accounts")
      return page([
        { id: "acc-1", account_number: "6100", account_name: "Travel", is_active: true },
      ]);
    if (call.name === "purchases.expense.record")
      return receipt("DENIED", {
        error_code: "APPROVAL_REQUIRED",
        error_reason: "bill_needs_second_person",
      });
    return undefined;
  });
  const user = userEvent.setup();
  mount(<PaidExpensePage />);
  await user.type(await screen.findByLabelText(/^Amount/), "10");
  await user.click(screen.getByRole("combobox", { name: /Expense account/ }));
  await user.click(await screen.findByRole("option", { name: /Travel/ }));
  await user.type(screen.getByLabelText(/What for/), "Taxi");
  await user.click(screen.getByRole("button", { name: "Save expense" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Someone else has to approve this. Enter it as a bill.",
  );
  await user.click(screen.getByRole("button", { name: "Enter a bill" }));
  expect(window.location.pathname).toBe("/app/money/bills/new");
  // What was typed goes along, and none of it is in the address.
  expect(window.location.search).toBe("");
  cleanup();
  mount(<BillNewPage />);
  const line = await screen.findByRole("group", { name: "Line 1" });
  expect(line.querySelector<HTMLInputElement>("input")!.value).toBe("Taxi");
  expect(screen.getByLabelText(/Unit price/)).toHaveValue("10");
});

it("says what is claimed and what goes to cost before saving, and lets a person decide", async () => {
  const asked: Record<string, unknown>[] = [];
  const india = serve((call) => {
    if (call.url.pathname === "/api/v1/preferences")
      return json({ base_currency: "INR", country: "IN" });
    if (call.name === "tax/registrations")
      return data({ registrations: [gstRegistration()], can_configure: true });
    if (call.name === "tax/profile")
      return data({ profile: { codes: [{ code: "GST18", name: "GST 18%", is_active: true }] } });
    if (call.name === "banking/list_accounts")
      return page([
        { bank_account_id: "bank-1", display_name: "Current", currency: "INR", status: "ACTIVE" },
      ]);
    if (call.name === "core/search_accounts")
      return page([
        { id: "acc-1", account_number: "6100", account_name: "Travel", is_active: true },
      ]);
    if (/search_parties|list_contacts/.test(call.name))
      return page([{ party_id: "v-1", id: "v-1", display_name: "Ink Co", name: "Ink Co" }]);
    if (call.name === "tax/hsn-search")
      return data({
        matches:
          call.url.searchParams.get("kind") === "GOOD"
            ? [{ code: "8443", description: "Printing machinery and parts" }]
            : [],
      });
    if (call.name === "purchases/preview_expense") {
      const body = call.body as unknown as Record<string, unknown>;
      asked.push(body);
      const known = "hsn_sac" in body;
      return data({
        makes: "BILL",
        currency: "INR",
        amount: "118.0000",
        net: "100.0000",
        tax_code: "GST18",
        tax: "18.0000",
        self_assessed: "0.0000",
        components: [],
        claimed: known ? "18.0000" : "0.0000",
        to_cost: known ? "0.0000" : "18.0000",
        cost: known ? "100.0000" : "118.0000",
        why: known ? "NO_RULE_BLOCKS" : "UNDECIDED",
        input_credit: null,
      });
    }
    if (call.name === "purchases.expense.record") return done({ journal_id: "j-1" });
    return undefined;
  });
  const user = userEvent.setup();
  mount(<PaidExpensePage />);
  expect(await screen.findByText(/Any GST in this goes to cost\. To claim it/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Enter as a bill" })).toBeNull();
  await user.type(screen.getByLabelText(/^Amount/), "118");
  await user.click(screen.getByRole("combobox", { name: /Expense account/ }));
  await user.click(await screen.findByRole("option", { name: /Travel/ }));
  await user.type(screen.getByLabelText(/What for/), "Printer ink");
  await user.click(screen.getByRole("combobox", { name: "Vendor" }));
  await user.click(await screen.findByRole("option", { name: "Ink Co" }));
  expect(screen.getByText("No tax code is chosen, so no GST is claimed.")).toBeVisible();
  await user.click(await screen.findByRole("combobox", { name: "Tax code" }));
  await user.click(await screen.findByRole("option", { name: /GST18/ }));

  const credit = screen.getByRole("region", { name: "GST on this purchase" });
  await waitFor(() => expect(credit).toHaveTextContent("Added to the cost₹18.00"));
  expect(credit).toHaveTextContent("Cost in the account₹118.00");
  expect(credit).toHaveTextContent("until you say what was bought");
  await user.click(screen.getByRole("combobox", { name: "HSN or SAC code" }));
  await user.click(await screen.findByRole("option", { name: /8443/ }));
  await waitFor(() => expect(credit).toHaveTextContent("Claimed as credit₹18.00"));
  expect(asked.at(-1)).toMatchObject({ vendor_party_id: "v-1", hsn_sac: "8443" });

  await user.click(screen.getByRole("button", { name: "Decide it myself" }));
  await user.click(screen.getByRole("radio", { name: "Add it to the cost" }));
  await user.click(screen.getByRole("button", { name: "Save expense" }));
  expect(within(credit).getByRole("alert")).toBeVisible();
  expect(india.commands()).toHaveLength(0);
  await user.type(screen.getByRole("textbox", { name: /Reason/ }), "Used by a director at home");
  await user.click(screen.getByRole("button", { name: "Save expense" }));
  expect(await screen.findByText("Expense recorded")).toBeVisible();
  expect(india.commands("purchases.expense.record")[0]!.body!.payload).toMatchObject({
    vendor_party_id: "v-1",
    tax_code: "GST18",
    hsn_sac: "8443",
    itc_override: { outcome: "INELIGIBLE", reason: "Used by a director at home" },
  });
});

it("says nothing about GST outside India", async () => {
  serve((call) =>
    call.name === "banking/list_accounts"
      ? page([
          { bank_account_id: "bank-1", display_name: "Main", currency: "USD", status: "ACTIVE" },
        ])
      : undefined,
  );
  mount(<PaidExpensePage />);
  await screen.findByLabelText(/^Amount/);
  expect(screen.queryByText(/GST/)).toBeNull();
});
