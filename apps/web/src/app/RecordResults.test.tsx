import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { data, mount, page, serve } from "../features/lists/testTransport";
import { clearWorkspace } from "../lib/active-workspace";
import { RecordResults } from "./RecordResults";

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

const hit = (kind: string, id: string, title: string, extra: Record<string, unknown> = {}) => ({
  kind,
  id,
  title,
  subtitle: null,
  amount: null,
  currency: null,
  status: null,
  ...extra,
});

function world() {
  return serve((call) => {
    if (call.name === "core/search_records")
      return data({
        items: [
          hit("BILL", "hdr-b", "B-1", { amount: "5.0000", currency: "INR" }),
          hit("INVOICE", "h1", "INV-1", { subtitle: "Orbit" }),
          hit("ACCOUNT", "a1", "Rent", { subtitle: "6100" }),
        ],
      });
    if (call.name === "commercial/list_with_status")
      return page([{ header_id: "hdr-b", bill_id: "bill-9" }]);
    return undefined;
  });
}

describe("record search", () => {
  it("asks nothing below two characters", async () => {
    const server = world();
    mount(<RecordResults query="a" nothingElse onChoose={() => undefined} />);
    expect(screen.getByText("No matches.")).toBeVisible();
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(server.reads("core/search_records")).toHaveLength(0);
  });

  it("groups results by kind and opens each where it lives", async () => {
    const server = world();
    const choose = vi.fn();
    const user = userEvent.setup();
    mount(<RecordResults query="in" nothingElse onChoose={choose} />);
    const bill = await screen.findByRole("button", { name: /B-1/ });
    expect(bill).toHaveTextContent("₹5.00");
    expect(screen.getByText("Invoices")).toBeVisible();
    expect(screen.getByText("Bills")).toBeVisible();
    expect(screen.getByText("Accounts")).toBeVisible();
    expect(server.reads("core/search_records")).toHaveLength(1);
    await user.click(bill);
    await waitFor(() => expect(choose).toHaveBeenCalledWith("/app/money/bills/bill-9"));
    await user.click(screen.getByRole("button", { name: /Rent/ }));
    await waitFor(() => expect(choose).toHaveBeenCalledWith("/app/tools/accounting/accounts/6100"));
  });
});
