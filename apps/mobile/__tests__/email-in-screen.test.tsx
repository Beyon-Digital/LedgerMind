import React from "react";
import { Alert } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  financeV2,
  financeV2Api,
  type ExecutionResult,
} from "@finops/api-client";

import { EmailInScreen } from "../src/screens/settings/EmailInScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => true }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
}));

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
});

const read = (over: Record<string, unknown> = {}) =>
  jest.spyOn(financeV2.reads, "readEvidenceInboundEmail").mockResolvedValue({
    enabled: true,
    route: { route_id: "r1", address: "in+abc@books.test" },
    senders: [{ sender_id: "s1", address: "ap@supplier.test" }],
    ...over,
  });
const command = () =>
  jest.spyOn(financeV2Api, "commandWithRecovery").mockResolvedValue({
    receipt: { state: "SUCCEEDED" },
    effects: [],
  } as unknown as ExecutionResult);

describe("Settings > Email-in", () => {
  it("shows the address and senders, and adds a checked sender", async () => {
    read();
    const run = command();
    mountScreen(<EmailInScreen />);
    expect(await screen.findByText("in+abc@books.test")).toBeTruthy();
    expect(screen.getByText("ap@supplier.test")).toBeTruthy();

    const field = screen.getByLabelText("Sender email");
    fireEvent.changeText(field, "not an address");
    fireEvent.press(screen.getByText("Add sender"));
    expect(
      screen.getByText("Enter one email address, like ap@supplier.com."),
    ).toBeTruthy();
    expect(run).not.toHaveBeenCalled();

    fireEvent.changeText(field, "bills@other.test");
    fireEvent.press(screen.getByText("Add sender"));
    await waitFor(() => expect(run).toHaveBeenCalled());
    expect(run.mock.calls[0]!.slice(0, 2)).toEqual([
      "evidence.inbound.sender.add",
      { address: "bills@other.test" },
    ]);
  });

  it("replaces the address only after confirming", async () => {
    read();
    const run = command();
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    mountScreen(<EmailInScreen />);
    fireEvent.press(await screen.findByText("Replace address"));
    expect(run).not.toHaveBeenCalled();
    act(() => alert.mock.calls[0]![2]![1]!.onPress!());
    await waitFor(() =>
      expect(run.mock.calls[0]![0]).toBe("evidence.inbound.route.rotate"),
    );
  });

  it("says so where there is no mailbox", async () => {
    read({ enabled: false, route: null, senders: [] });
    mountScreen(<EmailInScreen />);
    expect(await screen.findByText("Email-in isn’t available.")).toBeTruthy();
  });

  it("offers a retry when it cannot be read", async () => {
    read().mockRejectedValueOnce(new Error("down"));
    mountScreen(<EmailInScreen />);
    await screen.findByText("We couldn't load email-in.");
    fireEvent.press(screen.getByText("Try again"));
    expect(await screen.findByText("in+abc@books.test")).toBeTruthy();
  });
});
