import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  ApiError,
  resetClientEnvironment,
  type ClientImport,
  type ImportFile,
  type ImportReview,
} from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { clearWorkspace } from "../../lib/active-workspace";
import { data, json, mount, page, serve, type Call } from "../lists/testTransport";
import { usedTwice } from "./FileDialog";
import { ImportPage } from "./ImportPage";
import { ImportsPage } from "./ImportsPage";
import { importMessage } from "./api";

const ROOT = "/api/v2/finance/imports";

afterEach(() => {
  toast.clear();
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
  window.history.replaceState({}, "", "/");
});

const file = (over: Partial<ImportFile> = {}): ImportFile => ({
  id: "f-1",
  name: "trial balance.csv",
  role: "trial_balance",
  state: "read",
  confirmed: false,
  rows: 40,
  fields: ["name", "debit", "credit", "date"],
  layout: {
    heading_row: 1,
    headings: ["Ledger", "Dr", "Cr", "On"],
    sample: [["Cash", "5.00", "", "03/04/2026"]],
    suggested: { name: 0, debit: 1, credit: 1 },
    date_order: null,
  },
  settings: {},
  problems: ["Row 12: the amount is not a number."],
  skipped: [],
  ...over,
});
const item = (over: Partial<ClientImport> = {}): ClientImport => ({
  id: "i-1",
  source: "zoho",
  as_of_date: "2026-03-31",
  state: "open",
  problem: null,
  batch_id: null,
  created_at: "2026-12-20T00:00:00Z",
  updated_at: "2026-12-20T00:00:00Z",
  files: [file()],
  ...over,
});
const review = (over: Partial<ImportReview> = {}): ImportReview => ({
  can_post: true,
  digest: "d-1",
  problems: [],
  problem_count: 0,
  notes: [],
  totals: {
    debit: "500.0000",
    credit: "500.0000",
    difference: "0.0000",
    receivables: "120.0000",
    payables: "80.0000",
    receivable_control: "120.0000",
    payable_control: "75.0000",
  },
  accounts: { all: 40, new: 12 },
  contacts: { all: 9, new: 1 },
  open_invoices: 2,
  open_bills: 1,
  advances: [],
  advance_count: 0,
  ...over,
});

function world(handler: (call: Call) => Response | undefined) {
  return serve((call) => {
    const own = handler(call);
    if (own) return own;
    if (call.name === "context/get_entity_profile") return data({ functional_currency: "INR" });
    if (call.name === `${ROOT}/formats`)
      return data({
        sources: [
          {
            source: "zoho",
            files: [
              {
                role: "trial_balance",
                how: "The Trial Balance report, exported.",
                documented: false,
                fields: [],
              },
            ],
          },
          {
            source: "tally",
            files: [
              {
                role: "masters",
                how: "Export > Masters.",
                documented: true,
                undocumented: "Which sign is a debit.",
                fields: [],
              },
            ],
          },
        ],
      });
    if (call.name.startsWith(`${ROOT}/i-1/review/`))
      return data({ items: [], total: 0, offset: 0 });
    return undefined;
  });
}
const sent = (server: { calls: Call[] }, path: string) =>
  server.calls.filter((c) => c.name === `${ROOT}${path}` && c.method === "POST");

it("starts an import for a product and a last day, in the open book", async () => {
  const server = world((call) =>
    call.name === ROOT
      ? call.method === "GET"
        ? data({ items: [] })
        : data(item({ source: "tally", files: [] }))
      : undefined,
  );
  const user = userEvent.setup();
  mount(<ImportsPage />);
  await screen.findByText(/Bring books in from Tally/);
  await user.click(screen.getAllByRole("button", { name: "New import" }).at(-1)!);
  const dialog = within(await screen.findByRole("dialog", { name: "Import books" }));
  await waitFor(() => expect(dialog.getByRole("button", { name: "Continue" })).toBeEnabled());
  await user.click(dialog.getByRole("button", { name: "Continue" }));
  expect(dialog.getByText("Choose the last day.")).toBeVisible();
  expect(sent(server, "")).toHaveLength(0);
  await user.type(dialog.getByRole("textbox", { name: /Last day in the old books/ }), "03/31/2026");
  await user.tab();
  await user.click(dialog.getByRole("button", { name: "Continue" }));
  await waitFor(() => expect(window.location.pathname).toBe("/app/setup/import/i-1"));
  expect(sent(server, "")[0]!.body).toEqual({ source: "tally", as_of_date: "2026-03-31" });
});

