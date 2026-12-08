import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
import { financeV2Api, type Autonomy } from "@finops/api-client";

import { AiSettingsScreen } from "../src/screens/copilot/AiSettingsScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { autonomyRead, routineRead } from "../test-support/surface-fixtures";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => false }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const read = (autonomy: Autonomy) =>
  jest.spyOn(financeV2Api.reads, "autonomy").mockResolvedValue(autonomy);
const mount = () => mountScreen(<AiSettingsScreen />);

describe("AI settings on the phone: Autonomy, read only", () => {
  it("shows the preset in words, what always needs a person and what Copilot can never do", async () => {
    read(autonomyRead());
    mount();
    await screen.findByText("Review everything");
    expect(
      screen.getByText(
        "Nothing is done on its own: every change Copilot proposes waits for a person.",
      ),
    ).toBeTruthy();
    expect(screen.getByText(/Last changed by Asha Rao/)).toBeTruthy();
    expect(
      screen.getByText("• Releasing a payment always needs a person"),
    ).toBeTruthy();
    expect(
      screen.getByText("• Copilot can never change these settings"),
    ).toBeTruthy();
    expect(
      screen.getByText(/Only the company owner can change this/),
    ).toBeTruthy();
  });

  it("offers no control that changes the setting, even to someone who may change it", async () => {
    read(autonomyRead({ can_change: true }));
    mount();
    await screen.findByText("Review everything");
    expect(screen.queryByText("Save")).toBeNull();
    expect(screen.queryByText(/Change autonomy/)).toBeNull();
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.getByText(/Change this setting on the web/)).toBeTruthy();
  });

  it("shows the cap of Routine on its own exactly as the server sent it, with the currency code", async () => {
    read(routineRead("12345678901234567890.1234"));
    mount();
    await screen.findByText("Routine on its own");
    expect(
      screen.getByText("Cap: ₹1,23,45,67,89,01,23,45,67,890.1234"),
    ).toBeTruthy();
  });

  it("lists custom rules in words and says they cannot be edited here", async () => {
    read(
      autonomyRead({
        preset: "custom",
        label: "Custom",
        summary: "This workspace has custom rules.",
        rules: [
          {
            rule_key: "a",
            effect: "ALLOW",
            words: "Post journals up to 100.0000 INR",
          },
          {
            rule_key: "b",
            effect: "DENY",
            words: "Refuse journals in a closed period",
          },
        ],
        default_words: "Anything no rule covers waits for a person",
      }),
    );
    mount();
    await screen.findByText("Custom rules");
    expect(screen.getByText("• Post journals up to 100.0000 INR")).toBeTruthy();
    expect(
      screen.getByText("• Refuse journals in a closed period"),
    ).toBeTruthy();
    expect(screen.getByText("Custom rules can’t be edited here.")).toBeTruthy();
  });

  it("says no policy is active, which is not a custom rule set and not the starting setting", async () => {
    read(
      autonomyRead({
        preset: "custom",
        label: "Custom",
        policy_set_id: null,
        revision: 0,
        changed_at: null,
        changed_by_name: null,
        rules: [],
      }),
    );
    mount();
    await screen.findByText("No policy is active");
    expect(screen.queryByText("Custom rules")).toBeNull();
    expect(screen.queryByText(/starting setting/)).toBeNull();
  });

  it("explains a read that failed and retries it", async () => {
    const spy = read(autonomyRead());
    spy.mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load the autonomy settings\. down/);
    fireEvent.press(screen.getByText("Try again"));
    await screen.findByText("Review everything");
  });

  it("links to the activity log", async () => {
    read(autonomyRead());
    mount();
    fireEvent.press(await screen.findByText("See what Copilot has done"));
    expect(mockPush).toHaveBeenLastCalledWith("/ask/activity");
  });
});
