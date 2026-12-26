import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment, type FirmTemplate } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { parentScreen, showsBack } from "../../app/back";
import { clearWorkspace } from "../../lib/active-workspace";
import { ChartSetupPage } from "./ChartSetupPage";
import { FirmTemplatesPage } from "./FirmTemplatesPage";
import { OpeningPage } from "./OpeningPage";
import { SetupPage } from "./SetupPage";
import { commands, mount, onPhone, serveSetup, type SetupWorld } from "./testServer";

let world: SetupWorld;

const template = (over: Partial<FirmTemplate> = {}): FirmTemplate => ({
  id: "tpl-1",
  name: "Traders",
  description: "",
  status: "ACTIVE",
  version: 3,
  not_needed: ["bank_account"],
  created_at: "2026-12-01T00:00:00Z",
  updated_at: "2026-12-20T00:00:00Z",
  accounts: [
    { code: "1000", name: "Cash in hand", type: "ASSET", parent: null },
    { code: "4000", name: "Trade sales", type: "REVENUE", parent: null },
    { code: "5100", name: "Freight", type: "EXPENSE", parent: null },
  ],
  ...over,
});

const inFirm = (role: "PARTNER" | "STAFF" = "PARTNER") => {
  world.firm.firms = [{ id: "f1", name: "Rao & Co", firm_role: role, clients: 1 }];
};

