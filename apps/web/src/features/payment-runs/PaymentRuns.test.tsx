import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import fc from "fast-check";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment, type WaitingPayment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import * as saving from "../../lib/save-file";
import { json, mount, serve, type Call } from "../lists/testTransport";
import { NewRunPage } from "./NewRunPage";
import { RunPage } from "./RunPage";
import { RunsPage } from "./RunsPage";
import { candidate, group, respondRuns, runOf, type RunWorld } from "./standIn";
import { groupKey, totalsOf } from "./words";

const HUGE = "99999999999999999999.1200";
const two = [
  candidate(),
  candidate({ intent_id: "i-2", amount: HUGE, bills: "B-105" }),
  candidate({ intent_id: "i-3", party_id: "v-2", party_name: "Fig & Olive", amount: "10.0000" }),
];
const ALL = ["payment:prepare", "payment:release", "payment:record", "bank:import"];

let world: RunWorld;
let granted: string[];
beforeEach(() => {
  world = { groups: [group(two)], runs: [], refuse: {} };
  granted = ALL;
  window.history.replaceState({}, "", "/app/money/payments/runs");
});
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const start = (extra: (call: Call) => Response | undefined = () => undefined) =>
  serve((call) => {
    const own = extra(call) ?? respondRuns(world, call);
    if (own) return own;
    if (call.url.pathname.endsWith("/capabilities"))
      return json({ scope: { role: "COMPANY_OWNER", granted_capabilities: granted } });
    return undefined;
  });

const waiting = (over: Partial<WaitingPayment> = {}): WaitingPayment => ({
  payment_run_line_id: "rl-1",
  run_id: "run-1",
  intent_id: "i-1",
  party_id: "v-1",
  party_name: "Dune Logistics",
  amount: HUGE,
  currency: "INR",
  pay_date: "2026-12-28",
  exported_at: "2026-12-28T06:00:00Z",
  payment_reference: "LM1",
  book_id: "book-1",
  bank_account_id: "bank-1",
  bank_account_name: "ICICI Current",
  bills: "B-104",
  row_version: 1,
  bank_lines: [],
  ...over,
});
const statementLine = (id: string, by_reference: boolean) => ({
  bank_line_id: id,
  booking_date: "2026-12-29",
  description: `NEFT ${id}`,
  reference: null,
  payee: null,
  by_reference,
});

