import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { parentScreen, showsBack } from "../../app/back";
import { clearWorkspace } from "../../lib/active-workspace";
import { OPEN_TENANT, commands as sentBy, mount, serveSetup } from "../setup/testServer";
import { RecurringDetailPage, RecurringNewPage, RecurringPage } from "./RecurringPages";
import { RemindersPage, scheduleOf } from "./RemindersPage";
import { SendPage } from "./SendPage";
import { SenderPage } from "./SenderPage";
import {
  HEADER,
  delivery,
  link,
  respondSending,
  sendingWorld,
  template,
  type SendingWorld,
} from "./standIn";

let world: SendingWorld;
const commands = () => sentBy(world.setup);

beforeEach(() => {
  localStorage.clear();
  world = sendingWorld(serveSetup());
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => OPEN_TENANT,
    fetchImpl: vi.fn((input: RequestInfo | URL, init?: RequestInit) =>
      respondSending(world, input, init),
    ) as typeof fetch,
  });
});
afterEach(() => {
  toast.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("where the sending screens sit", () => {
  it("gives each sub screen a Back to what it belongs to", () => {
    expect(parentScreen("/app/money/invoices/i1/send")).toBe("/app/money/invoices/i1");
    expect(parentScreen("/app/sales/recurring/rt-1")).toBe("/app/sales/recurring");
    expect(parentScreen("/app/sales/recurring/new")).toBe("/app/sales/recurring");
    expect(parentScreen("/app/settings/sender")).toBe("/app/settings");
    expect(showsBack("/app/settings/sender", "", false)).toBe(true);
  });
});

describe("SendPage", () => {
  const show = () => mount(<SendPage headerId={HEADER} />, `/app/money/invoices/${HEADER}/send`);

  it("sends only after a confirmation that names the address and the amount", async () => {
    const user = userEvent.setup();
    show();
    expect(await screen.findByText("Not sent yet.")).toBeVisible();
    expect(screen.getByText("To ap@orbit.example")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Send" }));
    const dialog = within(screen.getByRole("dialog", { name: "Send INV-7?" }));
    expect(dialog.getByText("To ap@orbit.example · ₹1,17,705.01")).toBeVisible();
    expect(commands()).toEqual([]);
    await user.click(dialog.getByRole("button", { name: "Send" }));
    const table = await screen.findByRole("table", { name: "Emails" });
    expect(table).toHaveTextContent("Queued");
    expect(commands()).toMatchObject([
      {
        operation: "document_delivery.dispatch",
        payload: { header_id: HEADER, channel: "EMAIL", purpose: null },
      },
    ]);
  });

  it("sends again as a new email, never as the first one", async () => {
    const user = userEvent.setup();
    world.deliveries = [delivery()];
    show();
    await user.click(await screen.findByRole("button", { name: "Send again" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(commands()).toHaveLength(1));
    expect(commands()[0]?.payload).toMatchObject({
      purpose: expect.stringMatching(/^RESEND-\d{10}$/),
    });
  });

  it("says why an email was not sent and tries it again", async () => {
    const user = userEvent.setup();
    world.deliveries = [
      delivery({ status: "DEAD", reason: "send_failed:mail_gateway_refused", link_views: 0 }),
      delivery({ intent_id: "d-0", purpose: "REMINDER" }),
    ];
    show();
    const table = await screen.findByRole("table", { name: "Emails" });
    expect(table).toHaveTextContent("Not sentThe email address was refused.");
    expect(table).toHaveTextContent("SentOpened 2 times");
    await user.click(within(table).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(table).toHaveTextContent("Queued"));
    expect(commands()).toMatchObject([
      { operation: "document_delivery.requeue", payload: { intent_id: "d-1" } },
    ]);
  });

  it("does not send to a customer who asked for no email", async () => {
    world.preferences = { reminders_blocked: true, all_blocked: true, events: [] };
    show();
    expect(await screen.findByText("Orbit Traders asked not to receive email.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Send a reminder" })).toBeDisabled();
  });

  it("asks for an address first when there is none", async () => {
    world.customerEmail = null;
    show();
    expect(
      await screen.findByRole("link", { name: "Add an email address for Orbit Traders" }),
    ).toHaveAttribute("href", "/app/tools/customers/p-orbit");
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  });

  it("offers a reminder only while something is owed", async () => {
    const user = userEvent.setup();
    show();
    await user.click(await screen.findByRole("button", { name: "Send a reminder" }));
    const dialog = within(screen.getByRole("dialog", { name: "Send a reminder?" }));
    expect(dialog.getByText("To ap@orbit.example · ₹1,17,705.01 owed")).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "Send" }));
    await waitFor(() =>
      expect(commands()).toMatchObject([
        { operation: "receivables.reminder.send", payload: { open_item_id: "oi-1" } },
      ]),
    );
  });

  it("makes a customer link, copies it and can turn it off", async () => {
    const user = userEvent.setup();
    const copied = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
    world.owed = false;
    world.links = [link({ state: "EXPIRED", url: null })];
    show();
    await screen.findByText("Not sent yet.");
    expect(screen.queryByRole("region", { name: "Customer links" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Send a reminder" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Copy a customer link" }));
    await waitFor(() => expect(copied).toHaveBeenCalledWith("https://books.example/d/l-2"));
    const region = within(await screen.findByRole("region", { name: "Customer links" }));
    await user.click(region.getByRole("button", { name: /^Turn off the link/ }));
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Customer links" })).toBeNull(),
    );
  });

  it("says why sending is not possible here, in words", async () => {
    const user = userEvent.setup();
    world.setup.refusals["document_delivery.dispatch"] = {
      status: 409,
      code: "FEATURE_UNAVAILABLE",
      reason: "email_not_configured",
    };
    show();
    await screen.findByText("Not sent yet.");
    await user.click(screen.getByRole("button", { name: "Send" }));
    const dialog = within(screen.getByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Send" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "Email is not set up for this app yet.",
    );
  });

  it("will not send a draft", async () => {
    world.invoiceStatus = "DRAFT";
    show();
    expect(await screen.findByText("Issue it first.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
  });
});

describe("SenderPage", () => {
  const show = () => mount(<SenderPage />, "/app/settings/sender");

  it("saves what was typed, with blanks left out, over the version that was read", async () => {
    const user = userEvent.setup();
    show();
    const save = await screen.findByRole("button", { name: "Save" });
    expect(save).toBeDisabled();
    await user.type(screen.getByLabelText("Business name"), " Aster Studio ");
    await user.type(screen.getByLabelText("Street"), "12 Lake Road{enter}{enter}Baner");
    await user.type(screen.getByLabelText("Country"), "in");
    await user.type(screen.getByLabelText("Branch"), "Pune");
    // A bank with no account number is not somewhere to pay.
    expect(screen.getByText("Enter the account number.")).toBeVisible();
    expect(save).toBeDisabled();
    await user.type(screen.getByLabelText("Account number"), "0012");
    await user.click(save);
    await waitFor(() => expect(world.sender.revision).toBe(1));
    expect(commands()[0]?.payload).toMatchObject({
      business_name: "Aster Studio",
      address_lines: ["12 Lake Road", "Baner"],
      country: "IN",
      phone: null,
      bank: { account_number: "0012", branch: "Pune", bank_name: null },
      expected_revision: 0,
    });
    expect(commands()[0]?.payload).not.toHaveProperty("logo_base64");
  });

  it("adds a small logo and refuses a large one before sending it", async () => {
    const user = userEvent.setup();
    world.sender = {
      revision: 2,
      profile: { business_name: "Aster Studio" },
      logo: null,
    };
    show();
    const picker = await screen.findByLabelText("Add a logo");
    await user.upload(
      picker,
      new File([new Uint8Array(41 * 1024)], "big.png", { type: "image/png" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent("at most 40 KB");
    const small = Object.assign(new File(["logo"], "logo.png", { type: "image/png" }), {
      arrayBuffer: async () => new TextEncoder().encode("logo").buffer,
    });
    await user.upload(picker, small);
    expect(await screen.findByRole("img", { name: "Logo" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(world.sender.logo?.base64).toBe(btoa("logo")));
  });

  it("says which detail was refused", async () => {
    const user = userEvent.setup();
    world.sender = { revision: 1, profile: { business_name: "Aster" }, logo: null };
    world.setup.refusals["commercial.sender_profile.save"] = {
      status: 403,
      code: "FORBIDDEN",
      reason: "sender_profile_invalid:upi_id:expected_name_at_handle",
    };
    show();
    await user.type(await screen.findByLabelText("UPI ID"), "aster");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Enter the UPI ID as name@handle.");
    // Nothing typed is lost.
    expect(screen.getByLabelText("UPI ID")).toHaveValue("aster");
  });
});

describe("RemindersPage", () => {
  const show = () => mount(<RemindersPage />, "/app/sales/reminders");

  it("suggests a schedule, sends nothing until it is saved and turned on", async () => {
    const user = userEvent.setup();
    show();
    const toggle = await screen.findByRole("switch", { name: "Automatic reminders" });
    expect(screen.getByText("Automatic reminders are off")).toBeVisible();
    expect(toggle).toBeDisabled();
    expect(screen.getByRole("textbox", { name: "Days, reminder 1" })).toHaveValue("3");
    await user.click(screen.getByRole("button", { name: "Save schedule" }));
    await waitFor(() =>
      expect(screen.getByRole("switch", { name: "Automatic reminders" })).toBeEnabled(),
    );
    expect(commands()[0]?.payload).toEqual({
      stages: [
        { offset_days: -3, tone: "FRIENDLY" },
        { offset_days: 7, tone: "FIRM" },
        { offset_days: 30, tone: "FINAL" },
      ],
      minimum_open_amount: "0",
      send_hour: 10,
      expected_revision: 0,
    });

    await user.click(screen.getByRole("switch", { name: "Automatic reminders" }));
    const dialog = within(screen.getByRole("dialog", { name: "Turn reminders on?" }));
    expect(world.policy.active).toBe(false);
    await user.click(dialog.getByRole("button", { name: "Turn on" }));
    expect(await screen.findByText("Automatic reminders are on")).toBeVisible();
    // Off needs no question.
    await user.click(screen.getByRole("switch", { name: "Automatic reminders" }));
    expect(await screen.findByText("Automatic reminders are off")).toBeVisible();
  });

  it("puts reminders in order and refuses two on one day", () => {
    const stage = (days: string, side: string) => ({
      key: 1,
      days,
      side,
      tone: "FRIENDLY" as const,
    });
    expect(scheduleOf([stage("7", "after"), stage("3", "before")], "1,000", "9")).toEqual({
      policy: {
        stages: [
          { offset_days: -3, tone: "FRIENDLY" },
          { offset_days: 7, tone: "FRIENDLY" },
        ],
        minimum_open_amount: "1000",
        send_hour: 9,
      },
    });
    const same = scheduleOf([stage("0", "before"), stage("0", "after")], "", "9");
    expect(same).toEqual({ problem: "Two reminders fall on the same day." });
    expect(scheduleOf([stage("61", "before")], "", "9")).toHaveProperty("problem");
    expect(scheduleOf([stage("x", "after")], "", "9")).toHaveProperty("problem");
  });

  it("shows what is next, and why an invoice is left alone", async () => {
    world.policy = { ...world.policy, revision: 1, policy: world.policy.suggested, active: true };
    const item = {
      open_item_id: "oi-1",
      header_id: HEADER,
      document_number: "INV-7",
      party_id: "p-orbit",
      party_name: "Orbit Traders",
      currency: "INR",
      open_amount: "117705.0100",
      due_date: "2026-12-18",
    };
    world.upcoming.items = [
      { ...item, send: { offset_days: 7, tone: "FIRM" }, skip_reason: null },
      {
        ...item,
        open_item_id: "oi-2",
        document_number: "INV-9",
        send: null,
        skip_reason: "recipient_missing",
      },
    ];
    show();
    const table = await screen.findByRole("table", { name: "Next reminders" });
    expect(table).toHaveTextContent("Firm · 7 days after");
    expect(table).toHaveTextContent("This customer has no email address.");
    expect(within(table).getByRole("link", { name: "INV-7" })).toHaveAttribute(
      "href",
      `/app/money/invoices/${HEADER}`,
    );
  });

  it("says when mail cannot be sent from here, and does not offer to turn it on", async () => {
    world.policy = {
      ...world.policy,
      revision: 1,
      policy: world.policy.suggested,
      unavailable_reason: "email_not_configured",
    };
    show();
    expect(await screen.findByText("Email is not set up for this app yet.")).toBeVisible();
    expect(screen.getByRole("switch", { name: "Automatic reminders" })).toBeDisabled();
  });
});

describe("recurring invoices", () => {
  it("lists each with how often, what is next and its state in words", async () => {
    world.templates = [template(), template({ template_id: "rt-2", lifecycle: "SUSPENDED" })];
    mount(<RecurringPage />, "/app/sales/recurring");
    const table = await screen.findByRole("table", { name: "Recurring invoices" });
    const [, first, second] = within(table).getAllByRole("row");
    expect(first).toHaveTextContent("Orbit TradersEvery monthJan 1, 2027Active₹25,000.00");
    expect(second).toHaveTextContent("Paused");
  });

  it("makes one from a customer, dates and lines, then opens it", async () => {
    const user = userEvent.setup();
    mount(<RecurringNewPage />, "/app/sales/recurring/new");
    const save = await screen.findByRole("button", { name: "Save" });
    await waitFor(() => expect(save).toBeEnabled());
    await user.click(save);
    expect(screen.getByText("Choose a customer.")).toBeVisible();
    expect(screen.getByText("Say what it is for.")).toBeVisible();
    expect(commands()).toEqual([]);

    await user.click(screen.getByLabelText("Customer"));
    await user.click(await screen.findByText("Orbit Traders"));
    await user.type(screen.getByLabelText("For"), "Monthly retainer");
    await user.type(screen.getByLabelText("Price"), "25,000");
    expect(screen.getByText("₹25,000.00")).toBeVisible();
    await user.click(save);
    await waitFor(() => expect(window.location.pathname).toBe("/app/sales/recurring/rt-1"));
    const [create, lines] = commands();
    expect(create).toMatchObject({
      operation: "projects.recurring.create",
      payload: {
        party_id: "p-orbit",
        frequency: "MONTHLY",
        currency: "INR",
        book_id: "book-1",
        generation_mode: "DRAFT",
        end_date: null,
        cycles_total: null,
      },
    });
    expect(lines).toMatchObject({
      operation: "projects.recurring.add_version",
      payload: {
        spec: {
          lines: [
            {
              description: "Monthly retainer",
              quantity: "1",
              unit_price: "25000",
              tax_code: null,
            },
          ],
        },
      },
    });
  });

  it("changes lines from the next period on, keeping what the boxes do not show", async () => {
    const user = userEvent.setup();
    world.templates = [template()];
    mount(<RecurringDetailPage id="rt-1" />, "/app/sales/recurring/rt-1");
    await user.click(await screen.findByRole("button", { name: "Change lines" }));
    const dialog = within(screen.getByRole("dialog", { name: "Change lines" }));
    await user.clear(dialog.getByLabelText("Price"));
    await user.type(dialog.getByLabelText("Price"), "30000");
    await user.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(commands()).toHaveLength(1));
    expect(commands()[0]?.payload).toMatchObject({
      template_id: "rt-1",
      effective_from: "2027-01-01",
      spec: { lines: [{ unit_price: "30000", tax_code: "GST18", account_id: "acc-4000" }] },
    });
  });

  it("pauses, resumes and cancels, each after saying what stops", async () => {
    const user = userEvent.setup();
    world.templates = [template()];
    mount(<RecurringDetailPage id="rt-1" />, "/app/sales/recurring/rt-1");
    await user.click(await screen.findByRole("button", { name: "Pause" }));
    let dialog = within(screen.getByRole("dialog", { name: "Pause this?" }));
    await user.click(dialog.getByRole("button", { name: "Pause" }));
    await user.click(await screen.findByRole("button", { name: "Resume" }));
    dialog = within(screen.getByRole("dialog", { name: "Resume this?" }));
    await user.click(dialog.getByRole("button", { name: "Resume" }));
    await user.click(await screen.findByRole("button", { name: "Cancel it" }));
    dialog = within(screen.getByRole("dialog", { name: "Cancel this recurring invoice?" }));
    await user.click(dialog.getByRole("button", { name: "Cancel it" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Change lines" })).toBeNull());
    expect(commands().map(({ payload }) => payload)).toMatchObject([
      { transition: "SUSPEND", expected_version: 4 },
      { transition: "RESUME", expected_version: 5 },
      { effective: "IMMEDIATE", expected_version: 6 },
    ]);
  });

  it("links each period to its draft, and says when one was not made", async () => {
    world.templates = [template()];
    const occurrence = {
      occurrence_key: "k",
      occurrence_index: 1,
      period_end: "2026-12-31",
      template_version_no: 1,
      expected_amount: "25000.0000",
      currency: "INR",
      failure_reason: null,
      generated_at: null,
      document_number: null,
      approval_id: null,
    };
    world.occurrences = [
      {
        ...occurrence,
        occurrence_id: "o-2",
        period_start: "2026-12-01",
        state: "GENERATED",
        header_id: "h-2",
        document_status: "DRAFT",
      },
      {
        ...occurrence,
        occurrence_id: "o-1",
        period_start: "2026-11-01",
        state: "FAILED",
        header_id: null,
        document_status: null,
      },
    ];
    mount(<RecurringDetailPage id="rt-1" />, "/app/sales/recurring/rt-1");
    const table = await screen.findByRole("table", { name: "Invoices made" });
    expect(within(table).getByRole("link", { name: "Dec 1, 2026" })).toHaveAttribute(
      "href",
      "/app/money/invoices/h-2/edit",
    );
    expect(table).toHaveTextContent("Nov 1, 2026Not made");
  });
});
