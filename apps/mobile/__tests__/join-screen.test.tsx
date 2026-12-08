import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
import { ApiError } from "@finops/api-client";

import {
  acceptInvitation,
  inviteToken,
  rememberInvite,
  takeInvite,
} from "../src/lib/settings";
import { selectWorkspace } from "../src/lib/workspace";
import { JoinScreen } from "../src/screens/settings/JoinScreen";
import { WorkspaceScreen } from "../src/screens/workspace/WorkspaceScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockReplace = jest.fn();
const mockNavigate = jest.fn();
let mockParams: { token?: string } = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockNavigate,
    replace: mockReplace,
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/workspace", () => ({
  ...jest.requireActual("../src/lib/workspace"),
  selectWorkspace: jest.fn(),
}));
jest.mock("../src/lib/settings", () => ({
  ...jest.requireActual("../src/lib/settings"),
  acceptInvitation: jest.fn(),
}));

afterEach(() => {
  mockParams = {};
  stopQueries();
  jest.clearAllMocks();
});

describe("joining from an invite", () => {
  it("accepts the link's token once and opens the workspace", async () => {
    mockParams = { token: "tok-1" };
    jest.mocked(acceptInvitation).mockResolvedValue({ id: "t9", name: "Acme" });
    mountScreen(<JoinScreen />);
    fireEvent.press(await screen.findByText("Open workspace"));
    expect(screen.getByText("You’ve joined Acme")).toBeTruthy();
    expect(acceptInvitation).toHaveBeenCalledTimes(1);
    expect(selectWorkspace).toHaveBeenCalledWith("t9");
    expect(mockReplace).toHaveBeenCalledWith("/home");
  });

  it("takes a pasted link when opened without one", async () => {
    jest.mocked(acceptInvitation).mockResolvedValue({ id: "t9", name: "Acme" });
    mountScreen(<JoinScreen />);
    fireEvent.changeText(
      screen.getByLabelText("Invite link"),
      "https://books.test/app/join?token=ab%2Bc",
    );
    fireEvent.press(screen.getByText("Join"));
    await screen.findByText("Open workspace");
    expect(acceptInvitation).toHaveBeenCalledWith("ab+c");
  });

  it("offers no retry for a spent link", async () => {
    mockParams = { token: "used" };
    jest
      .mocked(acceptInvitation)
      .mockRejectedValue(new ApiError(403, "forbidden", "no"));
    mountScreen(<JoinScreen />);
    await screen.findByText(/already been used/);
    expect(screen.queryByText("Try again")).toBeNull();
  });

  it("retries when the server could not have spent the token", async () => {
    mockParams = { token: "tok-2" };
    jest
      .mocked(acceptInvitation)
      .mockRejectedValueOnce(new ApiError(503, "server", "down"))
      .mockResolvedValue({ id: "t9", name: "Acme" });
    mountScreen(<JoinScreen />);
    fireEvent.press(await screen.findByText("Try again"));
    await screen.findByText("Open workspace");
  });

  it("reads a token from a link and keeps one invite through sign-in", () => {
    expect(inviteToken("ledgermind://join?token=abc")).toBe("abc");
    expect(inviteToken(" abc ")).toBe("abc");
    expect(inviteToken("https://books.test/app/join")).toBeNull();
    rememberInvite("abc");
    expect(takeInvite()).toBe("abc");
    expect(takeInvite()).toBeNull();
  });
});

describe("the workspace switcher", () => {
  it("offers a way to join with an invite", () => {
    mountScreen(<WorkspaceScreen />);
    fireEvent.press(screen.getByText("Join with an invite"));
    expect(mockNavigate).toHaveBeenCalledWith("/join");
  });
});
