import React from "react";
import { AccessibilityInfo } from "react-native";
import { act, render, screen } from "@testing-library/react-native";
import { motion } from "@finops/design-tokens";
import { ThemeProvider } from "@finops/ui-native";

import { WelcomeOrbit } from "../src/components/welcome-orbit";

const mount = () =>
  render(
    <ThemeProvider>
      <WelcomeOrbit />
    </ThemeProvider>,
  );

afterEach(() => {
  jest.useRealTimers();
  jest.restoreAllMocks();
});

it("names each thing in turn, and says them all to a screen reader", () => {
  jest.useFakeTimers();
  mount();
  expect(screen.getByText("Invoices")).toBeTruthy();
  act(() => {
    jest.advanceTimersByTime(motion.ambient.step);
  });
  expect(screen.getByText("Bills")).toBeTruthy();
  expect(screen.queryByText("Invoices")).toBeNull();
  expect(
    screen.getByLabelText(
      "LedgerMind: Invoices, Bills, Banking, Reports, Documents, Copilot",
    ),
  ).toBeTruthy();
});

it("holds still and shows every name with reduced motion", async () => {
  jest
    .spyOn(AccessibilityInfo, "isReduceMotionEnabled")
    .mockResolvedValue(true);
  mount();
  expect(
    await screen.findByText(
      "Invoices · Bills · Banking · Reports · Documents · Copilot",
    ),
  ).toBeTruthy();
});
