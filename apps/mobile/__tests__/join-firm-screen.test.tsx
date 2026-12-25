import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
import { ApiError, firmApi } from "@finops/api-client";

import { rememberFirmLink, takeFirmLink } from "../src/lib/firm";
import { JoinFirmScreen } from "../src/screens/firm/JoinFirmScreen";
import { JoinScreen } from "../src/screens/settings/JoinScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockReplace = jest.fn();
let mockParams: { token?: string } = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: jest.fn(),
    replace: mockReplace,
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));

const request = jest.spyOn(firmApi, "acceptMemberLink");
const joined = { id: "f1", name: "Shah & Co", firm_role: "MANAGER" } as const;

afterEach(() => {
  mockParams = {};
  stopQueries();
  jest.clearAllMocks();
});

describe("joining a firm from a member link", () => {
  it("accepts the link's token once and goes to Clients", async () => {
    mockParams = { token: "tok-1" };
    request.mockResolvedValue(joined);
    mountScreen(<JoinFirmScreen />);
    fireEvent.press(await screen.findByText("See clients"));
    expect(screen.getByText("You’ve joined Shah & Co")).toBeTruthy();
    expect(screen.getByText("Manager")).toBeTruthy();
    expect(request).toHaveBeenCalledTimes(1);
    expect(request).toHaveBeenCalledWith("tok-1");
    expect(mockReplace).toHaveBeenCalledWith("/firm");
  });

  it("takes a pasted link when opened without one", async () => {
    request.mockResolvedValue(joined);
    mountScreen(<JoinFirmScreen />);
    fireEvent.changeText(
      screen.getByLabelText("Firm link"),
      "ledgermind://firm/join?token=ab%2Bc",
    );
    fireEvent.press(screen.getByText("Join"));
    await screen.findByText("See clients");
    expect(request).toHaveBeenCalledWith("ab+c");
  });

  it("refuses a link with no token in it", () => {
    mountScreen(<JoinFirmScreen />);
    fireEvent.changeText(
      screen.getByLabelText("Firm link"),
      "https://books.test/app/firm/join",
    );
    fireEvent.press(screen.getByText("Join"));
    expect(screen.getByText(/link is incomplete/)).toBeTruthy();
    expect(request).not.toHaveBeenCalled();
  });

  it("offers no retry for a spent link", async () => {
    mockParams = { token: "used" };
    request.mockRejectedValue(new ApiError(403, "forbidden", "no"));
    mountScreen(<JoinFirmScreen />);
    await screen.findByText(/already been used/);
    expect(screen.queryByText("Try again")).toBeNull();
  });

  it("retries when the server could not have spent the token", async () => {
    mockParams = { token: "tok-2" };
    request
      .mockRejectedValueOnce(new ApiError(503, "server", "down"))
      .mockResolvedValue(joined);
    mountScreen(<JoinFirmScreen />);
    fireEvent.press(await screen.findByText("Try again"));
    await screen.findByText("See clients");
  });

  it("keeps one firm link through sign-in", () => {
    rememberFirmLink("abc");
    expect(takeFirmLink()).toBe("abc");
    expect(takeFirmLink()).toBeNull();
  });
});

describe("a firm link pasted where a workspace invite goes", () => {
  it("is sent to the firm screen, not spent as a workspace invite", () => {
    mountScreen(<JoinScreen />);
    fireEvent.changeText(
      screen.getByLabelText("Invite link"),
      "https://books.test/app/firm/join?token=tok-9",
    );
    fireEvent.press(screen.getByText("Join"));
    expect(mockReplace).toHaveBeenCalledWith({
      pathname: "/firm/join",
      params: { token: "tok-9" },
    });
    expect(request).not.toHaveBeenCalled();
  });
});
