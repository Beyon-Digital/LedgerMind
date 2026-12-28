import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
import { gstApi, taxV2Api } from "@finops/api-client";

import { getPreferences } from "../src/lib/preferences";
import { TaxScreen } from "../src/screens/tax/TaxScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => true }),
  Stack: { Screen: () => null },
}));
jest.mock("../src/lib/preferences", () => ({ getPreferences: jest.fn() }));

const country = (code: string) =>
  jest.mocked(getPreferences).mockResolvedValue({ country: code } as never);
const registered = (registrations: unknown[], can_configure = true) =>
  jest
    .spyOn(taxV2Api, "registrations")
    .mockResolvedValue({ registrations, can_configure } as never);
const ON = { is_active: true, registration_number: "27ABCDE1234F1Z5" };

beforeEach(() => {
  mockPush.mockClear();
  jest.spyOn(gstApi, "draft").mockResolvedValue(null);
});
afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
});

it("leads a new business to its GSTIN, with the rest one tap away", async () => {
  country("IN");
  registered([]);
  mountScreen(<TaxScreen />);
  fireEvent.press(await screen.findByText("Add registration"));
  expect(mockPush).toHaveBeenLastCalledWith("/tax/registrations?add=1");
  fireEvent.press(screen.getByText("Prepare GST"));
  expect(mockPush).toHaveBeenLastCalledWith("/tax/prepare");
});

it("leads a registered one to this month", async () => {
  country("IN");
  registered([ON]);
  mountScreen(<TaxScreen />);
  fireEvent.press(await screen.findByText("Prepare GST"));
  expect(mockPush).toHaveBeenLastCalledWith("/tax/prepare");
  expect(screen.getByText("27ABCDE1234F1Z5")).toBeTruthy();
  expect(screen.queryByText("Add registration")).toBeNull();
});

it("offers no registration to someone who may not add one", async () => {
  country("IN");
  registered([], false);
  mountScreen(<TaxScreen />);
  expect(await screen.findByText("Prepare GST")).toBeTruthy();
  expect(screen.queryByText("Add registration")).toBeNull();
});

it("keeps India's GST out of another country's tax", async () => {
  country("US");
  registered([ON]);
  mountScreen(<TaxScreen />);
  expect(await screen.findByText("Registrations")).toBeTruthy();
  expect(screen.queryByText("Prepare GST")).toBeNull();
  expect(screen.queryByText("Returns")).toBeNull();
});
