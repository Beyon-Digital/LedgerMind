import React from "react";
import { act, render, screen } from "@testing-library/react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import * as Haptics from "expo-haptics";
import { ThemeProvider, ToastHost, toast } from "@finops/ui-native";

import { createAppQueryClient } from "../src/lib/query";

jest.mock("../src/lib/workspace", () => ({
  activeTenantId: () => "fixture-tenant",
  onWorkspaceChange: () => () => {},
}));

const metrics = {
  frame: { x: 0, y: 0, width: 375, height: 812 },
  insets: { top: 0, left: 0, right: 0, bottom: 0 },
};

afterEach(() => {
  act(() => toast.clear());
  jest.clearAllMocks();
});

async function run(
  meta: { success?: string } | undefined,
  result: unknown,
): Promise<void> {
  const client = createAppQueryClient();
  render(
    <SafeAreaProvider initialMetrics={metrics}>
      <ThemeProvider>
        <ToastHost />
      </ThemeProvider>
    </SafeAreaProvider>,
  );
  await act(async () => {
    await client
      .getMutationCache()
      .build(client, { meta, gcTime: 0, mutationFn: async () => result })
      .execute(undefined);
  });
  client.clear();
}

describe("mutation meta.success", () => {
  it("shows a toast and taps the device when a mutation opts in", async () => {
    await run({ success: "Draft saved" }, {});
    expect(screen.getByText("Draft saved")).toBeTruthy();
    expect(Haptics.notificationAsync).toHaveBeenCalledWith("success");
  });

  it("stays silent for a mutation with no message", async () => {
    await run(undefined, {});
    expect(Haptics.notificationAsync).not.toHaveBeenCalled();
  });

  it("does not announce a command the server refused", async () => {
    await run(
      { success: "Draft saved" },
      { receipt: { state: "FAILED", error_reason: "Period is closed" } },
    );
    expect(screen.queryByText("Draft saved")).toBeNull();
    expect(Haptics.notificationAsync).not.toHaveBeenCalled();
  });
});
