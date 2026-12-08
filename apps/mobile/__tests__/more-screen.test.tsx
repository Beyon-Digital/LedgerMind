import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2 } from "@finops/api-client";

import { MENU_SECTIONS } from "../src/lib/nav";
import { getPreferences } from "../src/lib/preferences";
import { MenuScreen } from "../src/screens/more/MenuScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => false }),
  usePathname: () => "/menu",
  Stack: { Screen: () => null },
}));
jest.mock("../src/lib/preferences", () => ({ getPreferences: jest.fn() }));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
}));

const emailIn = (enabled: boolean) =>
  jest
    .spyOn(financeV2.reads, "readEvidenceInboundEmail")
    .mockResolvedValue({ enabled, route: null, senders: [] });

beforeEach(() => emailIn(true));
afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const workspaceIn = (country: string) =>
  jest.mocked(getPreferences).mockResolvedValue({ country } as never);

describe("MenuScreen", () => {
  it("offers every page as a tile with its own icon and opens it", () => {
    workspaceIn("US");
    mountScreen(<MenuScreen />);
    const pages = MENU_SECTIONS.flatMap((s) => s.items);
    for (const page of pages) {
      expect(screen.getByRole("button", { name: page.label })).toBeTruthy();
    }
    expect(new Set(pages.map((p) => p.icon)).size).toBe(pages.length);
    fireEvent.press(screen.getByRole("button", { name: "Reports" }));
    expect(mockPush).toHaveBeenCalledWith("/reports");
  });

  it("lists the sections in the standard order, with Tax outside India", () => {
    workspaceIn("US");
    mountScreen(<MenuScreen />);
    const headings = screen
      .getAllByText(
        /^(HOME|SALES|PURCHASES|BANKING|ITEMS|REPORTS|ACCOUNTING|TAX|CONTACTS|SETTINGS)$/,
      )
      .map((node) => node.props.children);
    expect(headings).toEqual([
      "HOME",
      "SALES",
      "PURCHASES",
      "BANKING",
      "ITEMS",
      "REPORTS",
      "ACCOUNTING",
      "TAX",
      "CONTACTS",
      "SETTINGS",
    ]);
  });

  it("leaves Email-in out where the mailbox is not set up", async () => {
    workspaceIn("US");
    emailIn(false);
    mountScreen(<MenuScreen />);
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "Email-in" })).toBeNull(),
    );
    expect(screen.getByRole("button", { name: "Team" })).toBeTruthy();
  });

  it("calls the tax section GST for an India workspace", async () => {
    workspaceIn("IN");
    mountScreen(<MenuScreen />);
    expect(await screen.findByText("GST")).toBeTruthy();
    expect(screen.queryByText("TAX")).toBeNull();
  });
});
