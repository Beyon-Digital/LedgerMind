import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2Api, type InboxState } from "@finops/api-client";
import AsyncStorage from "@react-native-async-storage/async-storage";

import TabsLayout from "../src/app/(app)/(tabs)/_layout";
import {
  countLabel,
  isUnseen,
  inboxTabName,
} from "../src/screens/tasks/unseen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { hoursFromNow, needItem } from "../test-support/surface-fixtures";

jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => false }),
}));
jest.mock("@react-native-async-storage/async-storage", () => {
  const store = new Map<string, string>();
  return {
    __esModule: true,
    default: {
      getItem: jest.fn(async (key: string) => store.get(key) ?? null),
      setItem: jest.fn(async (key: string, value: string) => {
        store.set(key, value);
      }),
    },
  };
});
jest.mock("expo-router/unstable-native-tabs", () => {
  // eslint-disable-next-line @typescript-eslint/no-var-requires
  const { Text, View } = require("react-native");
  // As the native bar behaves: a disabled tab only reports the press.
  const Trigger = ({
    name,
    accessibilityLabel,
    disabled,
    listeners,
    children,
  }: {
    name: string;
    accessibilityLabel?: string;
    disabled?: boolean;
    listeners?: { tabPress: () => void };
    children: React.ReactNode;
  }) => (
    <View testID={`tab-${name}`} accessibilityLabel={accessibilityLabel}>
      {listeners ? (
        <Text onPress={listeners.tabPress}>
          {`press ${name}${disabled ? " (held)" : ""}`}
        </Text>
      ) : null}
      {children}
    </View>
  );
  Trigger.Icon = () => null;
  Trigger.Label = ({ children }: { children: string }) => (
    <Text>{children}</Text>
  );
  Trigger.Badge = ({
    hidden,
    children,
  }: {
    hidden?: boolean;
    children: string;
  }) => (hidden ? null : <Text testID="badge">{children}</Text>);
  const NativeTabs = ({ children }: { children: React.ReactNode }) => (
    <View>{children}</View>
  );
  NativeTabs.Trigger = Trigger;
  return { NativeTabs };
});

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
});

const inbox = (over: Partial<InboxState>): InboxState => ({
  seen_through: null,
  unseen_count: 0,
  count: 0,
  newest: [],
  ...over,
});

describe("the Inbox tab badge (requirement 9.3)", () => {
  it("carries the number of items that arrived since the person last looked, and says it in the tab's name", async () => {
    jest
      .spyOn(financeV2Api.reads, "inboxState")
      .mockResolvedValue(inbox({ unseen_count: 3, count: 5 }));
    mountScreen(<TabsLayout />);
    expect((await screen.findByTestId("badge")).props.children).toBe("3");
    expect(screen.getByTestId("tab-tasks").props.accessibilityLabel).toBe(
      "Inbox, 3 new",
    );
    // The tabs show no text, so every one is named for screen readers.
    expect(screen.getByTestId("tab-home").props.accessibilityLabel).toBe(
      "Home",
    );
  });

  it("shows no badge, and a plain name, when nothing is new, and caps a long count", async () => {
    const spy = jest
      .spyOn(financeV2Api.reads, "inboxState")
      .mockResolvedValue(inbox({}));
    const view = mountScreen(<TabsLayout />);
    await screen.findByTestId("tab-tasks");
    await waitFor(() => expect(view.client.isFetching()).toBe(0));
    expect(screen.queryByTestId("badge")).toBeNull();
    expect(screen.getByTestId("tab-tasks").props.accessibilityLabel).toBe(
      "Inbox",
    );
    expect(spy).toHaveBeenCalled();
    expect(countLabel(100)).toBe("99+");
    expect(countLabel(99)).toBe("99");
    expect(inboxTabName(120)).toBe("Inbox, 120 new");
  });

  it("is still a plain tab bar when the count cannot be read", async () => {
    jest
      .spyOn(financeV2Api.reads, "inboxState")
      .mockRejectedValue(new Error("down"));
    const view = mountScreen(<TabsLayout />);
    await screen.findByTestId("tab-tasks");
    await waitFor(() => expect(view.client.isFetching()).toBe(0));
    expect(screen.queryByTestId("badge")).toBeNull();
  });
});

describe('the "+" tab', () => {
  it("is held by the native bar and opens + New, which opens the screen and remembers the choice", async () => {
    jest.spyOn(financeV2Api.reads, "inboxState").mockResolvedValue(inbox({}));
    const view = mountScreen(<TabsLayout />);
    expect(screen.queryByRole("header", { name: "Customer" })).toBeNull();
    fireEvent.press(screen.getByText("press new (held)"));
    for (const group of ["Customer", "Vendor", "Other"]) {
      expect(screen.getByRole("header", { name: group })).toBeTruthy();
    }
    expect(screen.queryByText("Frequent")).toBeNull();
    fireEvent.press(screen.getByRole("button", { name: "Expense" }));
    expect(mockPush).toHaveBeenLastCalledWith("/purchases/expenses/new");
    await waitFor(() => expect(AsyncStorage.setItem).toHaveBeenCalled());

    fireEvent.press(screen.getByText("press new (held)"));
    expect(await screen.findByText("Frequent")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Expense" }).length).toBe(2);
    await waitFor(() => expect(view.client.isFetching()).toBe(0));
  });
});

describe("what is new", () => {
  it("is everything for a person who never looked, and what was created after the cursor otherwise", () => {
    const fresh = needItem({ created_at: hoursFromNow(-1) });
    const old = needItem({ created_at: hoursFromNow(-30) });
    expect(isUnseen(fresh, null)).toBe(true);
    expect(isUnseen(old, null)).toBe(true);
    expect(isUnseen(fresh, hoursFromNow(-10))).toBe(true);
    expect(isUnseen(old, hoursFromNow(-10))).toBe(false);
    expect(isUnseen(fresh, fresh.created_at)).toBe(false);
    expect(isUnseen(fresh, "not a date")).toBe(false);
  });
});
