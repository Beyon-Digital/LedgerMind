import React from "react";
import { Alert } from "react-native";
import { fireEvent, screen } from "@testing-library/react-native";
import {
  blankGstAdvance,
  blankGstRecord,
  type GstAdvance,
  type GstRecord,
} from "@finops/api-client";

import { GstAdvanceWizard } from "../src/screens/tax/GstAdvanceWizard";
import { GstRecordWizard } from "../src/screens/tax/GstRecordWizard";
import { mountScreen, stopQueries } from "../test-support/mount";

jest.mock("expo-router", () => {
  const { View } = jest.requireActual("react-native");
  return {
    useRouter: () => ({ replace: jest.fn(), canGoBack: () => true }),
    Stack: {
      Screen: ({
        options,
      }: {
        options: { headerLeft?: () => React.ReactNode };
      }) => <View>{options.headerLeft?.()}</View>,
    },
  };
});
jest.mock("../src/lib/documents", () => ({
  ...jest.requireActual("../src/lib/documents"),
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
});

const next = () => fireEvent.press(screen.getByText("Continue"));
const asked = async (title: string) =>
  expect(await screen.findByText(title)).toBeTruthy();

describe("money received before an invoice", () => {
  const open = (advance: Partial<GstAdvance> = {}) => {
    const save = jest.fn();
    const exit = jest.fn();
    mountScreen(
      <GstAdvanceWizard
        advance={{ ...blankGstAdvance(), ...advance }}
        invoices={[]}
        period="2026-10"
        onSave={save}
        onExit={exit}
      />,
    );
    return { save, exit };
  };

  it("keeps what was received apart from the tax in it, and invents neither", async () => {
    const { save } = open({ registration_status: "PENDING", reviewed: true });
    fireEvent.changeText(screen.getByLabelText("Amount received"), "1200.0001");
    next();
    await asked("Is the client registered for GST?");
    next();
    await asked("What is the money for?");
    fireEvent.press(screen.getByText("Services"));
    next();
    await asked("Have you invoiced it?");
    next();
    await asked("How much of it is tax?");
    expect(screen.getByLabelText("Value before tax").props.value).toBe("");
    next();
    await asked("Do you have the payment document?");
    fireEvent.press(screen.getByText("Skip"));
    await asked("Is this right?");
    fireEvent.press(screen.getByText("Save and check later"));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        gross_amount: "1200.0001",
        taxable_amount: "",
        igst: "",
        payment_date: "",
        supply_kind: "SERVICES",
        registration_status: "PENDING",
        reviewed: false,
      }),
    );
  });

  it("asks before leaving with something typed, and Back is one step", async () => {
    const asks = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    const { exit } = open();
    fireEvent.changeText(screen.getByLabelText("Client"), "Acme");
    next();
    await asked("Is the client registered for GST?");
    fireEvent.press(screen.getByLabelText("Back"));
    await asked("Who paid you, and how much?");
    expect(screen.getByLabelText("Client").props.value).toBe("Acme");
    fireEvent.press(screen.getByLabelText("Back"));
    expect(asks).toHaveBeenCalledTimes(1);
    expect(exit).not.toHaveBeenCalled();
  });
});

describe("a document of the papers", () => {
  const open = (record: Partial<GstRecord> = {}) => {
    const save = jest.fn();
    mountScreen(
      <GstRecordWizard
        record={{ ...blankGstRecord(), ...record }}
        period="2026-10"
        onSave={save}
        onExit={jest.fn()}
      />,
    );
    return save;
  };

  it("asks about credit for a bill, never for a sale, and in words", async () => {
    const save = open();
    fireEvent.press(screen.getByText("An invoice to a customer"));
    next();
    await asked("Who is it to?");
    fireEvent.changeText(screen.getByLabelText("Customer"), "Zed Traders");
    next();
    await asked("How much is it?");
    fireEvent.changeText(screen.getByLabelText("Value before tax"), "1000.50");
    next();
    await asked("What tax is on it?");
    fireEvent.changeText(screen.getByLabelText("CGST"), "90");
    fireEvent.press(screen.getByText("Another state"));
    fireEvent.changeText(screen.getByLabelText("IGST"), "180.09");
    next();
    await asked("What kind of sale is it?");
    fireEvent.press(screen.getByLabelText(/^Place of supply: /));
    fireEvent.press(screen.getByText("Maharashtra"));
    next();
    // Straight to the end: whether tax can be claimed is a question for bills.
    await asked("Does it match the original?");
    expect(screen.getByText("Maharashtra (27)")).toBeTruthy();
    fireEvent.press(screen.getByText("I checked it"));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: "SALE",
        counterparty: "Zed Traders",
        taxable_amount: "1000.50",
        // One document has one kind of tax.
        cgst: "",
        sgst: "",
        igst: "180.09",
        place_of_supply: "27",
        reviewed: true,
      }),
    );
  });

  it("asks for rupees only when the document is in another currency", async () => {
    open({ currency: "USD" });
    next();
    await asked("Who is it from?");
    next();
    await asked("How much is it?");
    next();
    await asked("What tax is on it?");
    next();
    await asked("What rate turns it into rupees?");
    next();
    await asked("How much is that in rupees?");
    next();
    await asked("How did you buy it?");
    next();
    await asked("Can you claim the tax back?");
  });

  it("says when a document is outside the month", async () => {
    open({ document_date: "2026-09-30" });
    next();
    expect(
      await screen.findByText(
        "Not in October 2026, so it is left out of the totals.",
      ),
    ).toBeTruthy();
  });
});
