import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { NText } from "@finops/ui-native";

import { WorkspaceGate } from "../src/components/workspace-gate";
import { accountingApi } from "../src/lib/api";
import { getEntityProfile } from "../src/lib/preferences";
import {
  activeTenantId,
  clearWorkspace,
  hydrateWorkspace,
} from "../src/lib/workspace";
import { mountScreen, stopQueries } from "../test-support/mount";

jest.mock("@react-native-async-storage/async-storage", () => {
  const store = new Map<string, string>();
  return {
    getItem: jest.fn(async (key: string) => store.get(key) ?? null),
    setItem: jest.fn(async (key: string, value: string) => {
      store.set(key, value);
    }),
    removeItem: jest.fn(async (key: string) => {
      store.delete(key);
    }),
  };
});
jest.mock("../src/lib/api", () => ({
  accountingApi: { tenants: jest.fn() },
}));
jest.mock("../src/lib/preferences", () => ({
  getEntityProfile: jest.fn(async () => ({
    accounting_timezone: "Asia/Kolkata",
  })),
}));

const tenants = jest.mocked(accountingApi.tenants);
const two = {
  tenant_mappings: [
    { tenant_id: "t1", label: "Oldest books" },
    { tenant_id: "t2", label: "Chosen books" },
  ],
  active_tenant_context: "t1",
};

const gate = () =>
  mountScreen(
    <WorkspaceGate>
      <NText>The books</NText>
    </WorkspaceGate>,
  );

beforeEach(() => {
  clearWorkspace();
});

afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
});

describe("the signed-in app waits for its workspace", () => {
  it("reads the workspace's profile, which names its time zone, once it is known", async () => {
    tenants.mockResolvedValue(two as never);
    gate();
    expect(getEntityProfile).not.toHaveBeenCalled();
    await screen.findByText("The books");
    await waitFor(() => expect(getEntityProfile).toHaveBeenCalledTimes(1));
  });

  it("shows nothing below it until the membership list names one", async () => {
    let answer: (value: typeof two) => void = () => undefined;
    tenants.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve;
      }) as never,
    );
    gate();
    expect(screen.queryByText("The books")).toBeNull();
    expect(activeTenantId()).toBeNull();

    answer(two);
    expect(await screen.findByText("The books")).toBeTruthy();
    expect(activeTenantId()).toBe("t1");
  });

  it("opens at once on the choice restored at boot and keeps it", async () => {
    await AsyncStorage.setItem("ledgermind.active_tenant_id", "t2");
    await hydrateWorkspace();
    tenants.mockResolvedValue(two as never);
    gate();
    expect(screen.getByText("The books")).toBeTruthy();
    expect(activeTenantId()).toBe("t2");
    await waitFor(() => expect(tenants).toHaveBeenCalled());
    expect(activeTenantId()).toBe("t2");
  });

  it("lets a person with no workspace through to make one", async () => {
    tenants.mockResolvedValue({ tenant_mappings: [] } as never);
    gate();
    expect(await screen.findByText("The books")).toBeTruthy();
    expect(activeTenantId()).toBeNull();
  });

  it("offers a retry when the list cannot be read and nothing was restored", async () => {
    tenants.mockRejectedValueOnce(new Error("Network request failed"));
    gate();
    expect(
      await screen.findByText("Couldn’t open your workspace"),
    ).toBeTruthy();
    expect(screen.queryByText("The books")).toBeNull();

    tenants.mockResolvedValue(two as never);
    fireEvent.press(screen.getByText("Try again"));
    expect(await screen.findByText("The books")).toBeTruthy();
  });
});
