import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";
import { blankGstAdvance } from "@finops/api-client";
import {
  GstAdvanceAddNative,
  GstAdvanceNative,
} from "../src/screens/tax/GstAdvanceNative";
jest.mock("../src/lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  queryError: (e: Error) => e.message,
}));
it("adds a separate unreviewed advance without inventing amounts or dates", () => {
  const change = jest.fn();
  render(
    <ThemeProvider>
      <GstAdvanceAddNative advances={[]} onChange={change} />
    </ThemeProvider>,
  );
  fireEvent.press(screen.getByText("Add an advance (no invoice yet)"));
  expect(change).toHaveBeenCalledWith([
    expect.objectContaining({
      gross_amount: "",
      taxable_amount: "",
      payment_date: "",
      reviewed: false,
      supply_kind: "UNKNOWN",
    }),
  ]);
});
it("keeps gross payment distinct from tax components and clears reviewed state", () => {
  const change = jest.fn();
  render(
    <ThemeProvider>
      <GstAdvanceNative
        advances={[
          {
            ...blankGstAdvance(),
            reviewed: true,
            registration_status: "PENDING",
          },
        ]}
        invoices={[]}
        period="2026-10"
        onChange={change}
      />
    </ThemeProvider>,
  );
  fireEvent.press(screen.getByText("Review advance 1"));
  fireEvent.changeText(
    screen.getByLabelText("Amount received advance 1"),
    "1200.0001",
  );
  expect(change).toHaveBeenCalledWith([
    expect.objectContaining({
      gross_amount: "1200.0001",
      taxable_amount: "",
      igst: "",
      registration_status: "PENDING",
      reviewed: false,
    }),
  ]);
});
it("cannot open editable advance questions while the parent is saving", () => {
  const change = jest.fn();
  render(
    <ThemeProvider>
      <GstAdvanceNative
        disabled
        advances={[blankGstAdvance()]}
        invoices={[]}
        period="2026-10"
        onChange={change}
      />
    </ThemeProvider>,
  );
  expect(
    screen.getByRole("button", { name: "Review advance 1" }).props
      .accessibilityState.disabled,
  ).toBe(true);
  fireEvent.press(screen.getByText("Review advance 1"));
  expect(screen.queryByLabelText("Amount received advance 1")).toBeNull();
  expect(change).not.toHaveBeenCalled();
});
it("shares the 100-entry limit with invoice records", () => {
  const change = jest.fn();
  render(
    <ThemeProvider>
      <GstAdvanceAddNative
        advances={[blankGstAdvance()]}
        recordCount={99}
        onChange={change}
      />
    </ThemeProvider>,
  );
  expect(
    screen.getByRole("button", { name: "Add an advance (no invoice yet)" })
      .props.accessibilityState.disabled,
  ).toBe(true);
  fireEvent.press(screen.getByText("Add an advance (no invoice yet)"));
  expect(change).not.toHaveBeenCalled();
});
