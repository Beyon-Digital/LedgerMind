import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import "../../lib/accounting-api";
import { clearWorkspace } from "../../lib/active-workspace";
import { done, mount, receipt, serve } from "../lists/testTransport";
import { NewAccountDialog } from "./NewAccountDialog";

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

async function fill(number: string) {
  const user = userEvent.setup();
  await user.click(screen.getByRole("radio", { name: "Expense" }));
  await user.type(screen.getByLabelText(/^Account number/), number);
  await user.type(screen.getByLabelText(/^Account name/), " Rent ");
  await user.click(screen.getByRole("button", { name: "Create account" }));
  return user;
}

describe("a new account", () => {
  it("sends its type, number and name", async () => {
    const server = serve((call) => (call.name === "core.accounts.upsert" ? done() : undefined));
    const onClose = vi.fn();
    mount(<NewAccountDialog taken={["1000"]} onClose={onClose} />);
    await fill("6100");
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(JSON.stringify(server.commands()[0]!.body!.payload)).toBe(
      '{"account_number":"6100","account_name":"Rent","account_type":"EXPENSE","is_active":true}',
    );
  });

  it("does not change an account that already has the number", async () => {
    const server = serve(() => undefined);
    mount(<NewAccountDialog taken={["6100"]} onClose={() => undefined} />);
    await fill("6100");
    expect(screen.getByText("Another account has this number.")).toBeVisible();
    expect(server.commands()).toHaveLength(0);
  });

  it("stays open and says why when the server refuses", async () => {
    serve((call) =>
      call.name === "core.accounts.upsert"
        ? receipt("DENIED", { error_reason: "capability:ledger:write" })
        : undefined,
    );
    const onClose = vi.fn();
    mount(<NewAccountDialog taken={[]} onClose={onClose} />);
    await fill("6100");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "You do not have permission to do this.",
    );
    expect(onClose).not.toHaveBeenCalled();
  });
});
