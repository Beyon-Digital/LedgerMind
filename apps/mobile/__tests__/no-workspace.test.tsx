import React from "react";
import { act, fireEvent, screen } from "@testing-library/react-native";

import TabsLayout from "../src/app/(app)/(tabs)/_layout";
import { signOut } from "../src/lib/auth";
import { useFirms } from "../src/lib/firm";
import { clearWorkspace, selectWorkspace } from "../src/lib/workspace";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({ useRouter: () => ({ push: mockPush }) }));
jest.mock("expo-router/unstable-native-tabs", () => {
  const { Text } = jest.requireActual("react-native");
  const NativeTabs = () => <Text>The tabs</Text>;
  NativeTabs.Trigger = Object.assign(() => null, {
    Icon: () => null,
    Label: () => null,
    Badge: () => null,
  });
  return { NativeTabs };
});
jest.mock("../src/lib/auth", () => ({ signOut: jest.fn(async () => {}) }));
jest.mock("../src/lib/firm", () => ({ useFirms: jest.fn() }));
jest.mock("../src/lib/inbox-hooks", () => ({
  useInboxState: () => ({ data: undefined }),
}));

const firms = jest.mocked(useFirms);

beforeEach(() => {
  clearWorkspace();
  firms.mockReturnValue({ data: undefined } as never);
});
afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
});

it("asks a person with no workspace to make or join one", () => {
  mountScreen(<TabsLayout />);
  fireEvent.press(screen.getByText("Create a workspace"));
  expect(mockPush).toHaveBeenLastCalledWith("/onboarding");
  fireEvent.press(screen.getByText("Join with an invite"));
  expect(mockPush).toHaveBeenLastCalledWith("/join");
  expect(screen.queryByText("Clients")).toBeNull();
  fireEvent.press(screen.getByText("Sign out"));
  expect(signOut).toHaveBeenCalled();
  expect(screen.queryByText("The tabs")).toBeNull();
});

it("offers a firm's own people their clients", () => {
  firms.mockReturnValue({ data: [{ id: "f1" }] } as never);
  mountScreen(<TabsLayout />);
  fireEvent.press(screen.getByText("Clients"));
  expect(mockPush).toHaveBeenLastCalledWith("/firm");
});

it("shows the tabs as soon as there is a workspace", () => {
  mountScreen(<TabsLayout />);
  act(() => selectWorkspace("made"));
  expect(screen.getByText("The tabs")).toBeTruthy();
  expect(screen.queryByText("No workspace yet")).toBeNull();
});