describe("payments sent and not recorded", () => {
  it("are recorded against the statement line a person picks", async () => {
    world.runs = [runOf(two, { status: "EXPORTED" })];
    world.waiting = [
      waiting({ bank_lines: [statementLine("a", true), statementLine("b", false)] }),
      waiting({ payment_run_line_id: "rl-2", party_name: "Fig & Olive" }),
    ];
    const server = start((call) => {
      if (call.name !== "banking.line.categorize") return undefined;
      world.waiting = [];
      return json({ ok: true, receipt: { state: "SUCCEEDED", result: {} }, effects: [] });
    });
    const user = userEvent.setup();
    mount(<RunsPage />);
    const list = await screen.findByRole("list", { name: "Sent, not recorded yet" });
    const [first, other] = within(list).getAllByRole("listitem");
    expect(first).toHaveTextContent("On your statement, with the same reference");
    expect(first).toHaveTextContent("₹9,99,99,99,99,99,99,99,99,999.12");
    expect(other).toHaveTextContent("Not on a statement yet");
    expect(within(other!).queryByRole("button")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Record the payment to Dune Logistics" }));
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.getByRole("radio", { name: /NEFT a/ })).toBeChecked();
    await user.click(dialog.getByRole("radio", { name: /NEFT b.*Same amount/ }));
    expect(server.commands()).toHaveLength(0);
    await user.click(dialog.getByRole("button", { name: "Record payment" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands()[0]!.body!.payload).toEqual({
      bank_line_id: "b",
      book_id: "book-1",
      payment_run_line_id: "rl-1",
    });
    await waitFor(() =>
      expect(screen.queryByRole("list", { name: "Sent, not recorded yet" })).toBeNull(),
    );
  });

  it("say nothing of statement lines to someone who may not see them", async () => {
    world.runs = [runOf(two, { status: "EXPORTED" })];
    world.waiting = [waiting({ bank_lines: undefined })];
    start();
    mount(<RunsPage />);
    expect(
      await screen.findByRole("list", { name: "Sent, not recorded yet" }),
    ).not.toHaveTextContent(/statement/);
  });
});

describe("making a run", () => {
  it("lists what is approved by day and account, and the runs made", async () => {
    world.runs = [runOf(two, { status: "EXPORTED" })];
    start();
    mount(<RunsPage />);
    const ready = await screen.findByRole("list", { name: "Approved, not in a run" });
    expect(ready).toHaveTextContent("Dec 28, 2026 · ICICI Current");
    expect(ready).toHaveTextContent("3 payments to 2 vendors");
    expect(ready).toHaveTextContent("₹10,00,00,00,00,00,00,00,04,209.62");
    expect(screen.getByRole("list", { name: "Runs" })).toHaveTextContent("Exported");
  });

  it("creates one from the chosen payments, with exact totals per vendor", async () => {
    const held = candidate({ intent_id: "i-9", party_name: "Held Ltd", problem: "bill_on_hold" });
    world.groups = [group([...two, held])];
    const server = start();
    const user = userEvent.setup();
    window.history.replaceState(
      {},
      "",
      `/app/money/payments/runs/new?group=${encodeURIComponent(groupKey(world.groups[0]!))}`,
    );
    mount(<NewRunPage />);
    const blocked = await screen.findByRole("checkbox", { name: "Held Ltd" });
    expect(blocked).toBeDisabled();
    expect(blocked).toHaveAccessibleDescription(/A bill it pays is on hold\.$/);
    expect(screen.getByRole("region", { name: "Totals per vendor" })).toHaveTextContent(
      "Dune Logistics2 payments₹10,00,00,00,00,00,00,00,04,199.62",
    );
    await user.click(screen.getByRole("checkbox", { name: "Fig & Olive" }));
    expect(screen.getByRole("status")).toHaveTextContent("2 payments");
    await user.click(screen.getByRole("button", { name: "Create run" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/payments/runs/run-1"));
    expect(server.commands().map((c) => [c.name, c.body!.payload])).toEqual([
      [
        "payments.run.create",
        {
          book_id: "book-1",
          bank_account_id: "bank-1",
          pay_date: "2026-12-28",
          format: "IN_NEFT_RTGS_CSV",
          intent_ids: ["i-1", "i-2"],
        },
      ],
    ]);
  });

  it("adds up exactly, whatever is chosen", () => {
    const amount = fc
      .tuple(fc.bigInt({ min: 1n, max: 10n ** 22n }), fc.integer({ min: 0, max: 9999 }))
      .map(([whole, part]) => `${whole}.${String(part).padStart(4, "0")}`);
    const units = (text: string) => BigInt(text.replace(".", ""));
    fc.assert(
      fc.property(
        fc.array(fc.tuple(amount, fc.constantFrom("v-1", "v-2", "v-3")), { maxLength: 20 }),
        (rows) => {
          const { total, vendors } = totalsOf(
            rows.map(([value, party_id], index) =>
              candidate({ intent_id: `i-${index}`, amount: value, party_id }),
            ),
          );
          const sum = rows.reduce((all, [value]) => all + units(value), 0n);
          expect(units(total)).toBe(sum);
          expect(vendors.reduce((all, vendor) => all + units(vendor.total), 0n)).toBe(sum);
        },
      ),
      { numRuns: 100 },
    );
  });
});

describe("exporting", () => {
  it("asks with the count, the total and what the file holds, then offers the file", async () => {
    world.runs = [runOf(two)];
    const server = start();
    const save = vi.spyOn(saving, "saveFile").mockImplementation(() => undefined);
    const user = userEvent.setup();
    mount(<RunPage runId="run-1" />);
    await user.click(await screen.findByRole("button", { name: "Export file" }));
    const dialog = await screen.findByRole("dialog", { name: "Export 3 payments?" });
    expect(dialog).toHaveTextContent(
      "₹10,00,00,00,00,00,00,00,04,209.62 to 2 vendors on Dec 28, 2026, from ICICI Current.",
    );
    expect(dialog).toHaveTextContent("The file holds full account numbers.");
    expect(dialog).toHaveTextContent("LedgerMind sends no money.");
    expect(server.commands()).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Export file" }));
    await user.click(await screen.findByRole("button", { name: "Download file" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("LM-2026-12-28.csv", expect.anything()));
    expect(server.commands().map((c) => [c.name, c.body!.payload])).toEqual([
      ["payments.run.export", { run_id: "run-1", expected_version: 1 }],
      ["payments.run.download", { run_id: "run-1" }],
    ]);
    // Nothing says a payment was made: the statement has not shown one.
    expect(screen.getAllByText("Not on a statement yet")).toHaveLength(3);
    expect(screen.queryByText("Paid")).toBeNull();
  });

  it("marks the payments that cannot go, and takes them out one version at a time", async () => {
    world.runs = [runOf(two)];
    world.refuse = { "line-1": "payee_changed", "line-3": "bill_on_hold" };
    const server = start();
    const user = userEvent.setup();
    mount(<RunPage runId="run-1" />);
    await user.click(await screen.findByRole("button", { name: "Export file" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Export file" }));
    expect(await screen.findByText("2 payments can’t go. Nothing was exported.")).toBeVisible();
    expect(screen.getByText("A bill it pays is on hold.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Take these out" }));
    await waitFor(() => expect(screen.queryByText(/can’t go/)).toBeNull());
    expect(
      server.commands("payments.run.remove_line").map((c) => c.body!.payload!.expected_version),
    ).toEqual([1, 2]);
    expect(screen.queryByText("Fig & Olive")).toBeNull();
  });

  it("is not offered to someone who cannot release payments", async () => {
    granted = ["payment:prepare"];
    world.runs = [runOf(two)];
    start();
    mount(<RunPage runId="run-1" />);
    expect(
      await screen.findByText("Someone who can release payments exports the file."),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Export file" })).toBeNull();
  });

  it("exports once when the answer is lost and it is asked again", async () => {
    world.runs = [runOf(two)];
    let answers = 0;
    const server = start((call) => {
      if (call.name !== "payments.run.export") return undefined;
      answers += 1;
      return answers <= 2 ? json({ error: { message: "gateway" } }, 502) : undefined;
    });
    const user = userEvent.setup();
    mount(<RunPage runId="run-1" />);
    await user.click(await screen.findByRole("button", { name: "Export file" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Export file" }));
    await within(dialog).findByRole("alert");
    await user.click(within(dialog).getByRole("button", { name: "Export file" }));
    await screen.findByRole("button", { name: "Download file" });
    const keys = server.commands("payments.run.export").map((c) => c.body!.idempotency_key);
    expect(new Set(keys).size).toBe(1);
  });
});

describe("after the bank has the file", () => {
  it("marks a payment returned with the bank's reason", async () => {
    world.runs = [runOf(two, { status: "EXPORTED" })];
    world.runs[0]!.lines.forEach((line) => (line.state = "IN_FILE"));
    const server = start();
    const user = userEvent.setup();
    mount(<RunPage runId="run-1" />);
    await user.click(await screen.findByRole("button", { name: /^Mark returned: Fig & Olive/ }));
    const dialog = await screen.findByRole("dialog", { name: "Did the bank return this payment?" });
    await user.click(within(dialog).getByRole("button", { name: "Mark returned" }));
    expect(await within(dialog).findByText("Say what the bank told you.")).toBeVisible();
    await user.type(within(dialog).getByLabelText(/^Reason/), "Account closed");
    await user.click(within(dialog).getByRole("button", { name: "Mark returned" }));
    expect(await screen.findByText("Returned: Account closed")).toBeVisible();
    expect(server.commands()[0]!.body!.payload).toEqual({
      line_id: "line-3",
      reason: "Account closed",
    });
  });
});

describe("our own account number", () => {
  it("is asked for before exporting, sent once, and kept nowhere", async () => {
    world.runs = [runOf(two, { bank_details_stored: false })];
    const server = start();
    const user = userEvent.setup();
    const client = mount(<RunPage runId="run-1" />);
    await user.click(await screen.findByRole("button", { name: "Add account details" }));
    expect(screen.queryByRole("button", { name: "Export file", hidden: true })).toBeNull();
    const dialog = await screen.findByRole("dialog", { name: "Account details" });
    await user.type(within(dialog).getByLabelText(/^Account number/), "0123 4567 6789");
    await user.type(within(dialog).getByLabelText(/^IFSC/), "ICIC0000123");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("button", { name: "Export file" })).toBeVisible();
    const [sent] = server.commands("banking.account.store_details");
    expect(sent!.body!.payload).toMatchObject({
      bank_account_id: "bank-1",
      account_number: "012345676789",
      routing_code: "ICIC0000123",
    });
    expect(sent!.body!.idempotency_key).not.toContain("6789");
    const cached = JSON.stringify(
      client
        .getQueryCache()
        .getAll()
        .map((query) => [query.queryKey, query.state.data]),
    );
    expect(cached).not.toContain("012345676789");
    expect(document.body.innerHTML).not.toContain("012345676789");
  });
});
