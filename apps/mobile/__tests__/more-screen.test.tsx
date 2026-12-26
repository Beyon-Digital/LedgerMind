import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2 } from "@finops/api-client";

import { useFirms } from "../src/lib/firm";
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
jest.mock("../src/lib/firm", () => ({ useFirms: jest.fn() }));

const inFirms = (
  firms: { id: string; name: string; firm_role: string; clients: number }[],
) => jest.mocked(useFirms).mockReturnValue({ data: firms } as never);

const emailIn = (enabled: boolean) =>
  jest
    .spyOn(financeV2.reads, "readEvidenceInboundEmail")
    .mockResolvedValue({ enabled, route: null, senders: [] });

beforeEach(() => {
  emailIn(true);
  inFirms([]);
});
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
      .getAllByRole("header")
      .map((node) => node.props.children);
    expect(headings).toEqual([
      "Sales",
      "Purchases",
      "Banking",
      "Items",
      "Reports",
      "Accounting",
      "Tax",
      "Contacts",
      "Settings",
    ]);
  });

  it("finds a page by name, and switches workspace from the card", () => {
    workspaceIn("US");
    mountScreen(<MenuScreen />);
    fireEvent.changeText(screen.getByLabelText("Find a page"), "bill");
    expect(screen.getByRole("button", { name: "Bills" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Pay bills" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Invoices" })).toBeNull();
    fireEvent.changeText(screen.getByLabelText("Find a page"), "zzz");
    expect(screen.getByText("No page by that name")).toBeTruthy();
    fireEvent.press(screen.getByRole("button", { name: "Switch workspace" }));
    expect(mockPush).toHaveBeenCalledWith("/workspace");
  });

  it("leaves Email-in out where the mailbox is not set up", async () => {
    workspaceIn("US");
    emailIn(false);
    mountScreen(<MenuScreen />);
    await waitFor(() =>
      // A boolean: printing the element on each failed poll outlasts the wait.
      expect(screen.queryByRole("button", { name: "Email-in" }) === null).toBe(
        true,
      ),
    );
    expect(screen.getByRole("button", { name: "Team" })).toBeTruthy();
  });

  it("offers Clients only to a person who belongs to a firm", () => {
    workspaceIn("US");
    const first = mountScreen(<MenuScreen />);
    expect(screen.queryByRole("button", { name: "Clients" })).toBeNull();
    first.unmount();

    inFirms([
      { id: "f1", name: "Shah & Co", firm_role: "PARTNER", clients: 24 },
    ]);
    mountScreen(<MenuScreen />);
    expect(screen.getByText("Shah & Co")).toBeTruthy();
    expect(screen.getByText("24")).toBeTruthy();
    fireEvent.press(screen.getByRole("button", { name: "Clients" }));
    expect(mockPush).toHaveBeenCalledWith("/firm");

    // It is found by name like any page, and left out of other searches.
    fireEvent.changeText(screen.getByLabelText("Find a page"), "clie");
    expect(screen.getByRole("button", { name: "Clients" })).toBeTruthy();
    expect(screen.queryByText("No page by that name")).toBeNull();
    fireEvent.changeText(screen.getByLabelText("Find a page"), "bill");
    expect(screen.queryByRole("button", { name: "Clients" })).toBeNull();
  });

  it("leaves the firm's client count out for staff, who see only their own", () => {
    workspaceIn("US");
    inFirms([{ id: "f1", name: "Shah & Co", firm_role: "STAFF", clients: 24 }]);
    mountScreen(<MenuScreen />);
    expect(screen.getByRole("button", { name: "Clients" })).toBeTruthy();
    expect(screen.queryByText("24") === null).toBe(true);
  });

  it("calls the tax section GST for an India workspace", async () => {
    workspaceIn("IN");
    mountScreen(<MenuScreen />);
    expect(await screen.findByText("GST")).toBeTruthy();
    expect(screen.queryByText("Tax")).toBeNull();
  });
});
