import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import * as Haptics from "expo-haptics";
import { financeV2Api, type ExecutionResult } from "@finops/api-client";
import { ToastHost, toast } from "@finops/ui-native";

import { NeedRow } from "../src/screens/tasks/NeedRow";
import { workspaceKeys } from "../src/lib/query";
import { mountScreen, stopQueries } from "../test-support/mount";
import { needItem } from "../test-support/surface-fixtures";

jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => false }),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/api", () => ({
  accountingApi: { pendingSuggestions: jest.fn() },
}));

afterEach(() => {
  stopQueries();
  toast.clear();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const succeeded = {
  receipt: { state: "SUCCEEDED", result: {} },
} as ExecutionResult;

function mount() {
  const item = needItem({ title: "Approve a bill" });
  const view = mountScreen(
    <>
      <NeedRow item={item} />
      <ToastHost />
    </>,
  );
  // Nothing observes this list, so keep it from being collected at once.
  const key = workspaceKeys.needsYouHome("fixture-tenant");
  view.client.setQueryDefaults(key, { gcTime: Infinity });
  view.client.setQueryData(key, {
    items: [item],
    next_cursor: null,
    count: 1,
  });
  return view;
}

describe("NeedRow approve", () => {
  it("records the decision, then shows it with a haptic, a check and a toast", async () => {
    const decide = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(succeeded);
    mount();
    fireEvent.press(screen.getByLabelText("Approve: Approve a bill"));

    await waitFor(() => expect(decide).toHaveBeenCalledTimes(1));
    // The toast says so, and the device taps once.
    expect(await screen.findByText("Approved")).toBeTruthy();
    expect(Haptics.notificationAsync).toHaveBeenCalledWith("success");
    // The Approve button became the drawn check; both actions are inert.
    expect(screen.getByLabelText("Approve: Approve a bill, done")).toBeTruthy();
    expect(
      screen.getByTestId("success-mark", { includeHiddenElements: true }),
    ).toBeTruthy();
    fireEvent.press(screen.getByLabelText("Reject: Approve a bill"));
    expect(decide).toHaveBeenCalledTimes(1);
  });

  it("takes the row out of the list once the decision has shown", async () => {
    jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(succeeded);
    const view = mount();
    fireEvent.press(screen.getByLabelText("Approve: Approve a bill"));
    await screen.findByText("Approved");
    // Still there while the tint shows.
    const key = workspaceKeys.needsYouHome("fixture-tenant");
    expect(
      (view.client.getQueryData(key) as { items: unknown[] }).items,
    ).toHaveLength(1);
    await waitFor(
      () =>
        expect(
          (view.client.getQueryData(key) as { items: unknown[] }).items,
        ).toHaveLength(0),
      { timeout: 2000 },
    );
  });

  it("rejects without a success haptic or a check", async () => {
    jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(succeeded);
    mount();
    fireEvent.press(screen.getByLabelText("Reject: Approve a bill"));
    expect(await screen.findByText("Rejected")).toBeTruthy();
    expect(Haptics.notificationAsync).not.toHaveBeenCalled();
    expect(
      screen.queryByTestId("success-mark", { includeHiddenElements: true }),
    ).toBeNull();
  });

  it("stays put and says why when the decision is refused", async () => {
    jest.spyOn(financeV2Api, "commandWithRecovery").mockResolvedValue({
      receipt: { state: "FAILED", error_reason: "Period is closed" },
    } as ExecutionResult);
    mount();
    fireEvent.press(screen.getByLabelText("Approve: Approve a bill"));
    await screen.findByText("Period is closed");
    expect(screen.queryByText("Approved")).toBeNull();
    expect(Haptics.notificationAsync).not.toHaveBeenCalled();
    expect(
      screen.queryByTestId("success-mark", { includeHiddenElements: true }),
    ).toBeNull();
  });
});
