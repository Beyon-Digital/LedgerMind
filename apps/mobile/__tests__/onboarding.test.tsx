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

const mockReplace = jest.fn();
const mockRouter = { replace: mockReplace, push: jest.fn() };
jest.mock("expo-router", () => ({
  useRouter: () => mockRouter,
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
