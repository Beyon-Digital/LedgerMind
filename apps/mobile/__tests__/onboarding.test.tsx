import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { NText } from "@finops/ui-native";
import { financeV2Api } from "@finops/api-client";

import OnboardingScreen from "../src/app/onboarding";
import { WorkspaceGate } from "../src/components/workspace-gate";
import { accountingApi } from "../src/lib/api";
import { workspaceKeys } from "../src/lib/query";
import { activeTenantId, clearWorkspace } from "../src/lib/workspace";
import { mountScreen, stopQueries } from "../test-support/mount";

let mockHasBack = true;
const mockReplace = jest.fn();
const mockRouter = {
  replace: mockReplace,
  push: jest.fn(),
  back: jest.fn(),
};
jest.mock("expo-router", () => ({
  useRouter: () => mockRouter,
  useNavigation: () => ({ canGoBack: () => mockHasBack }),
}));
jest.mock("../src/lib/auth", () => ({
  onAuthChange: () => () => undefined,
  readAccessToken: () => "token",
  signOut: jest.fn(async () => {}),
}));
jest.mock("../src/lib/api", () => ({ accountingApi: { tenants: jest.fn() } }));
jest.mock("../src/lib/preferences", () => ({
  getEntityProfile: jest.fn(async () => ({
    accounting_timezone: "Asia/Kolkata",
  })),
}));
jest.mock("../src/lib/attempt-key", () => ({
  ...jest.requireActual("../src/lib/attempt-key"),
  decide: (_kind: string, _payload: unknown, run: (key: string) => unknown) =>
    run("key"),
}));

beforeEach(() => clearWorkspace());
afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
});

it("opens the workspace just made, whatever list was read before it", async () => {
  const provision = jest.spyOn(financeV2Api, "provisionCompany");
  provision.mockResolvedValue({
    id: "op",
    state: "ACTIVE",
    result_tenant_id: "made",
  } as never);
  jest.mocked(accountingApi.tenants).mockResolvedValue({
    tenant_mappings: [{ tenant_id: "made", label: "Aster Studio" }],
  } as never);
  const view = mountScreen(<OnboardingScreen />);
  view.client.setQueryDefaults(workspaceKeys.tenants(), { gcTime: 60_000 });
  view.client.setQueryData(workspaceKeys.tenants(), { tenant_mappings: [] });

  fireEvent.changeText(
    screen.getByLabelText("Business or workspace name"),
    "Aster Studio",
  );
  fireEvent.press(screen.getByText("Create workspace"));
  await waitFor(() => expect(mockReplace).toHaveBeenCalledWith("/welcome"));

  view.rerenderScreen(
    <WorkspaceGate>
      <NText>The books</NText>
    </WorkspaceGate>,
  );
  expect(await screen.findByText("The books")).toBeTruthy();
  await waitFor(() => expect(accountingApi.tenants).toHaveBeenCalled());
  expect(activeTenantId()).toBe("made");
});

it("has a way back only when there is a page to go back to", () => {
  const view = mountScreen(<OnboardingScreen />);
  fireEvent.press(screen.getByLabelText("Back"));
  expect(mockRouter.back).toHaveBeenCalled();
  view.unmount();
  mockHasBack = false;
  mountScreen(<OnboardingScreen />);
  expect(screen.queryByLabelText("Back")).toBeNull();
});

describe("what the books start with", () => {
  const field = (name: string) =>
    screen.getByLabelText(new RegExp(`^${name}: `)).props.accessibilityLabel;
  const pick = (name: string, search: string, choice: string) => {
    fireEvent.press(screen.getByLabelText(new RegExp(`^${name}: `)));
    fireEvent.changeText(
      screen.getByLabelText(/^Search (countries|currencies|months)$/),
      search,
    );
    fireEvent.press(screen.getByText(choice));
  };

  it("follows the country, and lists nothing until a field is opened", () => {
    mountScreen(<OnboardingScreen />);
    expect(field("Country")).toBe("Country: India");
    expect(field("Base currency")).toBe("Base currency: INR · Indian rupee");
    expect(field("Financial year starts")).toBe("Financial year starts: April");
    expect(screen.queryByText("Australia")).toBeNull();
    expect(screen.queryByText("December")).toBeNull();

    pick("Country", "austr", "Australia");
    expect(field("Base currency")).toBe(
      "Base currency: AUD · Australian dollar",
    );
    expect(field("Financial year starts")).toBe("Financial year starts: July");
  });

  it("keeps what was picked when the country changes, and sends it", async () => {
    const provision = jest
      .spyOn(financeV2Api, "provisionCompany")
      .mockResolvedValue({ id: "op", state: "FAILED" } as never);
    mountScreen(<OnboardingScreen />);
    pick("Base currency", "euro", "EUR · Euro");
    pick("Financial year starts", "oct", "October");
    pick("Country", "sg", "Singapore");
    fireEvent.changeText(
      screen.getByLabelText("Business or workspace name"),
      "Aster Studio",
    );
    fireEvent.press(screen.getByText("Create workspace"));
    await waitFor(() => expect(provision).toHaveBeenCalled());
    // It failed: the form is back as it was left.
    expect(await screen.findByText("Setup didn't finish")).toBeTruthy();
    expect(screen.getByDisplayValue("Aster Studio")).toBeTruthy();
    expect(field("Country")).toBe("Country: Singapore");
    expect(provision.mock.calls[0]![0].preferences).toMatchObject({
      country: "SG",
      base_currency: "EUR",
      fiscal_year_start_month: 10,
    });
  });

  it("shows the page to come while the workspace is being made", async () => {
    jest
      .spyOn(financeV2Api, "provisionCompany")
      .mockResolvedValue({ id: "op", state: "PENDING" } as never);
    jest
      .spyOn(financeV2Api, "provisioningOperation")
      .mockReturnValue(new Promise(() => undefined) as never);
    mountScreen(<OnboardingScreen />);
    fireEvent.changeText(
      screen.getByLabelText("Business or workspace name"),
      "Aster Studio",
    );
    fireEvent.press(screen.getByText("Create workspace"));
    // At once, not when the server first answers.
    expect(screen.getByLabelText("Setting up your workspace")).toBeTruthy();
    expect(screen.queryByText("Create workspace")).toBeNull();
  });
});
