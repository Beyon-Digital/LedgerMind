import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, receipt, serve, type Call } from "../lists/testTransport";
import { gstRegistration } from "../suite/lineTaxFixtures";
import { ItemsPage } from "./ItemsPage";

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

const laptop = {
  catalog_item_id: "i-1",
  sku: "LAP",
  label: "Laptop",
  description: "",
  item_kind: "GOOD",
  uom_code: "EA",
  status: "ACTIVE",
  row_version: 3,
  hsn_sac: null,
  tax_category: null,
  inv_item_id: null,
  stock_name: null,
  prices: [],
};

function world(india: boolean, extra: (call: Call) => Response | undefined = () => undefined) {
  return serve((call) => {
    const own = extra(call);
    if (own) return own;
    if (call.url.pathname === "/api/v1/preferences")
      return json({ base_currency: "INR", country: india ? "IN" : "US" });
    if (call.name === "tax/registrations")
      return data({ registrations: [gstRegistration()], can_configure: true });
    if (call.name === "commercial/list_catalog_items") return page([laptop]);
    if (call.name === "tax/unclassified-items")
      return data({
        items: [
          { ...laptop, problem: "not_classified" },
          {
            ...laptop,
            catalog_item_id: "i-2",
            sku: "FIX",
            label: "Repair",
            item_kind: "SERVICE",
            hsn_sac: "8471",
            problem: "hsn_on_service",
          },
        ],
        truncated: false,
        dictionary_version: "1",
      });
    if (call.name === "tax/hsn-search")
      return data({
        matches: [{ code: "8471", description: "Computers and their units" }],
        dictionary_version: "1",
        headings_complete: false,
      });
    if (call.name === "tax/item-classifications")
      return data({
        entries: [
          {
            classification_id: "c-1",
            seq: 1,
            writer: "classify",
            prev_hsn_sac: null,
            prev_tax_category: null,
            hsn_sac: "8471",
            description: "Computers",
            tax_category: "gst-18",
            origin: "MODEL",
            confidence: "0.9",
            rationale: null,
            approved_by_kind: "USER",
            approved_by_id: "u-1",
            approval_id: null,
            policy_decision_id: null,
            dictionary_version: "1",
            created_at: "2026-11-02T00:00:00+00:00",
          },
        ],
      });
    if (call.name === "commercial.catalog.classify")
      return done({ catalog_item_id: "i-1", row_version: 4 });
    return undefined;
  });
}

it("lists what has no code and gives one, a full code typed by hand included", async () => {
  const user = userEvent.setup();
  const server = world(true);
  mount(<ItemsPage />);
  await user.click(await screen.findByRole("radio", { name: "Unclassified (2)" }));
  expect(screen.getByText("LAP · No HSN code")).toBeVisible();
  expect(
    screen.getByText("FIX · 8471: An HSN code is for goods. Choose a SAC code."),
  ).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Classify Laptop" }));
  const dialog = await screen.findByRole("dialog", { name: "Classify Laptop" });
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(within(dialog).getByText("Choose a code.")).toBeVisible();
  expect(server.commands()).toHaveLength(0);

  await user.click(within(dialog).getByRole("combobox", { name: /HSN code/ }));
  await user.type(await screen.findByPlaceholderText("Search by code or words"), "84713010");
  await user.click(await screen.findByRole("option", { name: /84713010/ }));
  await user.click(within(dialog).getByRole("combobox", { name: /GST rate/ }));
  await user.click(await screen.findByRole("option", { name: "18%" }));
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(server.commands("commercial.catalog.classify")[0]!.body!.payload).toEqual({
    catalog_item_id: "i-1",
    expected_version: 3,
    hsn_sac: "84713010",
    tax_category: "gst-18",
  });
  expect(
    server.reads("tax/hsn-search").every((c) => c.url.searchParams.get("kind") === "GOOD"),
  ).toBe(true);
});

it("says why a code was refused", async () => {
  const user = userEvent.setup();
  world(true, (call) =>
    call.name === "commercial.catalog.classify"
      ? receipt("DENIED", { error_code: "FORBIDDEN", error_reason: "tax_category_not_resolvable" })
      : undefined,
  );
  mount(<ItemsPage />);
  await user.click(await screen.findByRole("radio", { name: "Unclassified (2)" }));
  await user.click(screen.getByRole("button", { name: "Classify Laptop" }));
  const dialog = await screen.findByRole("dialog");
  await user.click(within(dialog).getByRole("combobox", { name: /HSN code/ }));
  await user.click(await screen.findByRole("option", { name: /8471/ }));
  await user.click(within(dialog).getByRole("combobox", { name: /GST rate/ }));
  await user.click(await screen.findByRole("option", { name: "40%" }));
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent(
    "No active GST rate uses that category. Choose another.",
  );
});

it("shows who gave an item its code", async () => {
  const user = userEvent.setup();
  world(true);
  mount(<ItemsPage />);
  await user.click(await screen.findByRole("button", { name: "Edit Laptop" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit item" });
  expect(await within(dialog).findByText(/Suggested by Copilot/)).toBeVisible();
  expect(within(dialog).getByText("8471 · 18%")).toBeVisible();
});

it("keeps India's lists away from everyone else", async () => {
  const server = world(false);
  mount(<ItemsPage />);
  await screen.findByText("Laptop");
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(screen.queryByRole("radio")).toBeNull();
  expect(server.reads("tax/unclassified-items")).toHaveLength(0);
  expect(server.reads("tax/registrations")).toHaveLength(0);
});
