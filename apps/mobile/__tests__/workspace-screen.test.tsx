import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import AsyncStorage from "@react-native-async-storage/async-storage";

import { accountingApi } from "../src/lib/api";
import {
  activeTenantId,
  clearWorkspace,
  hydrateWorkspace,
} from "../src/lib/workspace";
import {
  forgetWorkspaceOrder,
  readWorkspaceOrder,
  recordOpened,
  togglePinned,
} from "../src/lib/workspace-order";
import { WorkspaceScreen } from "../src/screens/workspace/WorkspaceScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
const mockBack = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, back: mockBack, canGoBack: () => true }),
}));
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
jest.mock("../src/components/shell", () => {
  const { Pressable, Text, View } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      children,
      headerActions = [],
    }: {
      children: React.ReactNode;
      headerActions?: Array<{ label: string; onPress: () => void }>;
    }) => (
      <View>
        {headerActions.map((action) => (
          <Pressable
            key={action.label}
            accessibilityLabel={action.label}
            onPress={action.onPress}
          >
            <Text>{action.label}</Text>
          </Pressable>
        ))}
        {children}
      </View>
    ),
  };
});
jest.mock("../src/lib/auth", () => ({ readAccessToken: () => "session" }));
jest.mock("../src/lib/api", () => ({
  accountingApi: { tenants: jest.fn() },
}));

const tenants = jest.mocked(accountingApi.tenants);

const THREE = {
  tenant_mappings: [
    { tenant_id: "t1", label: "Own books", role: "COMPANY_OWNER", firm: null },
    {
      tenant_id: "t2",
      label: "Arora Foods",
      role: "FINANCE_MANAGER",
      firm: { id: "f1", name: "Shah & Co" },
    },
    { tenant_id: "t3", label: "Mehta Steel", role: "DATA_ENTRY" },
  ],
  active_tenant_context: "t1",
};

const NAMES = [
  "Hotel Sunrise",
  "Arora Foods",
  "Gupta Textiles",
  "Blue Kite Studio",
  "Fern Logistics",
  "Canyon Labs",
  "Eastside Dental",
  "Desai Motors",
];
const EIGHT = {
  tenant_mappings: NAMES.map((label, index) => ({
    tenant_id: `t${index + 1}`,
    label,
    role: "FINANCE_MANAGER",
    firm: { id: "f1", name: "Shah & Co" },
  })),
  active_tenant_context: "t1",
};

const order = () =>
  screen.getAllByTestId(/^workspace-/).map((node) => node.props.testID);

beforeEach(async () => {
  clearWorkspace();
  await forgetWorkspaceOrder();
  await AsyncStorage.removeItem("ledgermind.active_tenant_id");
});

afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
});

describe("the workspace switcher", () => {
  it("says each workspace's role in words and the firm it comes from", async () => {
    tenants.mockResolvedValue(THREE as never);
    mountScreen(<WorkspaceScreen />);
    expect(await screen.findByText("Own books")).toBeTruthy();
    expect(screen.getByText("Owner")).toBeTruthy();
    expect(screen.getByText("Finance manager · Shah & Co")).toBeTruthy();
    expect(screen.getByText("Data entry")).toBeTruthy();
    expect(screen.getByText("Current")).toBeTruthy();
    // Nothing that explains the screen, and no scope codes.
    expect(screen.queryByText(/has its own books/)).toBeNull();
    expect(screen.queryByText(/ledger:/)).toBeNull();
  });

  it("stays a plain list with a handful of workspaces", async () => {
    tenants.mockResolvedValue(THREE as never);
    mountScreen(<WorkspaceScreen />);
    await screen.findByText("Own books");
    expect(screen.queryByLabelText("Search workspaces")).toBeNull();
    expect(screen.queryByLabelText("Pin Arora Foods")).toBeNull();
    // The server's order is kept.
    expect(order()).toEqual(["workspace-t1", "workspace-t2", "workspace-t3"]);
  });

  it("from seven, shows pinned first, then recently opened, then by name", async () => {
    await togglePinned("t7");
    await recordOpened("t5");
    await recordOpened("t3");
    tenants.mockResolvedValue(EIGHT as never);
    mountScreen(<WorkspaceScreen />);
    await screen.findByLabelText("Unpin Eastside Dental");
    expect(order()).toEqual([
      "workspace-t7", // pinned
      "workspace-t3", // opened last
      "workspace-t5", // opened before that
      "workspace-t2", // Arora Foods
      "workspace-t4", // Blue Kite Studio
      "workspace-t6", // Canyon Labs
      "workspace-t8", // Desai Motors
      "workspace-t1", // Hotel Sunrise
    ]);
  });

  it("searches by name and pins from the list", async () => {
    tenants.mockResolvedValue(EIGHT as never);
    mountScreen(<WorkspaceScreen />);
    await screen.findByText("Hotel Sunrise");

    fireEvent.changeText(
      screen.getByLabelText("Search workspaces"),
      "labs can",
    );
    expect(order()).toEqual(["workspace-t6"]);
    fireEvent.changeText(screen.getByLabelText("Search workspaces"), "zzz");
    expect(screen.getByText("No matches")).toBeTruthy();
    fireEvent.changeText(screen.getByLabelText("Search workspaces"), "");

    fireEvent.press(screen.getByLabelText("Pin Desai Motors"));
    await screen.findByLabelText("Unpin Desai Motors");
    expect(order()[0]).toBe("workspace-t8");
    expect((await readWorkspaceOrder()).pinned).toEqual(["t8"]);
  });

  it("switches, goes back, and remembers the workspace as recently opened", async () => {
    tenants.mockResolvedValue(THREE as never);
    mountScreen(<WorkspaceScreen />);
    fireEvent.press(await screen.findByText("Arora Foods"));
    expect(activeTenantId()).toBe("t2");
    expect(mockBack).toHaveBeenCalled();
    await waitFor(async () =>
      expect((await readWorkspaceOrder()).recent).toEqual(["t2"]),
    );
  });

  it("replaces a restored choice that is no longer a membership, after the list lands", async () => {
    await AsyncStorage.setItem("ledgermind.active_tenant_id", "gone");
    await hydrateWorkspace();
    tenants.mockResolvedValue(THREE as never);
    mountScreen(<WorkspaceScreen />);
    expect(await screen.findByText("Own books")).toBeTruthy();
    await waitFor(() => expect(activeTenantId()).toBe("t1"));
    expect(tenants).toHaveBeenCalledTimes(1);
  });

  it("creates and joins from the header", async () => {
    tenants.mockResolvedValue(THREE as never);
    mountScreen(<WorkspaceScreen />);
    fireEvent.press(screen.getByLabelText("Join with an invite"));
    expect(mockPush).toHaveBeenCalledWith("/join");
    fireEvent.press(screen.getByLabelText("Create a workspace"));
    expect(mockPush).toHaveBeenCalledWith("/onboarding");
  });

  it("offers a first workspace to a person with none", async () => {
    tenants.mockResolvedValue({ tenant_mappings: [] } as never);
    mountScreen(<WorkspaceScreen />);
    expect(await screen.findByText("No workspaces yet")).toBeTruthy();
  });
});