beforeEach(() => {
  localStorage.clear();
  world = serveSetup();
});
afterEach(() => {
  toast.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("the setup screens' place in the app", () => {
  it("sends Back to Setup, and from templates to Clients", () => {
    for (const path of ["/app/setup/chart", "/app/setup/opening"]) {
      expect(parentScreen(path)).toBe("/app/setup");
      expect(showsBack(path, "", false)).toBe(true);
    }
    expect(parentScreen("/app/firm/templates")).toBe("/app/firm");
  });
});

describe("SetupPage", () => {
  const show = () => mount(<SetupPage />, "/app/setup");
  const row = (title: string) =>
    screen.getByRole("heading", { name: title }).closest("li") as HTMLElement;

  it("says what is done in words and opens the screen for each item", async () => {
    show();
    await screen.findByRole("heading", { name: "Add company details" });
    expect(row("Add company details")).toHaveTextContent("Done · Aster Studio · IN · INR");
    expect(row("Enter opening balances")).toHaveTextContent("To do · None posted");
    expect(
      within(row("Enter opening balances")).getByRole("link", {
        name: "Start: Enter opening balances",
      }),
    ).toHaveAttribute("href", "/app/setup/opening");
    // A step no company goes without cannot be waived.
    expect(within(row("Make a first invoice or bill")).queryByRole("button")).toBeNull();
    expect(screen.queryByRole("button", { name: "Apply a template" })).toBeNull();
  });

  it("leads to bringing books in from another product", async () => {
    const user = userEvent.setup();
    show();
    const link = await screen.findByRole("link", { name: "Import books" });
    expect(screen.getByText("Moving from Tally, Zoho Books or QuickBooks?")).toBeVisible();
    expect(link).toHaveAttribute("href", "/app/setup/import");
    await user.click(link);
    expect(window.location.pathname).toBe("/app/setup/import");
  });

  it("marks a step as not needed and needed again, sending the whole list", async () => {
    const user = userEvent.setup();
    world.notNeeded = ["bank_account"];
    show();
    await user.click(
      await screen.findByRole("button", { name: "Add a tax registration: not needed" }),
    );
    await waitFor(() => expect(row("Add a tax registration")).toHaveTextContent("Not needed"));
    await user.click(screen.getByRole("button", { name: "Add a bank account: needed" }));
    await waitFor(() => expect(row("Add a bank account")).toHaveTextContent("To do"));
    expect(commands(world).map(({ payload }) => payload)).toEqual([
      { not_needed: ["bank_account", "tax_registration"] },
      { not_needed: ["tax_registration"] },
    ]);
  });

  it("says when a role cannot change a step", async () => {
    const user = userEvent.setup();
    world.refusals["setup.checklist.choose"] = {
      status: 403,
      code: "FORBIDDEN",
      reason: "capability:journal:post",
    };
    show();
    await user.click(await screen.findByRole("button", { name: "Add a bank account: not needed" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Your role here can’t do this.");
  });

  it("applies a firm's template and says what it left alone and why", async () => {
    const user = userEvent.setup();
    inFirm("STAFF");
    world.templates.f1 = [template()];
    world.accounts.find((account) => account.number === "4000")!.used = true;
    show();
    await user.click(await screen.findByRole("button", { name: "Apply a template" }));
    const dialog = within(screen.getByRole("dialog", { name: "Apply a template" }));
    // The only template is already chosen.
    await user.click(dialog.getByRole("button", { name: "Apply" }));
    expect(await dialog.findByText("Traders applied")).toBeVisible();
    expect(dialog.getByText("Accounts: 1 added, 1 changed, 1 left as they were")).toBeVisible();
    expect(dialog.getByText("4000 Trade sales")).toBeVisible();
    expect(dialog.getByText("It already has entries.")).toBeVisible();
    expect(commands(world)).toMatchObject([
      {
        operation: "setup.template.apply",
        payload: { firm_id: "f1", template_id: "tpl-1" },
      },
    ]);
    await user.click(dialog.getByRole("button", { name: "Done" }));
    // The template's own choices are the checklist's now.
    await waitFor(() => expect(row("Add a bank account")).toHaveTextContent("Not needed"));
  });
});

describe("ChartSetupPage: the starter chart", () => {
  const show = () => mount(<ChartSetupPage />, "/app/setup/chart");

  it("shows what would change, adds it, and has nothing left to add", async () => {
    const user = userEvent.setup();
    show();
    const table = await screen.findByRole("table", { name: "Starter chart" });
    expect(within(table).getByText("Petty cash")).toBeVisible();
    expect(within(table).queryByText("Cash")).toBeNull();
    await user.click(screen.getByRole("tab", { name: "Already there · 7" }));
    expect(screen.getByText("Rent")).toBeVisible();
    expect(commands(world)).toEqual([]);

    await user.click(screen.getByRole("button", { name: "Add 2 accounts" }));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Add accounts" })).toBeDisabled(),
    );
    expect(world.accounts.map((account) => account.number)).toContain("3900");
    expect(screen.queryByRole("tab", { name: /Changes/ })).toBeNull();
  });

  it("renames unused accounts only when asked, and keeps the ones in use", async () => {
    const user = userEvent.setup();
    world.starter = [
      { number: "1000", name: "Cash in hand", type: "ASSET" },
      { number: "4000", name: "Trade sales", type: "REVENUE" },
    ];
    world.accounts.find((account) => account.number === "4000")!.used = true;
    show();
    await screen.findByText("Cash in hand");
    expect(screen.getByRole("button", { name: "Add accounts" })).toBeDisabled();
    await user.click(screen.getByRole("checkbox", { name: "Also rename unused accounts" }));
    await user.click(await screen.findByRole("button", { name: "Update 1 account" }));
    await waitFor(() =>
      expect(world.accounts.find((account) => account.number === "1000")?.name).toBe(
        "Cash in hand",
      ),
    );
    expect(world.accounts.find((account) => account.number === "4000")?.name).toBe("Sales");
    expect(commands(world)[0]?.payload).toEqual({ replace_unused: true });
  });
});

describe("ChartSetupPage: a CSV file", () => {
  const show = () => mount(<ChartSetupPage />, "/app/setup/chart?from=csv");
  /** jsdom's File has no `text`. */
  const csv = (text: string) =>
    Object.assign(new File([text], "chart.csv", { type: "text/csv" }), { text: async () => text });
  const choose = async (user: ReturnType<typeof userEvent.setup>, file: File) =>
    user.upload(await screen.findByLabelText(/Choose (a|another) file/), file);

  it("says each row's problem in words, first, and does not import", async () => {
    const user = userEvent.setup();
    show();
    await choose(user, csv("Code,Name,Type,Notes\n5100,Freight,Expense,x\n5200,,Costs,y\n"));
    const table = await screen.findByRole("table", { name: "Accounts in the file" });
    const bad = within(table).getByText("5200").closest("tr") as HTMLElement;
    expect(bad).toHaveTextContent("The name is missing.");
    expect(bad).toHaveTextContent("“Costs” is not an account type.");
    expect(bad).toHaveTextContent("Row 3");
    expect(within(table).queryByText("Freight")).toBeNull();
    expect(screen.getByText("Not read: Notes")).toBeVisible();
    expect(screen.getByRole("button", { name: "Add 1 account" })).toBeDisabled();
  });

  it("imports exactly the file that was previewed", async () => {
    const user = userEvent.setup();
    show();
    const text = "Code,Name,Type\n5100,Freight,Expense\n1000,Cash in hand,Asset\n";
    await choose(user, csv(text));
    await user.click(await screen.findByRole("button", { name: "Add 2 accounts" }));
    expect(await screen.findByText("No file chosen.")).toBeVisible();
    expect(world.accounts.find((account) => account.number === "5100")?.name).toBe("Freight");
    expect(commands(world)).toHaveLength(1);
    expect(commands(world)[0]?.payload).toMatchObject({ csv: text });
  });

  it("names a missing column and reads nothing else", async () => {
    const user = userEvent.setup();
    show();
    await choose(user, csv("Number,Name\n1,Cash\n"));
    expect(await screen.findByText("The file needs a column named Code.")).toBeVisible();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("checks the file again when the chart moved after the preview", async () => {
    const user = userEvent.setup();
    show();
    await choose(user, csv("Code,Name,Type\n5100,Freight,Expense\n"));
    const add = await screen.findByRole("button", { name: "Add 1 account" });
    world.accounts.push({ number: "5100", name: "Carriage", type: "EXPENSE" });
    await user.click(add);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The chart has changed since you chose the file. Check it again.",
    );
    expect(await screen.findByRole("button", { name: "Update 1 account" })).toBeEnabled();
  });

  it("says when the file cannot be read", async () => {
    const user = userEvent.setup();
    show();
    const gone = Object.assign(csv(""), { text: () => Promise.reject(new Error("gone")) });
    await choose(user, gone);
    expect(await screen.findByRole("alert")).toHaveTextContent("We couldn’t read that file.");
  });

  it("does not send a file the server cannot take", async () => {
    const user = userEvent.setup();
    show();
    await choose(user, csv(`Code,Name,Type\n${"x".repeat(60_001)}`));
    expect(await screen.findByRole("alert")).toHaveTextContent("over 60 KB");
    expect(world.firm.calls.some((call) => call.path.includes("preview_import"))).toBe(false);
  });
});

describe("OpeningPage", () => {
  const show = () => mount(<OpeningPage />, "/app/setup/opening");
  const box = (side: "Debit" | "Credit", account: string) =>
    screen.getByRole("textbox", { name: `${side}, ${account}` });
  const post = () => screen.getByRole("button", { name: "Post" });

  /** Cash 700, receivable 300, equity 1,000: balanced, with one open invoice. */
  async function enter(user: ReturnType<typeof userEvent.setup>): Promise<void> {
    await user.type(await screen.findByRole("textbox", { name: "Debit, 1000 Cash" }), "700");
    await user.type(box("Debit", "1200 Accounts receivable"), "300");
    await user.type(box("Credit", "3000 Owner’s equity"), "1,000");
    await user.click(screen.getByRole("button", { name: "Add invoice" }));
    const item = within(screen.getByRole("listitem", { name: "Invoice 1" }));
    await user.click(item.getByLabelText("Customer"));
    await user.click(await screen.findByText("Orbit Traders"));
    await user.type(item.getByLabelText("Number"), "INV-7");
    await user.type(item.getByRole("textbox", { name: "Date" }), "03/01/2026");
    await user.type(item.getByRole("textbox", { name: "Due" }), "03/31/2026");
    await user.type(item.getByLabelText("Still owed"), "300");
    await user.tab();
  }

  it("shows the difference until it balances", async () => {
    const user = userEvent.setup();
    show();
    await user.type(await screen.findByRole("textbox", { name: "Debit, 1000 Cash" }), "700");
    expect(screen.getByRole("status")).toHaveTextContent("₹700.00 more debit");
    await user.type(box("Credit", "3000 Owner’s equity"), "1000");
    expect(screen.getByRole("status")).toHaveTextContent("₹300.00 more credit");
    expect(post()).toBeDisabled();
    await user.type(box("Debit", "1100 Bank"), "300");
    expect(screen.getByRole("status")).toHaveTextContent("Balanced");
    await waitFor(() => expect(post()).toBeEnabled());
  });

  it("holds the control account to its open invoices, and names what is wrong", async () => {
    const user = userEvent.setup();
    show();
    await user.type(
      await screen.findByRole("textbox", { name: "Debit, 1200 Accounts receivable" }),
      "300",
    );
    await user.type(box("Credit", "3000 Owner’s equity"), "300");
    expect(
      await screen.findByText("Open invoices add up to 0.0000, but account 1200 has 300.0000."),
    ).toBeVisible();
    expect(screen.getByText("₹0.00 of ₹300.00 in account 1200")).toBeVisible();
    expect(post()).toBeDisabled();
  });

  it("posts the batch once it is right, after a confirmation, and shows it", async () => {
    const user = userEvent.setup();
    show();
    await enter(user);
    await waitFor(() => expect(post()).toBeEnabled());
    expect(screen.getByText("Matches account 1200")).toBeVisible();
    await user.click(post());
    const dialog = within(screen.getByRole("dialog", { name: "Post opening balances?" }));
    expect(commands(world)).toEqual([]);
    await user.click(dialog.getByRole("button", { name: "Post" }));
    expect(await screen.findByRole("table", { name: "Trial balance" })).toBeVisible();
    expect(screen.getByRole("link", { name: "Orbit Traders" })).toBeVisible();
    expect(commands(world)).toMatchObject([
      {
        operation: "setup.opening.post",
        payload: {
          as_of_date: "2026-04-01",
          lines: [
            { account_number: "1000", debit: "700" },
            { account_number: "1200", debit: "300" },
            { account_number: "3000", credit: "1000" },
          ],
          receivables: [
            {
              party_id: "p-orbit",
              reference: "INV-7",
              document_date: "2026-03-01",
              due_date: "2026-03-31",
              amount: "300",
            },
          ],
          payables: [],
        },
      },
    ]);
  });

  it("records a posting once when the connection drops after it", async () => {
    const user = userEvent.setup();
    show();
    await enter(user);
    await waitFor(() => expect(post()).toBeEnabled());
    await user.click(post());
    world.dropNext = true;
    const dialog = within(screen.getByRole("dialog", { name: "Post opening balances?" }));
    await user.click(dialog.getByRole("button", { name: "Post" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent("recorded once, not twice");
    await user.click(dialog.getByRole("button", { name: "Post" }));
    expect(await screen.findByRole("table", { name: "Trial balance" })).toBeVisible();
    const [first, second] = commands(world);
    expect(second?.key).toBe(first?.key);
    expect(world.posted).not.toBeNull();
  });

  it("reverses with a reason, and can post the same figures again as a new act", async () => {
    const user = userEvent.setup();
    show();
    await enter(user);
    await waitFor(() => expect(post()).toBeEnabled());
    await user.click(post());
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Post" }));
    await screen.findByRole("table", { name: "Trial balance" });

    world.paid = ["INV-7"];
    await user.click(screen.getByRole("button", { name: "Reverse" }));
    const dialog = within(screen.getByRole("dialog", { name: "Reverse opening balances?" }));
    expect(dialog.getByRole("button", { name: "Reverse" })).toBeDisabled();
    await user.type(dialog.getByLabelText("Reason"), "Wrong year");
    await user.click(dialog.getByRole("button", { name: "Reverse" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "Already paid or settled: INV-7. Undo that before reversing the opening balances.",
    );

    world.paid = [];
    await user.click(dialog.getByRole("button", { name: "Reverse" }));
    await screen.findByRole("textbox", { name: "Debit, 1000 Cash" });
    expect(screen.getByRole("textbox", { name: "Debit, 1000 Cash" })).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Reversed before" }));
    expect(screen.getByText("Wrong year")).toBeVisible();

    await enter(user);
    await waitFor(() => expect(post()).toBeEnabled());
    await user.click(post());
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Post" }));
    await screen.findByRole("table", { name: "Trial balance" });
    const posts = commands(world).filter(({ operation }) => operation === "setup.opening.post");
    expect(posts).toHaveLength(2);
    expect(posts[1]?.key).not.toBe(posts[0]?.key);
    expect(world.posted?.batch_id).toBe("batch-2");
  }, 20_000);

  it("keeps what was typed while the person is on another screen", async () => {
    const user = userEvent.setup();
    show();
    await user.type(await screen.findByRole("textbox", { name: "Debit, 1000 Cash" }), "42");
    cleanup();
    show();
    expect(await screen.findByRole("textbox", { name: "Debit, 1000 Cash" })).toHaveValue("42");
    cleanup();
    // Another workspace, or signing out, starts clean.
    clearWorkspace();
    world = serveSetup();
    show();
    expect(await screen.findByRole("textbox", { name: "Debit, 1000 Cash" })).toHaveValue("");
  });

  it("puts both boxes under the account's name on a phone", async () => {
    const restore = onPhone();
    show();
    const debit = await screen.findByRole("textbox", { name: "Debit, 1000 Cash" });
    expect(debit.closest("td")).toHaveTextContent("Cash");
    expect(debit).toHaveAttribute("placeholder", "Debit");
    restore();
  });
});

describe("FirmTemplatesPage", () => {
  const show = () => mount(<FirmTemplatesPage />, "/app/firm/templates");

  it("saves the open workspace's chart and choices under a name", async () => {
    const user = userEvent.setup();
    inFirm();
    world.notNeeded = ["bank_account"];
    show();
    await user.click(await screen.findByRole("button", { name: "Save this workspace’s chart" }));
    const dialog = within(screen.getByRole("dialog", { name: "Save as template" }));
    expect(await dialog.findByText("Open books · 7 accounts")).toBeVisible();
    expect(dialog.getByRole("checkbox", { name: "Bank account" })).toBeChecked();
    await user.click(dialog.getByRole("checkbox", { name: "Opening balances" }));
    await user.type(dialog.getByLabelText("Name"), "Traders");
    await user.click(dialog.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("table", { name: "Templates" })).toHaveTextContent("Traders");
    expect(world.templates.f1).toMatchObject([
      { name: "Traders", not_needed: ["bank_account", "opening_balances"] },
    ]);
    expect(world.templates.f1?.[0]?.accounts).toHaveLength(7);
  });

  it("replaces the template of the same name, at the version that was read", async () => {
    const user = userEvent.setup();
    inFirm();
    world.templates.f1 = [template()];
    show();
    await user.click(await screen.findByRole("button", { name: "Save as template" }));
    const dialog = within(screen.getByRole("dialog", { name: "Save as template" }));
    await user.type(await dialog.findByLabelText("Name"), "traders");
    await user.click(dialog.getByRole("button", { name: "Replace" }));
    await waitFor(() => expect(world.templates.f1?.[0]?.version).toBe(4));
    expect(world.templates.f1).toHaveLength(1);
    expect(world.templates.f1?.[0]?.name).toBe("Traders");
  });

  it("shows a template's accounts and archives it after a confirmation", async () => {
    const user = userEvent.setup();
    inFirm();
    world.templates.f1 = [template()];
    show();
    await user.click(await screen.findByRole("button", { name: "Traders" }));
    const accounts = await screen.findByRole("table", { name: "Traders accounts" });
    expect(accounts).toHaveTextContent("5100FreightExpense");
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Archive Traders" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Archive" }));
    expect(await screen.findByText("No templates yet.")).toBeVisible();
  });

  it("lets staff read and change nothing", async () => {
    inFirm("STAFF");
    world.templates.f1 = [template()];
    show();
    await screen.findByRole("button", { name: "Traders" });
    expect(screen.queryByRole("button", { name: "Save as template" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Archive Traders" })).toBeNull();
  });
});
