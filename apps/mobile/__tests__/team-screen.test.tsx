import React from "react";
import { Alert, Share } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { ApiError } from "@finops/api-client";

import {
  createInviteLink,
  endMember,
  listInviteLinks,
  listMembers,
  revokeInviteLink,
} from "../src/lib/settings";
import { TeamScreen } from "../src/screens/settings/TeamScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => true }),
}));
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
          <Pressable key={action.label} onPress={action.onPress}>
            <Text>{action.label}</Text>
          </Pressable>
        ))}
        {children}
      </View>
    ),
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
}));
jest.mock("../src/lib/settings", () => ({
  ...jest.requireActual("../src/lib/settings"),
  listMembers: jest.fn(),
  listInviteLinks: jest.fn(),
  createInviteLink: jest.fn(),
  endMember: jest.fn(),
  revokeInviteLink: jest.fn(),
}));

beforeEach(() => {
  jest.mocked(listMembers).mockResolvedValue([
    {
      membership_id: "m1",
      user_id: "u1",
      role: "FINANCE_MANAGER",
      version: 4,
      label: "Asha",
      is_you: false,
    },
  ]);
  jest.mocked(listInviteLinks).mockResolvedValue({
    items: [
      {
        id: "l1",
        role: "DATA_ENTRY",
        note: "Ravi",
        status: "PENDING",
        created_at: "2026-12-01T00:00:00+00:00",
        expires_at: "2026-12-11T00:00:00+00:00",
        accepted_at: null,
      },
    ],
    invitable_roles: ["FINANCE_MANAGER", "DATA_ENTRY"],
  });
});
afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const confirmAlert = (label: string) => {
  const call = jest.mocked(Alert.alert).mock.calls.at(-1)!;
  act(() => call[2]!.find((button) => button.text === label)!.onPress!());
};

describe("Settings > Team", () => {
  it("lists people and invite links with role and status in words", async () => {
    mountScreen(<TeamScreen />);
    expect(await screen.findByText("Asha")).toBeTruthy();
    expect(screen.getByText("Finance manager")).toBeTruthy();
    expect(await screen.findByText("Pending")).toBeTruthy();
    expect(screen.getByText(/Data entry · Expires/)).toBeTruthy();
  });

  it("removes a person only after confirming, with the version seen", async () => {
    jest.spyOn(Alert, "alert").mockImplementation(() => {});
    jest.mocked(endMember).mockResolvedValue();
    mountScreen(<TeamScreen />);
    fireEvent.press(await screen.findByText("Asha"));
    fireEvent.press(screen.getByText("Remove"));
    expect(endMember).not.toHaveBeenCalled();
    confirmAlert("Remove");
    await waitFor(() => expect(endMember).toHaveBeenCalledWith("m1", 4));
  });

  it("revokes a pending link after confirming", async () => {
    jest.spyOn(Alert, "alert").mockImplementation(() => {});
    jest.mocked(revokeInviteLink).mockResolvedValue();
    mountScreen(<TeamScreen />);
    fireEvent.press(await screen.findByText("Ravi"));
    confirmAlert("Revoke");
    await waitFor(() => expect(revokeInviteLink).toHaveBeenCalledWith("l1"));
  });

  it("makes a single-use link and shares it", async () => {
    jest.mocked(createInviteLink).mockResolvedValue({ token: "tok-1" });
    const share = jest
      .spyOn(Share, "share")
      .mockResolvedValue({ action: "sharedAction" });
    mountScreen(<TeamScreen />);
    fireEvent.press(await screen.findByText("Invite someone"));
    fireEvent.press(screen.getByText("Create link"));
    fireEvent.press(await screen.findByText("Share link"));
    expect(createInviteLink).toHaveBeenCalledWith({
      role: "DATA_ENTRY",
      ttl_hours: 72,
    });
    expect(share).toHaveBeenCalledWith({
      message: "ledgermind://join?token=tok-1",
    });
    expect(screen.getByText("Shown once. Single use.")).toBeTruthy();
  });

  it("asks for the role in a picker and keeps the expiry quiet", async () => {
    jest.mocked(createInviteLink).mockResolvedValue({ token: "tok-2" });
    mountScreen(<TeamScreen />);
    fireEvent.press(await screen.findByText("Invite someone"));
    fireEvent.press(screen.getByLabelText("Role: Data entry"));
    fireEvent.press((await screen.findAllByText("Finance manager")).at(-1)!);
    fireEvent.changeText(screen.getByLabelText("Who is this for?"), " Mira ");
    expect(screen.queryByText("7 days")).toBeNull();
    fireEvent.press(screen.getByText("Link expires in 3 days"));
    fireEvent.press(screen.getByText("7 days"));
    fireEvent.press(screen.getByText("Create link"));
    expect(await screen.findByText("Share link")).toBeTruthy();
    expect(createInviteLink).toHaveBeenCalledWith({
      role: "FINANCE_MANAGER",
      ttl_hours: 168,
      note: "Mira",
    });
  });

  it("tells anyone but an owner who can manage the team", async () => {
    jest
      .mocked(listMembers)
      .mockRejectedValue(new ApiError(403, "forbidden", "no"));
    mountScreen(<TeamScreen />);
    expect(
      await screen.findByText("Only a workspace owner can manage the team."),
    ).toBeTruthy();
    expect(screen.queryByText("Invite someone")).toBeNull();
  });

  it("offers a retry when the team cannot be read", async () => {
    jest.mocked(listMembers).mockRejectedValueOnce(new Error("down"));
    mountScreen(<TeamScreen />);
    await screen.findByText("We couldn't load the team.");
    fireEvent.press(screen.getByText("Try again"));
    expect(await screen.findByText("Asha")).toBeTruthy();
  });
});
