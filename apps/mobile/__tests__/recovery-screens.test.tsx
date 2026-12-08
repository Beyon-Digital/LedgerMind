import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
import { ApiError, financeV2 } from "@finops/api-client";

import { backRoute, recoveryRoute } from "../src/lib/settings";
import { OutcomeScreen } from "../src/screens/recovery/OutcomeScreen";
import { PeriodBlockedScreen } from "../src/screens/recovery/PeriodBlockedScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
const mockReplace = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, replace: mockReplace }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));

afterEach(() => {
  mockParams = {};
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const receipt = (value: Record<string, string>) =>
  jest
    .spyOn(financeV2.reads, "readCommandsReadReceipt")
    .mockResolvedValue(value);

describe("the recovery screens", () => {
  it("reads the receipt and goes back, never sending the command again", async () => {
    mockParams = { op: "payments.release", key: "k1", back: "/payments" };
    const read = receipt({ state: "SUCCEEDED" });
    mountScreen(<OutcomeScreen />);
    await screen.findByText("The action is recorded");
    expect(read.mock.calls[0]![0]).toEqual({
      operation: "payments.release",
      idempotency_key: "k1",
    });
    fireEvent.press(screen.getByText("Back"));
    expect(mockReplace).toHaveBeenCalledWith("/payments");
  });

  it("shows a refusal in the server's words", async () => {
    mockParams = { op: "close.run.open", key: "k2" };
    receipt({ state: "DENIED", error_reason: "period is locked" });
    mountScreen(<OutcomeScreen />);
    await screen.findByText("The action was not allowed");
    expect(screen.getByText("period is locked")).toBeTruthy();
  });

  it("offers a retry of the read when it fails", async () => {
    mockParams = { op: "close.run.open", key: "k3" };
    receipt({ state: "SUCCEEDED" }).mockRejectedValueOnce(new Error("down"));
    mountScreen(<OutcomeScreen />);
    await screen.findByText("Couldn't read the receipt");
    fireEvent.press(screen.getByText("Try again"));
    await screen.findByText("The action is recorded");
  });

  it("shows why posting is blocked and opens the close checklist", () => {
    mockParams = { reason: "November 2026 is closed." };
    mountScreen(<PeriodBlockedScreen />);
    expect(screen.getByText("November 2026 is closed.")).toBeTruthy();
    fireEvent.press(screen.getByText("Open close checklist"));
    expect(mockPush).toHaveBeenCalledWith("/close");
  });

  it("routes only the two recoverable errors, and Back stays in the app", () => {
    const error = new ApiError(409, "conflict", "closed", "PERIOD_CLOSED");
    expect(recoveryRoute(error, { back: "/journal" })).toContain(
      "/recovery/period-blocked?back=%2Fjournal",
    );
    expect(recoveryRoute(new ApiError(500, "server", "no"))).toBeNull();
    expect(backRoute("https://evil.test")).toBe("/home");
    expect(backRoute("//evil.test")).toBe("/home");
  });
});