it("calls the columns suggestions, and counts a file only once a person confirms it", async () => {
  let current = item();
  const server = world((call) => {
    if (call.name === `${ROOT}/i-1`) return data(current);
    if (call.name === `${ROOT}/i-1/review`) return data(review());
    if (call.name === `${ROOT}/i-1/files/f-1`) {
      current = item({ files: [file({ confirmed: true })] });
      return data(current);
    }
    return undefined;
  });
  const user = userEvent.setup();
  mount(<ImportPage importId="i-1" />);
  expect(
    await screen.findByText(
      "How each file was read is our suggestion. A file counts only once you have checked it.",
    ),
  ).toBeVisible();
  expect(screen.getByText("Needs your check")).toBeVisible();
  expect(screen.getByText("Check 1 file to see the review")).toBeVisible();
  // Nothing is reviewed from a file nobody has checked.
  expect(server.calls.some((c) => c.name.endsWith("/review"))).toBe(false);
  expect(screen.queryByRole("button", { name: "Approve and post" })).toBeNull();

  await user.click(screen.getByRole("button", { name: "Check trial balance.csv" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Check trial balance.csv" }));
  expect(dialog.getByText(/We guessed what each column is/)).toBeVisible();
  expect(dialog.getByRole("region", { name: "First rows of the file" })).toHaveTextContent(
    "Cash5.0003/04/2026",
  );
  await user.click(dialog.getByRole("combobox", { name: "Date" }));
  await user.click(await screen.findByRole("option", { name: "On" }));
  await user.click(dialog.getByRole("button", { name: "Confirm" }));
  // The suggestion used one column twice, and the dates can be read two ways.
  expect(dialog.getByText("Another field uses this column.")).toBeVisible();
  expect(dialog.getByText("Choose how dates are written.")).toBeVisible();
  expect(sent(server, "/i-1/files/f-1")).toHaveLength(0);
  await user.click(dialog.getByRole("combobox", { name: "Credit" }));
  await user.click(await screen.findByRole("option", { name: "Cr" }));
  await user.click(dialog.getByRole("combobox", { name: /Dates are written/ }));
  await user.click(await screen.findByRole("option", { name: /Day first/ }));
  await user.click(dialog.getByRole("button", { name: "Confirm" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent(server, "/i-1/files/f-1")[0]!.body).toEqual({
    settings: { columns: { name: 0, debit: 1, credit: 2, date: 3 }, date_order: "day" },
    confirmed: true,
  });
  expect(await screen.findByText("Checked")).toBeVisible();
  expect(await screen.findByRole("button", { name: "Approve and post" })).toBeEnabled();
});

it("asks which sign is a debit in a Tally file", async () => {
  const tally = item({
    source: "tally",
    files: [file({ role: "masters", name: "Masters.xml", fields: [], layout: {}, problems: [] })],
  });
  const server = world((call) =>
    call.name === `${ROOT}/i-1` || call.name === `${ROOT}/i-1/files/f-1` ? data(tally) : undefined,
  );
  const user = userEvent.setup();
  mount(<ImportPage importId="i-1" />);
  await user.click(await screen.findByRole("button", { name: "Check Masters.xml" }));
  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByRole("radio", { name: /Below zero is a debit/ })).toBeChecked();
  await user.click(dialog.getByRole("radio", { name: /Below zero is a credit/ }));
  await user.click(dialog.getByRole("button", { name: "Confirm" }));
  await waitFor(() =>
    expect(sent(server, "/i-1/files/f-1")[0]!.body).toEqual({
      settings: { negative_is_debit: false },
      confirmed: true,
    }),
  );
});

it("uploads a file for its purpose and waits while it is read", async () => {
  vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue({ id: "media-1" } as never);
  const server = world((call) => {
    if (call.name === `${ROOT}/i-1`) return data(item({ files: [] }));
    if (call.name === `${ROOT}/i-1/files`)
      return data(item({ files: [file({ state: "waiting" })] }));
    return undefined;
  });
  mount(<ImportPage importId="i-1" />);
  await screen.findByText("Add trial balance");
  fireEvent.change(document.querySelector('input[type="file"]')!, {
    target: { files: [new File(["a"], "tb.csv", { type: "text/csv" })] },
  });
  expect(await screen.findByText("Being read")).toBeVisible();
  expect(screen.getByText("The files are being read")).toBeVisible();
  expect(sent(server, "/i-1/files")[0]!.body).toEqual({
    media_id: "media-1",
    role: "trial_balance",
  });
});

const checkedItem = item({ files: [file({ confirmed: true, problems: [] })] });

it("lists what does not add up and will not post it", async () => {
  world((call) => {
    if (call.name === `${ROOT}/i-1`) return data(checkedItem);
    if (call.name === `${ROOT}/i-1/review`)
      return data(
        review({
          can_post: false,
          problems: ["Unpaid bills do not match the suppliers’ balance."],
          problem_count: 5,
        }),
      );
    return undefined;
  });
  mount(<ImportPage importId="i-1" />);
  expect(await screen.findByText("5 things to fix first")).toBeVisible();
  expect(screen.getByText("And 4 more")).toBeVisible();
  expect(screen.getByText("The suppliers’ balance is ₹75.00")).toBeVisible();
  expect(screen.getByText("Matches the customers’ balance")).toBeVisible();
  expect(screen.getByText("Balanced")).toBeVisible();
  expect(screen.getByText("12 new accounts of 40")).toBeVisible();
  expect(screen.getByRole("button", { name: "Approve and post" })).toBeDisabled();
});

it("maps an account to one that is here, and reviews again", async () => {
  const account = {
    key: "k-cash",
    source_number: null,
    source_name: "Petty cash",
    source_type: "Cash",
    balance: "500.0000",
    account_number: null,
    account_name: "",
    new: false,
    chosen: false,
  };
  const server = world((call) => {
    if (call.name === `${ROOT}/i-1`) return data(checkedItem);
    if (call.name === `${ROOT}/i-1/review`) return data(review({ can_post: false }));
    if (call.name === `${ROOT}/i-1/review/accounts`)
      return data({ items: [account], total: 1, offset: 0 });
    if (call.name === `${ROOT}/i-1/choices`) return data(review({ digest: "d-2" }));
    if (call.name === "core/search_accounts")
      return page([{ id: "a-1", account_number: "1000", account_name: "Cash", is_active: true }]);
    return undefined;
  });
  const user = userEvent.setup();
  mount(<ImportPage importId="i-1" />);
  expect(await screen.findByText("Choose where it goes")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Change where Petty cash goes" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Where Petty cash goes" }));
  await user.click(dialog.getByRole("button", { name: "Save" }));
  expect(dialog.getByText("Choose an account.")).toBeVisible();
  await user.click(dialog.getByRole("combobox", { name: /Account/ }));
  await user.click(await screen.findByRole("option", { name: /Cash/ }));
  await user.click(dialog.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent(server, "/i-1/choices")[0]!.body).toEqual({
    accounts: { "k-cash": { action: "use", number: "1000" } },
  });
  // The answer is the new review: posting is open, and approves that one.
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Approve and post" })).toBeEnabled(),
  );
});

it("puts a contact the import would make onto one that is here", async () => {
  const contact = {
    key: "k-dune",
    name: "Dune Logistic",
    customer: false,
    vendor: true,
    party_id: null,
    new: true,
    chosen: false,
    notes: null,
  };
  const server = world((call) => {
    if (call.name === `${ROOT}/i-1`) return data(checkedItem);
    if (call.name === `${ROOT}/i-1/review`) return data(review({}));
    if (call.name === `${ROOT}/i-1/review/contacts`)
      return data({ items: [contact], total: 1, offset: 0 });
    if (call.name === `${ROOT}/i-1/choices`) return data(review({ digest: "d-2" }));
    if (call.name === "commercial/search_parties")
      return page([{ party_id: "p-9", display_name: "Dune Logistics", email: null }]);
    return undefined;
  });
  const user = userEvent.setup();
  mount(<ImportPage importId="i-1" />);
  await user.click(await screen.findByRole("tab", { name: "Contacts" }));
  await user.click(await screen.findByRole("button", { name: "Change where Dune Logistic goes" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Where Dune Logistic goes" }));
  expect(dialog.getByRole("radio", { name: "A new contact" })).toBeChecked();
  await user.click(dialog.getByRole("radio", { name: "A contact here" }));
  await user.click(dialog.getByRole("button", { name: "Save" }));
  expect(dialog.getByText("Choose a contact.")).toBeVisible();
  await user.click(dialog.getByRole("combobox", { name: /Contact/ }));
  await user.click(await screen.findByRole("option", { name: /Dune Logistics/ }));
  await user.click(dialog.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent(server, "/i-1/choices")[0]!.body).toEqual({
    contacts: { "k-dune": { action: "use", party_id: "p-9" } },
  });
});

it("posts the review that was approved, and reviews again when the books moved", async () => {
  let current = checkedItem;
  let moved = true;
  const server = world((call) => {
    if (call.name === `${ROOT}/i-1`) return data(current);
    if (call.name === `${ROOT}/i-1/review`) return data(review({ digest: moved ? "d-1" : "d-2" }));
    if (call.name === `${ROOT}/i-1/post`) {
      if (moved) {
        moved = false;
        return json(
          {
            error: {
              code: "VERSION_CONFLICT",
              reason: "the import or the books changed since this review; review it again",
            },
          },
          409,
        );
      }
      current = item({ ...checkedItem, state: "posting" });
      return data(current);
    }
    return undefined;
  });
  const user = userEvent.setup();
  mount(<ImportPage importId="i-1" />);
  const post = await screen.findByRole("button", { name: "Approve and post" });
  await waitFor(() => expect(post).toBeEnabled());
  await user.click(post);
  let dialog = within(await screen.findByRole("dialog", { name: "Post these books?" }));
  await user.click(dialog.getByRole("button", { name: "Approve and post" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "The import or the books changed since this review; review it again.",
  );
  expect(dialog.queryByRole("button", { name: "Approve and post" })).toBeNull();
  await user.click(dialog.getByRole("button", { name: "Review again" }));
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Approve and post" })).toBeEnabled(),
  );
  await user.click(screen.getByRole("button", { name: "Approve and post" }));
  dialog = within(await screen.findByRole("dialog", { name: "Post these books?" }));
  await user.click(dialog.getByRole("button", { name: "Approve and post" }));
  expect(await screen.findByText("Posting the books")).toBeVisible();
  expect(sent(server, "/i-1/post").map((c) => c.body)).toEqual([
    { digest: "d-1" },
    { digest: "d-2" },
  ]);
});

it("undoes a posted import with a reason, and says why an undo did not happen", async () => {
  let current = item({
    state: "posted",
    problem: "Invoice INV-7 has been paid. Undo that payment first.",
  });
  const server = world((call) => {
    if (call.name === `${ROOT}/i-1`) return data(current);
    if (call.name === `${ROOT}/i-1/reverse`) {
      current = item({ state: "reversing" });
      return data(current);
    }
    return undefined;
  });
  const user = userEvent.setup();
  mount(<ImportPage importId="i-1" />);
  expect(await screen.findByText("Books posted")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent(
    "It was not undone. Invoice INV-7 has been paid. Undo that payment first.",
  );
  await user.click(screen.getAllByRole("button", { name: "Undo import" })[0]!);
  const dialog = within(await screen.findByRole("dialog", { name: "Undo this import?" }));
  await user.click(dialog.getByRole("button", { name: "Undo import" }));
  expect(dialog.getByText("Say why.")).toBeVisible();
  await user.type(dialog.getByLabelText(/Reason/), "Wrong date");
  await user.click(dialog.getByRole("button", { name: "Undo import" }));
  expect(await screen.findByText("Undoing the import")).toBeVisible();
  expect(sent(server, "/i-1/reverse")[0]!.body).toEqual({ reason: "Wrong date" });
});

describe("words and checks", () => {
  it("finds a column given to two things", () => {
    expect(usedTwice({ name: 0, debit: 1, credit: 1 })).toEqual(["credit"]);
    expect(usedTwice({ name: 0, debit: 1, credit: 2 })).toEqual([]);
  });
  it("never shows a code", () => {
    const error = (status: number, message: string) => new ApiError(status, "conflict", message);
    expect(importMessage(error(503, "file_storage_not_configured"))).toMatch(/nowhere to keep/);
    expect(importMessage(error(409, "an import takes 20 files"))).toBe("An import takes 20 files.");
    expect(importMessage(error(400, "strange_code"))).toBe("That could not be done. Try again.");
    expect(importMessage(error(403, "capability:journal:post"))).toBe(
      "Your role here can’t import books.",
    );
  });
});
