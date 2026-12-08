import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";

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

afterEach(() => {
  stopQueries();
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

  it("calls the tax section GST for an India workspace", async () => {
    workspaceIn("IN");
    mountScreen(<MenuScreen />);
    expect(await screen.findByText("GST")).toBeTruthy();
    expect(screen.queryByText("TAX")).toBeNull();
  });
});
