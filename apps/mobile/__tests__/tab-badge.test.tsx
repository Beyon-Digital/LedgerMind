import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2Api, type InboxState } from "@finops/api-client";

import TabsLayout from "../src/app/(app)/(tabs)/_layout";
import {
  countLabel,
  isUnseen,
  inboxTabName,
} from "../src/screens/tasks/unseen";
import { selectWorkspace } from "../src/lib/workspace";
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
  Trigger.Label = ({
    hidden,
    children,
  }: {
    hidden?: boolean;
    children: string;
  }) => (hidden ? null : <Text testID="tab-label">{children}</Text>);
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

// Without a workspace there are no tabs (no-workspace.test.tsx).
beforeEach(() => selectWorkspace("fixture-tenant"));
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

describe("the names on the bar", () => {
  it("are shown under every icon", async () => {
    jest.spyOn(financeV2Api.reads, "inboxState").mockResolvedValue(inbox({}));
    const view = mountScreen(<TabsLayout />);
    expect(
      screen.getAllByTestId("tab-label").map((node) => node.props.children),
    ).toEqual(["Home", "Inbox", "Add", "Copilot", "More"]);
    await waitFor(() => expect(view.client.isFetching()).toBe(0));
  });
});

describe("the Add tab", () => {
  it("is held by the native bar and opens the Add sheet", async () => {
    jest.spyOn(financeV2Api.reads, "inboxState").mockResolvedValue(inbox({}));
    const view = mountScreen(<TabsLayout />);
    fireEvent.press(screen.getByText("press new (held)"));
    expect(mockPush).toHaveBeenCalledWith("/create");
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
