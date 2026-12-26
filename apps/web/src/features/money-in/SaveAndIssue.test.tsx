import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, mount, page, receipt, serve, type Call, TENANT } from "../lists/testTransport";
import { InvoiceNewPage } from "./InvoiceNewPage";

beforeEach(() => window.history.replaceState({}, "", "/app/money/invoices/new"));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

function world(extra: (call: Call) => Response | undefined = () => undefined) {
  return serve((call) => {
    const own = extra(call);
    if (own) return own;
    if (call.name === "commercial/list_contacts")
      return page([{ id: "c1", party_id: "c1", name: "Orbit Traders" }]);
    if (call.name === "context/get_entity_profile") return data({ functional_currency: "INR" });
    if (call.name === "commercial.document.draft") return done({ header_id: "h1" });
    if (call.name === "commercial/get_header")
      return data({ header_id: "h1", status: "DRAFT", row_version: 1, book_id: "book-1" });
    if (call.name === "commercial.document.issue") return done({ document_number: "INV-1" });
    return undefined;
  });
}

async function fill(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("combobox", { name: /Customer/ }));
  await user.click(await screen.findByRole("option", { name: "Orbit Traders" }));
  await user.type(screen.getByLabelText(/^Description/), "Design");
  await user.type(screen.getByLabelText(/Unit price/), "10.5000");
}

async function saveAndIssue(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", { name: "Save and issue" }));
  const dialog = await screen.findByRole("dialog", { name: "Issue this invoice?" });
  await user.click(within(dialog).getByRole("button", { name: "Issue invoice" }));
}

describe("new invoice", () => {
  it("issues after one confirmation and opens the issued page", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await fill(user);
    await user.click(screen.getByRole("button", { name: "Save and issue" }));
    expect(server.commands()).toHaveLength(0);
    const dialog = await screen.findByRole("dialog", { name: "Issue this invoice?" });
    await user.click(within(dialog).getByRole("button", { name: "Issue invoice" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/invoices/h1/issued"));
    expect(server.commands().map((c) => c.name)).toEqual([
      "commercial.document.draft",
      "commercial.document.issue",
    ]);
  });

  it("keeps the one draft when issuing is refused, and a retry does not draft again", async () => {
    let refuse = true;
    const server = world((call) =>
      call.name === "commercial.document.issue" && refuse
        ? receipt("FAILED", { error_reason: "book_unavailable" })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await fill(user);
    await saveAndIssue(user);
    expect(await screen.findByRole("alert")).toHaveTextContent("Saved as a draft, not issued.");
    expect(screen.getByRole("button", { name: "Open the draft" })).toBeVisible();
    refuse = false;
    await saveAndIssue(user);
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/invoices/h1/issued"));
    expect(server.commands("commercial.document.draft")).toHaveLength(1);
    const issues = server.commands("commercial.document.issue");
    // A recorded refusal is judged afresh.
    expect(issues[0]!.body!.idempotency_key).not.toBe(issues[1]!.body!.idempotency_key);
  });

  it("opens the review, where tax is chosen, when only a line's tax is missing", async () => {
    const server = world((call) =>
      call.name === "commercial.document.issue"
        ? receipt("FAILED", { error_reason: "tax_unresolved:1" })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await fill(user);
    await saveAndIssue(user);
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/invoices/h1/review"));
    expect(server.commands("commercial.document.draft")).toHaveLength(1);
  });

  it("saves a draft and goes to the list, and drafts a quote with the same form", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} kind="QUOTE" />);
    await fill(user);
    expect(screen.queryByRole("button", { name: "Review invoice" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/sales/quotes"));
    expect(server.commands("commercial.document.draft")[0]!.body!.payload).toMatchObject({
      kind: "QUOTE",
      lines: [{ unit_price: "10.5000" }],
    });
    expect(server.commands("commercial.document.issue")).toHaveLength(0);
  });

  it("says what is missing by its field and sends nothing", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await user.click(await screen.findByRole("button", { name: "Save and issue" }));
    expect(screen.getByRole("combobox", { name: /Customer/ })).toHaveAccessibleDescription(
      "Choose a customer.",
    );
    expect(screen.getByLabelText(/^Description/)).toHaveAccessibleDescription(
      "Enter a description.",
    );
    expect(screen.getByLabelText(/^Unit price/)).toHaveAccessibleDescription("Enter a unit price.");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(server.commands()).toHaveLength(0);
  });

  it("does not save a due date it could not read", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await fill(user);
    await user.click(screen.getByRole("button", { name: "More details" }));
    const due = () => screen.getByRole("textbox", { name: /Due date/ });
    await user.type(due(), "soon");
    await user.click(screen.getByRole("button", { name: "Save draft" }));
    expect(due()).toHaveAccessibleDescription(/Enter a date/);
    expect(server.commands()).toHaveLength(0);
  });
});
