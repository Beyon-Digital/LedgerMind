import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2 } from "@finops/api-client";

import { useFirms } from "../src/lib/firm";
import { INNER_PAGES, MENU_SECTIONS, MORE_ROWS } from "../src/lib/nav";
import { getPreferences } from "../src/lib/preferences";
import { MenuScreen } from "../src/screens/more/MenuScreen";
import { SectionScreen } from "../src/screens/more/SectionScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
let mockSection = "sales";
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => false }),
  useLocalSearchParams: () => ({ section: mockSection }),
  Redirect: ({ href }: { href: string }) => {
    const { Text } = jest.requireActual("react-native");
    return <Text>{`to ${href}`}</Text>;
  },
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
  it("shows one row for each part of the business, in order, and no page yet", () => {
    workspaceIn("US");
    mountScreen(<MenuScreen />);
    const rows = screen
      .getAllByRole("button")
      .map((node) => node.props.accessibilityLabel);
    expect(rows.filter((name) => name && name !== "Switch workspace")).toEqual([
      "Sales",
      "Purchases",
      "Banking",
      "Tax",
      "Contacts",
      "Items",
      "Reports",
      "Accounting",
      "Settings",
    ]);
    expect(
      screen.getByText("Invoices, quotes, payments received"),
    ).toBeTruthy();
    fireEvent.press(screen.getByRole("button", { name: "Sales" }));
    expect(mockPush).toHaveBeenLastCalledWith("/menu/sales");
    // These two have a start page of their own.
    fireEvent.press(screen.getByRole("button", { name: "Banking" }));
    expect(mockPush).toHaveBeenLastCalledWith("/banking");
    fireEvent.press(screen.getByRole("button", { name: "Tax" }));
    expect(mockPush).toHaveBeenLastCalledWith("/tax");
  });

  it("reaches every page: from its section, and by its name", () => {
    workspaceIn("US");
    for (const section of MENU_SECTIONS) {
      mockSection = section.id;
      const view = mountScreen(<SectionScreen />);
      for (const page of section.items) {
        expect(screen.getByText(page.about)).toBeTruthy();
        fireEvent.press(
          screen.getByRole("button", {
            // The tax page goes by what the country calls it.
            name: page.id === "tax" ? "Tax" : (page.name ?? page.label),
          }),
        );
        expect(mockPush).toHaveBeenLastCalledWith(page.route);
      }
      view.unmount();
    }
    mountScreen(<MenuScreen />);
    const find = screen.getByLabelText("Find a page");
    for (const section of MENU_SECTIONS)
      for (const page of section.items) {
        fireEvent.changeText(find, page.label);
        // Two pages may share a word, so it is told by its line.
        fireEvent.press(screen.getByText(page.about));
        expect(mockPush).toHaveBeenLastCalledWith(page.route);
      }
  });

  it("finds what Banking and Tax hold on their own pages by the section's name", async () => {
    workspaceIn("IN");
    mountScreen(<MenuScreen />);
    await screen.findByText("GST");
    const find = screen.getByLabelText("Find a page");
    for (const id of ["banking", "tax"] as const) {
      fireEvent.changeText(find, id === "tax" ? "gst" : "banking");
      const pages = [
        ...MENU_SECTIONS.find((section) => section.id === id)!.items,
        ...INNER_PAGES[id]!,
      ];
      for (const page of pages) {
        fireEvent.press(screen.getByText(page.about));
        expect(mockPush).toHaveBeenLastCalledWith(page.route);
      }
    }
  });

  it("leaves India's returns out elsewhere, and an unknown section goes back to More", () => {
    workspaceIn("US");
    const first = mountScreen(<MenuScreen />);
    fireEvent.changeText(screen.getByLabelText("Find a page"), "tax");
    expect(screen.getByRole("button", { name: "Tax rules" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "GST returns" })).toBeNull();
    first.unmount();
    mockSection = "nope";
    mountScreen(<SectionScreen />);
    expect(screen.getByText("to /menu")).toBeTruthy();
    expect(MORE_ROWS).toHaveLength(9);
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
    mockSection = "settings";
    mountScreen(<SectionScreen />);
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
