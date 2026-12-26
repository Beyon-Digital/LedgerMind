import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../../lib/active-workspace";
import { data, done, json, mount, page, serve, type Call } from "../../lists/testTransport";
import { gstRegistration } from "../../suite/lineTaxFixtures";
import { RuleEditorPage } from "./RuleEditorPage";
import { RulesPage } from "./RulesPage";

const rule = (over: Record<string, unknown> = {}) => ({
  rule_id: "r1",
  name: "Bank charges",
  status: "ACTIVE",
  priority: 1,
  direction: "OUT",
  text_op: "CONTAINS",
  text_value: "charges",
  amount_min: null,
  amount_max: "500.0000",
  bank_account_id: null,
  bank_account_name: null,
  account_id: "a1",
  account_number: "6200",
  account_name: "Bank fees",
  tax_code: null,
  party_id: null,
  party_name: null,
  memo: null,
  auto_apply: false,
  paused: false,
  row_version: 3,
  applied_count: 4,
  ...over,
});
const second = rule({ rule_id: "r2", name: "Rent", priority: 2, row_version: 1, auto_apply: true });
const off = rule({ rule_id: "r9", name: "Old fees", status: "ARCHIVED" });

const match = (over: Record<string, unknown> = {}) => ({
  bank_line_id: "l1",
  bank_account_id: "b1",
  bank_account_name: "Current account",
  booking_date: "2026-11-20",
  amount: "99999999999999999999.1234",
  currency: "INR",
  direction: "OUT",
  description: "NEFT charges",
  payee: null,
  reference: null,
  winner: { rule_id: null, name: "Preview", row_version: 0 },
  ...over,
});

function world({
  active = [rule(), second] as unknown[],
  archived = [] as unknown[],
  extra = (() => undefined) as (call: Call) => Response | undefined,
} = {}) {
  return serve((call) => {
    const own = extra(call);
    if (own) return own;
    if (call.name === "banking/list_rules")
      return data({ items: call.url.searchParams.get("status") === "ACTIVE" ? active : archived });
    if (call.name === "banking/list_accounts") return data({ items: [] });
    if (call.name === "banking/preview_rules")
      return data({ items: [match()], scanned: 12, next_cursor: null });
    if (call.name === "core/search_accounts")
      return page([
        { id: "a1", account_number: "6200", account_name: "Bank fees", is_active: true },
      ]);
    if (call.name === "commercial/search_parties")
      return page([{ party_id: "p1", display_name: "Landlord" }]);
    if (call.name.startsWith("banking.rule.")) return done();
    return undefined;
  });
}

const at = (address: string) => window.history.replaceState({}, "", address);
beforeEach(() => at("/app/money/bank/rules"));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

describe("the rules list", () => {
  it("lists rules first to last, what each does, and which post on their own", async () => {
    world();
    mount(<RulesPage />);
    const list = await screen.findByRole("list", { name: "Rules, first to last" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent(
      "1Bank chargesMoney out contains “charges” · 500.00 or lessTo Bank fees · Used 4 times",
    );
    expect(rows[0]).not.toHaveTextContent("Posts on its own");
    expect(rows[1]).toHaveTextContent("Posts on its own");
    // Nothing has been removed, so there is no choice to make.
    expect(screen.queryByRole("radiogroup", { name: "Rules" })).toBeNull();
  });

  it("saves a new order once, naming every rule", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<RulesPage />);
    await user.click(await screen.findByRole("button", { name: "Change order" }));
    await user.click(screen.getByRole("button", { name: "Move Rent up" }));
    expect(screen.getByRole("button", { name: "Move Rent up" })).toBeDisabled();
    expect(server.commands()).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Save order" }));
    await screen.findByRole("list", { name: "Rules, first to last" });
    expect(server.commands().map((c) => [c.name, c.body!.payload])).toEqual([
      ["banking.rule.reorder", { rule_ids: ["r2", "r1"] }],
    ]);
  });

  it("removes a rule at the version on screen, after a yes", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<RulesPage />);
    await user.click(await screen.findByRole("button", { name: "More for Bank charges" }));
    await user.click(await screen.findByRole("menuitem", { name: "Remove" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove Bank charges?" });
    expect(server.commands()).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands("banking.rule.archive")[0]!.body!.payload).toEqual({
      rule_id: "r1",
      expected_version: 3,
    });
  });

  it("switches a rule off and on in its place", async () => {
    let paused = false;
    const server = world({
      extra: (call) => {
        if (call.name === "banking/list_rules" && call.url.searchParams.get("status") === "ACTIVE")
          return data({ items: [rule({ paused, row_version: paused ? 4 : 3 }), second] });
        if (call.name === "banking.rule.set_paused") {
          paused = call.body!.payload!.paused as boolean;
          return done({ rule_id: "r1" });
        }
        return undefined;
      },
    });
    const user = userEvent.setup();
    mount(<RulesPage />);
    const flip = await screen.findByRole("switch", { name: "Bank charges" });
    expect(flip).toBeChecked();
    await user.click(flip);
    await waitFor(() => expect(flip).toBeEnabled());
    expect(flip).not.toBeChecked();
    const row = flip.closest("li")!;
    expect(row).toHaveTextContent("1Bank chargesOff");
    await user.click(flip);
    await waitFor(() => expect(flip).toBeChecked());
    expect(server.commands().map((c) => [c.name, c.body!.payload])).toEqual([
      ["banking.rule.set_paused", { rule_id: "r1", expected_version: 3, paused: true }],
      ["banking.rule.set_paused", { rule_id: "r1", expected_version: 4, paused: false }],
    ]);
  });

  it("says whose entries they will be before a rule that posts on its own is switched on", async () => {
    const server = world({ active: [rule(), { ...second, paused: true }] });
    const user = userEvent.setup();
    mount(<RulesPage />);
    await user.click(await screen.findByRole("switch", { name: "Rent" }));
    const dialog = await screen.findByRole("dialog", { name: "Switch on Rent?" });
    expect(dialog).toHaveTextContent("each entry is recorded as yours");
    expect(server.commands()).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Switch on" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands()[0]!.body!.payload).toEqual({
      rule_id: "r2",
      expected_version: 1,
      paused: false,
    });
  });

  it("starts a new rule from one that was removed", async () => {
    world({ archived: [off] });
    const user = userEvent.setup();
    mount(<RulesPage />);
    await user.click(await screen.findByRole("radio", { name: /Removed/ }));
    await user.click(await screen.findByRole("button", { name: "Use Old fees again" }));
    expect(window.location.pathname + window.location.search).toBe(
      "/app/money/bank/rules/new?from=r9",
    );
  });
});

