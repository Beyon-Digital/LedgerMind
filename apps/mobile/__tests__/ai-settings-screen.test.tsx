import React from "react";
import { Alert } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  financeV2Api,
  type Autonomy,
  type ExecutionResult,
} from "@finops/api-client";

import { forgetMemoryNote, listMemoryNotes } from "../src/lib/settings";
import { AiSettingsScreen } from "../src/screens/copilot/AiSettingsScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { autonomyRead, routineRead } from "../test-support/surface-fixtures";

jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => false }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/copilot-hooks", () => ({
  useAiCredits: () => ({
    isPending: false,
    data: {
      balance: "0.000000",
      unit: "credits",
      enforced: true,
      recent: [],
      next_cursor: null,
    },
  }),
  useCopilotModels: () => ({
    data: {
      models: [
        {
          provider_id: "azure",
          model_id: "gpt-test",
          tools: true,
          vision: false,
          auto_default: true,
        },
      ],
    },
  }),
  useCopilotCapabilities: () => ({
    data: { domains: [{ domain: "ledger", version: "1", tools: ["a", "b"] }] },
  }),
}));
jest.mock("../src/lib/settings", () => ({
  ...jest.requireActual("../src/lib/settings"),
  listMemoryNotes: jest.fn(),
  forgetMemoryNote: jest.fn(),
}));

beforeEach(() => {
  jest.mocked(listMemoryNotes).mockResolvedValue([]);
});
afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

/** Press the confirming button of the native alert that was just raised. */
const confirmAlert = (label: string) => {
  const call = jest.mocked(Alert.alert).mock.calls.at(-1)!;
  act(() => call[2]!.find((button) => button.text === label)!.onPress!());
};

const read = (autonomy: Autonomy) =>
  jest.spyOn(financeV2Api.reads, "autonomy").mockResolvedValue(autonomy);
const receipt = (state: string, over: Record<string, unknown> = {}) =>
  jest.spyOn(financeV2Api, "commandWithRecovery").mockResolvedValue({
    receipt: { state, ...over },
    effects: [],
  } as unknown as ExecutionResult);
const mount = () => mountScreen(<AiSettingsScreen />);

describe("AI settings on the phone", () => {
  it("confirms, then sends the preset, the exact cap and the revision seen", async () => {
    read(autonomyRead());
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    const command = receipt("SUCCEEDED", {
      result: {
        preset: "routine_on_its_own",
        cap: "12345678901234567890.1200",
        currency: "INR",
      },
    });
    mount();
    fireEvent.press(await screen.findByText("Routine on its own"));
    fireEvent.changeText(
      screen.getByLabelText("Journal cap"),
      "12345678901234567890.12",
    );
    fireEvent.press(screen.getByText("Save"));
    expect(alert.mock.calls[0]![1]).toContain("without approval");
    expect(command).not.toHaveBeenCalled();
    confirmAlert("Change autonomy");
    await screen.findByText(/Routine on its own is on, up to/);
    expect(command.mock.calls[0]![0]).toBe("workflow.policy.apply_preset");
    expect(command.mock.calls[0]![1]).toEqual({
      preset: "routine_on_its_own",
      cap: "12345678901234567890.1200",
      currency: "INR",
      expected_policy_revision: 3,
    });
  });

  it("says why a change was refused", async () => {
    read(routineRead());
    jest.spyOn(Alert, "alert").mockImplementation(() => {});
    receipt("DENIED", { error_reason: "stale_policy_revision" });
    mount();
    fireEvent.press(await screen.findByText("Review everything"));
    fireEvent.press(screen.getByText("Save"));
    confirmAlert("Change autonomy");
    await screen.findByText(/Someone else changed these settings/);
  });

  it("says the balance, and that it has run out", async () => {
    read(autonomyRead());
    mount();
    expect(await screen.findByText(/^0(\.0+)? credits$/)).toBeTruthy();
    expect(screen.getByText("You are out of AI credits.")).toBeTruthy();
  });

  it("shows what always needs a person and what Copilot can never do", async () => {
    read(autonomyRead());
    mount();
    expect(await screen.findByText("Always needs a person")).toBeTruthy();
    expect(
      screen.getByText("• Releasing a payment always needs a person"),
    ).toBeTruthy();
    expect(screen.getByText("Copilot can never")).toBeTruthy();
    expect(
      screen.getByText("• Copilot can never decide an approval"),
    ).toBeTruthy();
  });

  it("is read only for a person who may not manage policy", async () => {
    read(routineRead("12345678901234567890.1234", { can_change: false }));
    mount();
    await screen.findByText("Only the company owner can change this");
    expect(screen.queryByText("Save")).toBeNull();
    expect(
      screen.getByText("Cap: ₹1,23,45,67,89,01,23,45,67,890.1234"),
    ).toBeTruthy();
  });

  it("lists custom rules and says when no policy is active", async () => {
    read(
      autonomyRead({
        preset: "custom",
        label: "Custom",
        rules: [
          {
            rule_key: "a",
            effect: "DENY",
            words: "Refuse journals in a closed period",
          },
        ],
      }),
    );
    mount();
    await screen.findByText("Refuse journals in a closed period");
    expect(screen.queryByText("No policy is active")).toBeNull();
  });

  it("shows the models, the tool count and a note it can forget", async () => {
    read(autonomyRead());
    jest.mocked(listMemoryNotes).mockResolvedValue([
      {
        evidence_id: "n1",
        summary: "Books close on the 5th",
        origin: "person",
        saved_at: "2026-11-02T10:00:00+00:00",
        row_version: 2,
      },
    ]);
    jest.mocked(forgetMemoryNote).mockResolvedValue();
    jest.spyOn(Alert, "alert").mockImplementation(() => {});
    mount();
    expect(await screen.findByText("gpt-test")).toBeTruthy();
    expect(screen.getByText("Available tools (2)")).toBeTruthy();
    fireEvent.press(
      await screen.findByLabelText("Forget note: Books close on the 5th"),
    );
    confirmAlert("Forget note");
    await waitFor(() =>
      expect(jest.mocked(forgetMemoryNote).mock.calls[0]![0]).toMatchObject({
        evidence_id: "n1",
        row_version: 2,
      }),
    );
  });

  it("explains a read that failed and retries it", async () => {
    const spy = read(autonomyRead());
    spy.mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load the autonomy settings\. down/);
    fireEvent.press(screen.getByText("Try again"));
    await screen.findByText("Review everything");
  });
});
