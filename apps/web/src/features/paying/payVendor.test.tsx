//! Paying a vendor both ways, screen by screen from prepare to the end, against
//! a stand-in that takes into a payment run only what the server would.

import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { usePathname } from "../../lib/router";
import { json, mount, serve } from "../lists/testTransport";
import { NewRunPage } from "../payment-runs/NewRunPage";
import { RunPage } from "../payment-runs/RunPage";
import { RunsPage } from "../payment-runs/RunsPage";
import { ApprovePaymentPage } from "../payments/ApprovePage";
import { PaymentsPage } from "../payments/PaymentsPage";
import { PreparePaymentPage } from "../payments/PreparePage";
import { ReleasePaymentPage } from "../payments/ReleasePage";
import { PaymentSentPage } from "../payments/SentPage";
import { payWorld, respondPaying, runTakes, VENDOR, type PayWorld } from "./standIn";

const PAGES: Record<string, () => React.JSX.Element> = {
  "/app/money/payments": PaymentsPage,
  "/app/money/payments/prepare": PreparePaymentPage,
  "/app/money/payments/approve": ApprovePaymentPage,
  "/app/money/payments/release": ReleasePaymentPage,
  "/app/money/payments/sent": PaymentSentPage,
  "/app/money/payments/runs": RunsPage,
  "/app/money/payments/runs/new": NewRunPage,
};
function App(): React.JSX.Element {
  const path = usePathname();
  const Page = PAGES[path];
  return Page ? <Page key={path} /> : <RunPage runId={path.split("/").at(-1)!} />;
}

let world: PayWorld;
beforeEach(() => {
  world = payWorld();
  window.history.replaceState({}, "", `/app/money/payments/prepare?party=${VENDOR}`);
});
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  window.history.replaceState({}, "", "/");
});

function open() {
  const server = serve((call) => {
    if (call.url.pathname.endsWith("/capabilities"))
      return json({
        scope: {
          role: "COMPANY_OWNER",
          granted_capabilities: ["payment:prepare", "payment:release", "payment:record"],
        },
      });
    return respondPaying(world, call);
  });
  mount(<App />);
  return server;
}

/** None of the machinery's own words. */
function speaksPlainly() {
  const text = document.body.textContent ?? "";
  expect(text).not.toMatch(/sandbox|connector|\blive\b|digest|intent|beneficiary|vault/i);
}
const user = userEvent.setup();
const press = async (name: string) => user.click(await screen.findByRole("button", { name }));
const pickBill = async () => user.click(await screen.findByRole("checkbox", { name: "Pay B-104" }));

describe("one payment of each kind", () => {
  it("by bank file: approved, it waits for a run, and the run's file takes it", async () => {
    const server = open();
    await pickBill();
    expect(await screen.findByRole("radio", { name: /Pay with a bank file/ })).toBeChecked();
    speaksPlainly();
    await press("Prepare payment");

    // The approver sees where the money goes and who the file will name.
    expect(await screen.findByText("****9911")).toBeVisible();
    expect(screen.getByText("Name in the bank file").parentElement).toHaveTextContent(
      "Dune Logistics",
    );
    expect(screen.queryByText("The names don’t match")).toBeNull();
    speaksPlainly();
    await press("Approve payment");

    expect(await screen.findByText("Waiting for a payment run")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Record payment" })).toBeNull();
    speaksPlainly();
    await press("Payment runs");

    await user.click(await screen.findByRole("link", { name: /Create a run/ }));
    expect(await screen.findByRole("checkbox", { name: "Dune Logistics" })).toBeChecked();
    await press("Create run");
    await press("Export file");
    await user.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Export file" }),
    );
    expect(await screen.findByRole("button", { name: "Download file" })).toBeVisible();
    expect(world.intents.map((one) => one.lifecycle)).toEqual(["RELEASED_TO_FILE"]);
    expect(server.commands("payments.release")).toHaveLength(0);
  });

  it("by hand: approved, it is recorded, and no run ever sees it", async () => {
    const server = open();
    await pickBill();
    await user.click(await screen.findByRole("radio", { name: /I’ll pay it myself/ }));
    await press("Prepare payment");
    // Nothing is said about a name in a file: there is no file.
    expect(await screen.findByText("****9911")).toBeVisible();
    expect(screen.queryByText("Name in the bank file")).toBeNull();
    await press("Approve payment");
    expect(await screen.findByText(/No money is sent: pay it from your bank/)).toBeVisible();
    speaksPlainly();
    await press("Record payment");
    expect(await screen.findByRole("heading", { name: "Payment recorded" })).toBeVisible();
    expect(world.intents.map((one) => one.lifecycle)).toEqual(["RELEASED_SANDBOX"]);
    expect(server.commands("payments.release")).toHaveLength(1);
    cleanup();

    window.history.replaceState({}, "", "/app/money/payments/runs");
    mount(<App />);
    expect(await screen.findByText("No approved payments yet.")).toBeVisible();
  });

  it("holds the stand-in to the rule the server's own query has", () => {
    expect(runTakes()).toEqual({ lifecycle: "APPROVED", connector: "LIVE" });
  });
});

