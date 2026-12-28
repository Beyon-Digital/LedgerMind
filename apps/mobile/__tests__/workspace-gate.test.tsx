import React from "react";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { NText } from "@finops/ui-native";

import {
  OPEN_WITHIN_MS,
  WorkspaceGate,
} from "../src/components/workspace-gate";
import { accountingApi } from "../src/lib/api";
import { getEntityProfile } from "../src/lib/preferences";
import {
  activeTenantId,
  clearWorkspace,
  hydrateWorkspace,
} from "../src/lib/workspace";
import { signOut } from "../src/lib/auth";
import { mountScreen, stopQueries } from "../test-support/mount";

jest.mock("../src/lib/auth", () => ({ signOut: jest.fn(async () => {}) }));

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

  it("says it is opening while the list is on its way", async () => {
    tenants.mockReturnValue(new Promise(() => undefined) as never);
    gate();
    expect(screen.getByLabelText("Opening your workspace")).toBeTruthy();
  });

  it("stops waiting for a server that never answers, and offers ways out", async () => {
    jest.useFakeTimers();
    try {
      tenants.mockReturnValue(new Promise(() => undefined) as never);
      gate();
      await act(async () => {
        await jest.advanceTimersByTimeAsync(OPEN_WITHIN_MS + 100);
      });
      expect(screen.getByText("Couldn’t open your workspace")).toBeTruthy();
      expect(screen.getByText("Can’t reach the server.")).toBeTruthy();
      expect(tenants).toHaveBeenCalledTimes(1);
      fireEvent.press(screen.getByText("Sign out"));
      expect(signOut).toHaveBeenCalled();
      fireEvent.press(screen.getByText("Try again"));
      await act(async () => {
        await jest.advanceTimersByTimeAsync(10);
      });
      expect(screen.getByLabelText("Opening your workspace")).toBeTruthy();
      expect(tenants).toHaveBeenCalledTimes(2);
    } finally {
      jest.useRealTimers();
    }
  });

  it("lets a person with no workspace through to make one", async () => {
    tenants.mockResolvedValue({ tenant_mappings: [] } as never);
    gate();
    expect(await screen.findByText("The books")).toBeTruthy();
    expect(activeTenantId()).toBeNull();
  });

  it("offers a retry when the list cannot be read and nothing was restored", async () => {
    tenants.mockRejectedValue(new Error("Network request failed"));
    gate();
    // One more try, a second later, before it says so.
    expect(
      await screen.findByText(
        "Couldn’t open your workspace",
        {},
        { timeout: 3_000 },
      ),
    ).toBeTruthy();
    expect(tenants).toHaveBeenCalledTimes(2);
    expect(screen.queryByText("The books")).toBeNull();

    tenants.mockResolvedValue(two as never);
    fireEvent.press(screen.getByText("Try again"));
    expect(await screen.findByText("The books")).toBeTruthy();
  });
});