describe("the rule editor", () => {
  it("shows the lines a rule matches as it is typed, then saves it", async () => {
    const server = world();
    const user = userEvent.setup();
    at("/app/money/bank/rules/new");
    mount(<RuleEditorPage mode="new" />);
    expect(screen.getByText("Fill in the text to look for.")).toBeVisible();
    await user.type(screen.getByRole("textbox", { name: /Text to look for/ }), "charges");
    // Shown before an account is chosen: it changes no match.
    const preview = await screen.findByRole("list", { name: "Matching lines" });
    expect(preview).toHaveTextContent("NEFT charges");
    expect(preview).toHaveTextContent("₹9,99,99,99,99,99,99,99,99,999.1234");
    expect(screen.getByText("1 of 12 lines to review")).toBeVisible();
    const asked = server.reads("banking/preview_rules").at(-1)!.url.searchParams;
    expect(asked.get("rule_id")).toBeNull();
    expect(JSON.parse(asked.get("candidate")!)).toEqual({
      direction: "OUT",
      text_op: "CONTAINS",
      text_value: "charges",
      amount_min: null,
      amount_max: null,
      bank_account_id: null,
      tax_code: null,
      party_id: null,
      catalog_item_id: null,
      hsn_sac: null,
    });
    await user.click(screen.getByRole("combobox", { name: /^Account/ }));
    await user.click(await screen.findByRole("option", { name: /Bank fees/ }));

    await user.click(screen.getByRole("button", { name: "Save rule" }));
    expect(await screen.findByText("Name this rule.")).toBeVisible();
    expect(server.commands()).toHaveLength(0);
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Fees");
    await user.click(screen.getByRole("switch", { name: "Post matching lines on its own" }));
    expect(screen.getByText(/in the name of whoever saved this rule last/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bank/rules"));
    expect(server.commands("banking.rule.upsert")[0]!.body!.payload).toMatchObject({
      rule_id: null,
      expected_version: null,
      name: "Fees",
      auto_apply: true,
    });
  });

  it("says why a rule that makes a bill cannot post on its own", async () => {
    const server = world({ active: [rule({ auto_apply: true })] });
    const user = userEvent.setup();
    at("/app/money/bank/rules/edit?rule=r1");
    mount(<RuleEditorPage mode="edit" />);
    const own = await screen.findByRole("switch", { name: "Post matching lines on its own" });
    expect(own).toBeChecked();
    await user.click(screen.getByRole("combobox", { name: /^Vendor/ }));
    await user.click(await screen.findByRole("option", { name: "Landlord" }));
    expect(own).toBeDisabled();
    expect(own).not.toBeChecked();
    expect(own).toHaveAccessibleDescription(/Not available for money out to a contact/);
    await user.click(screen.getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(server.commands("banking.rule.upsert")).toHaveLength(1));
    expect(server.commands("banking.rule.upsert")[0]!.body!.payload).toMatchObject({
      rule_id: "r1",
      expected_version: 3,
      party_id: "p1",
      amount_max: "500",
      auto_apply: false,
    });
  });

  it("puts a refusal by its field, and names the rule that comes first", async () => {
    let refuse = true;
    const server = world({
      extra: (call) => {
        if (call.name === "banking/preview_rules")
          return data({
            items: [match({ winner: { rule_id: "r2", name: "Rent", row_version: 1 } })],
            scanned: 100,
            next_cursor: "next",
          });
        return call.name === "banking.rule.upsert" && refuse
          ? json({ error: { code: "FORBIDDEN", message: "rule_name_taken" } }, 403)
          : undefined;
      },
    });
    const user = userEvent.setup();
    at("/app/money/bank/rules/edit?rule=r1");
    mount(<RuleEditorPage mode="edit" />);
    expect(await screen.findByText("Rent comes first")).toBeVisible();
    expect(screen.getByText("1 of the newest 100 lines to review")).toBeVisible();
    expect(screen.getByRole("button", { name: "Look at older lines" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Save rule" }));
    const name = screen.getByRole("textbox", { name: /^Name/ });
    await waitFor(() => expect(name).toHaveAccessibleDescription("Another rule has this name."));
    refuse = false;
    await user.click(screen.getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bank/rules"));
    const sent = server.commands("banking.rule.upsert");
    // A recorded refusal is judged afresh.
    expect(sent[0]!.body!.idempotency_key).not.toBe(sent[1]!.body!.idempotency_key);
  });

  it("does not save over someone else's change", async () => {
    let version = 3;
    const server = world({
      extra: (call) => {
        if (call.name === "banking/list_rules")
          return data({ items: [rule({ row_version: version, name: `Version ${version}` })] });
        return call.name === "banking.rule.upsert"
          ? json({ error: { code: "VERSION_CONFLICT", message: "stale" } }, 409)
          : undefined;
      },
    });
    const user = userEvent.setup();
    at("/app/money/bank/rules/edit?rule=r1");
    mount(<RuleEditorPage mode="edit" />);
    await screen.findByRole("textbox", { name: /^Name/ });
    version = 4;
    await user.click(screen.getByRole("button", { name: "Save rule" }));
    expect(
      await screen.findByText("Someone changed this rule while you were editing."),
    ).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Load the latest" }));
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: /^Name/ })).toHaveValue("Version 4"),
    );
    expect(server.commands("banking.rule.upsert")[0]!.body!.payload).toMatchObject({
      expected_version: 3,
    });
  });

  it("carries what was bought, for a rule that makes a bill, and says what becomes of its GST", async () => {
    const server = world({
      extra: (call) => {
        if (call.url.pathname === "/api/v1/preferences")
          return json({ base_currency: "INR", country: "IN" });
        if (call.name === "tax/registrations")
          return data({ registrations: [gstRegistration()], can_configure: true });
        if (call.name === "commercial/list_catalog_items")
          return page([
            {
              catalog_item_id: "i-1",
              label: "Toner",
              sku: "TON",
              hsn_sac: "8443",
              status: "ACTIVE",
            },
          ]);
        if (call.name === "banking/preview_rules")
          return data({
            items: [match()],
            scanned: 12,
            next_cursor: null,
            input_credit: /i-1/.test(call.url.searchParams.get("candidate")!)
              ? { makes: "BILL", why: "NO_RULE_BLOCKS", input_credit: null }
              : { makes: "BILL", why: "UNDECIDED", input_credit: null },
          });
        return undefined;
      },
    });
    const user = userEvent.setup();
    at("/app/money/bank/rules/new");
    mount(<RuleEditorPage mode="new" />);
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Toner");
    await user.type(screen.getByRole("textbox", { name: /Text to look for/ }), "charges");
    await user.click(screen.getByRole("combobox", { name: /^Account/ }));
    await user.click(await screen.findByRole("option", { name: /Bank fees/ }));
    expect(screen.queryByRole("combobox", { name: "What was bought" })).toBeNull();
    await user.click(screen.getByRole("combobox", { name: "Vendor" }));
    await user.click(await screen.findByRole("option", { name: "Landlord" }));
    expect(await screen.findByText(/^GST: Added to the cost until you say what/)).toBeVisible();
    expect(screen.getByRole("combobox", { name: "HSN or SAC code" })).toBeVisible();
    await user.click(await screen.findByRole("combobox", { name: "What was bought" }));
    await user.click(await screen.findByRole("option", { name: /Toner/ }));
    expect(await screen.findByText("GST: Claimed as input credit.")).toBeVisible();
    // The item says its own code, and a rule never decides the credit.
    expect(screen.queryByRole("combobox", { name: "HSN or SAC code" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Decide it myself" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(server.commands("banking.rule.upsert")).toHaveLength(1));
    expect(server.commands("banking.rule.upsert")[0]!.body!.payload).toMatchObject({
      party_id: "p1",
      catalog_item_id: "i-1",
      hsn_sac: null,
    });
  });
});