describe("a payment for a bank file", () => {
  const prepared = async () => {
    open();
    await pickBill();
    await screen.findByRole("radio", { name: /Pay with a bank file/ });
    await press("Prepare payment");
    await screen.findByText("Name in the bank file");
  };

  it("is never offered for recording, wherever it is opened from", async () => {
    await prepared();
    await press("Approve payment");
    await screen.findByText("Waiting for a payment run");
    const { intent_id } = world.intents[0]!;
    for (const page of ["release", "sent", "approve"]) {
      cleanup();
      window.history.replaceState({}, "", `/app/money/payments/${page}?intent=${intent_id}`);
      mount(<App />);
      expect(await screen.findByRole("button", { name: "Payment runs" })).toBeVisible();
      expect(screen.queryByRole("button", { name: "Record payment" })).toBeNull();
      speaksPlainly();
    }
    cleanup();
    window.history.replaceState({}, "", "/app/money/payments");
    mount(<App />);
    await user.click(await screen.findByText("Waiting for a payment run"));
    expect(await screen.findByRole("button", { name: "Payment runs" })).toBeVisible();
  });

  it("says before the approve button when the file names somebody else", async () => {
    world.holder = "D. Haulage Pvt Ltd";
    await prepared();
    const warning = screen.getByText(/will name “D. Haulage Pvt Ltd”, not “Dune Logistics”/);
    const approve = screen.getByRole("button", { name: "Approve payment" });
    expect(
      warning.compareDocumentPosition(approve) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    await press("Approve payment");

    // And again where the run is put together, and before its file is made.
    await press("Payment runs");
    await user.click(await screen.findByRole("link", { name: /Create a run/ }));
    expect(await screen.findByText("This name isn’t the vendor’s")).toBeVisible();
    expect(screen.getByText("To D. Haulage Pvt Ltd ****9911")).toBeVisible();
    await press("Create run");
    expect(await screen.findByText("This name isn’t the vendor’s")).toBeVisible();
    await press("Export file");
    expect(
      within(await screen.findByRole("dialog")).getByText(
        /Dune Logistics is paid as “D\. Haulage Pvt Ltd”, \*\*\*\*9911/,
      ),
    ).toBeVisible();
  });

  it("cannot be approved when its approval states no name", async () => {
    await prepared();
    (world.approvals[0]!.impact_preview as Record<string, unknown>).payee_name = null;
    cleanup();
    mount(<App />);
    expect(await screen.findByText(/Nobody was shown the name/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Approve payment" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Reject" })).toBeEnabled();
  });

  it("says why an approval was refused and what to do next", async () => {
    await prepared();
    world.refuse = "beneficiary_moved";
    await press("Approve payment");
    expect(
      await screen.findByText(/bank details changed since this was prepared. Check them, then/),
    ).toBeVisible();
    speaksPlainly();
  });
});

describe("the choice of how to pay", () => {
  it("is remembered, and forgotten at sign-out", async () => {
    open();
    await pickBill();
    await user.click(await screen.findByRole("radio", { name: /I’ll pay it myself/ }));
    cleanup();
    mount(<App />);
    await pickBill();
    expect(await screen.findByRole("radio", { name: /I’ll pay it myself/ })).toBeChecked();
    cleanup();
    clearWorkspace();
    open();
    await pickBill();
    expect(await screen.findByRole("radio", { name: /Pay with a bank file/ })).toBeChecked();
  });

  it("leaves out the file when no run could take the payment", async () => {
    world.currency = "USD";
    open();
    await pickBill();
    const file = await screen.findByRole("radio", { name: /Pay with a bank file/ });
    await waitFor(() => expect(file).toBeDisabled());
    expect(file).toHaveTextContent("Only your books’ currency can go in a file.");
    expect(screen.getByRole("radio", { name: /I’ll pay it myself/ })).toBeChecked();
  });

  it("asks for an account when the bill's is no longer in use", async () => {
    world.payee.status = "RETIRED";
    open();
    await pickBill();
    expect(await screen.findByText("Choose or add the vendor’s bank account.")).toBeVisible();
    expect(screen.queryByRole("radio", { name: /Pay with a bank file/ })).toBeNull();
    expect(screen.getByRole("button", { name: "Prepare payment" })).toBeDisabled();
  });
});
