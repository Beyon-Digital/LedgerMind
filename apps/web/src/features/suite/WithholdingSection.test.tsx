import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import {
  resetClientEnvironment,
  type DraftTaxPreview,
  type WithholdingAmounts,
} from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, serve } from "../lists/testTransport";
import { draftPreview, gstRegistration, taxLine } from "./lineTaxFixtures";
import { WithholdingSection } from "./WithholdingSection";

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

const contractors = {
  section: "194C",
  name: "Contractors",
  direction: "DEDUCT",
  events: ["BILL", "VENDOR_PAYMENT", "CUSTOMER_RECEIPT"],
  rates: [{ deductee_kind: "ANY", rate: "2.0000" }],
  no_pan_rate: "20.0000",
  base: "TAXABLE_VALUE",
  source_ref: "x",
};
const amounts = (over: Partial<WithholdingAmounts> = {}): WithholdingAmounts => ({
  section: "194C",
  rate: "2.0000",
  rate_source: "DEDUCTEE_KIND",
  certificate_number: null,
  deductee_kind: "OTHER",
  has_pan: true,
  base: "1000.0000",
  catch_up_base: "0.0000",
  advance_offset: "0.0000",
  amount: "20.0000",
  net_payable: "1160.0000",
  below_threshold: false,
  catch_up_suggestion: null,
  not_withheld_documents: [],
  not_assessed: [],
  approximate: true,
  ...over,
});

function show(preview: DraftTaxPreview, enabled = true, kind: "bill" | "invoice" = "bill") {
  const server = serve((call) => {
    if (call.url.pathname === "/api/v1/preferences")
      return json({ base_currency: "INR", country: "IN" });
    if (call.name === "tax/registrations")
      return data({
        registrations: [
          gstRegistration(),
          ...(enabled ? [gstRegistration({ id: "tan", pack_id: "in-tds" })] : []),
        ],
        can_configure: true,
      });
    if (call.name === "tax/withholding-sections")
      return data({
        enabled: true,
        registration_id: "tan",
        pack_version: "1",
        approximate: true,
        date: "2026-11-19",
        sections: [
          contractors,
          {
            ...contractors,
            section: "206C",
            name: "Scrap",
            events: ["INVOICE"],
            direction: "COLLECT",
          },
        ],
      });
    if (call.name === "tax/withholding-party")
      return data({ party_id: "v-1", revision: 1, default_section: "194C", certificates: [] });
    if (call.name === "commercial.document.update") return done({});
    return undefined;
  });
  const changed = vi.fn();
  mount(
    <WithholdingSection
      kind={kind}
      preview={preview}
      partyId="v-1"
      currency="INR"
      target={{ headerId: "h-1", version: 3, bookId: "book-1" }}
      onChanged={changed}
    />,
  );
  return { server, changed };
}

it("stays out of sight while no section is set up", async () => {
  const { server } = show(draftPreview([taxLine()]), false);
  await waitFor(() => expect(server.reads("tax/registrations")).toHaveLength(1));
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(screen.queryByRole("heading")).toBeNull();
  expect(server.reads("tax/withholding-sections")).toHaveLength(0);
});

it("offers the vendor's usual section first", async () => {
  const user = userEvent.setup();
  const { server, changed } = show(draftPreview([taxLine()]));
  await user.click(await screen.findByRole("button", { name: "Choose the tax withheld" }));
  const dialog = await screen.findByRole("dialog", { name: "Tax to withhold" });
  await waitFor(() =>
    expect(within(dialog).getByRole("combobox", { name: /Section/ })).toHaveTextContent(
      "194C · Contractors",
    ),
  );
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(changed).toHaveBeenCalled());
  expect(server.commands("commercial.document.update")[0]!.body!.payload).toEqual({
    header_id: "h-1",
    expected_version: 3,
    tax_inputs: { withholding: { section: "194C" } },
  });
});

it("wants a reason for withholding nothing", async () => {
  const user = userEvent.setup();
  const { server } = show(
    draftPreview([taxLine()], {
      withholding: { section: null, none_reason: "Transporter with PAN" },
    }),
  );
  expect(await screen.findByText("Nothing withheld")).toBeVisible();
  await user.click(await screen.findByRole("button", { name: "Change the tax withheld" }));
  const dialog = await screen.findByRole("dialog", { name: "Tax to withhold" });
  const reason = within(dialog).getByLabelText(/Reason/);
  await user.clear(reason);
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(within(dialog).getByText("Say why.")).toBeVisible();
  expect(server.commands()).toHaveLength(0);
});

it("shows what is withheld and brings earlier bills in", async () => {
  const user = userEvent.setup();
  const { server } = show(
    draftPreview([taxLine()], {
      withholding: amounts({
        catch_up_suggestion: "30000.0000",
        not_withheld_documents: [
          {
            header_id: "b-1",
            document_number: "B-7",
            accounting_date: "2026-06-02",
            base: "30000.0000",
          },
        ],
      }),
    }),
  );
  expect(screen.getByText("Section 194C · 2% of ₹1,000.00").nextSibling).toHaveTextContent(
    "₹20.00",
  );
  expect(screen.getByText("To pay the vendor").nextSibling).toHaveTextContent("₹1,160.00");
  expect(screen.getByText("Rate not checked against current law")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Review" }));
  const dialog = await screen.findByRole("dialog", { name: "Withhold on earlier bills" });
  expect(within(dialog).getByText(/B-7/)).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Include ₹30,000.00" }));
  await waitFor(() => expect(server.commands()).toHaveLength(1));
  expect(server.commands()[0]!.body!.payload).toMatchObject({
    tax_inputs: { withholding: { section: "194C", catch_up_base: "30000.0000" } },
  });
});

it("says why a section cannot be used, in words", async () => {
  show(
    draftPreview([taxLine()], {
      withholding: { section: "194C", problem: "withholding_foreign_currency" },
    }),
  );
  expect(screen.getByText("Tax can be withheld on rupee documents only.")).toBeVisible();
});

it("collects on an invoice, and can collect nothing without a reason", async () => {
  const user = userEvent.setup();
  const { server } = show(
    draftPreview([taxLine()], {
      collection: {
        section: "206C",
        rate: "1.0000",
        rate_source: "NO_PAN",
        has_pan: false,
        base: "1180.0000",
        amount: "11.8000",
        total_due: "1191.8000",
        below_threshold: false,
        approximate: false,
      },
    }),
    true,
    "invoice",
  );
  expect(screen.getByText("Total due").nextSibling).toHaveTextContent("₹1,191.80");
  expect(screen.getByText("Higher rate: no PAN")).toBeVisible();
  await user.click(await screen.findByRole("button", { name: "Change the tax collected" }));
  const dialog = await screen.findByRole("dialog", { name: "Tax to collect" });
  await user.click(within(dialog).getByRole("combobox", { name: /Section/ }));
  await user.click(await screen.findByRole("option", { name: "Nothing collected" }));
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(server.commands()).toHaveLength(1));
  expect(server.commands()[0]!.body!.payload).toMatchObject({ tax_inputs: { collection: null } });
});
