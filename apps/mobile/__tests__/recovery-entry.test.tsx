//! The screens that hand a closed period or an unknown outcome to the recovery
//! screens, where the web does: payment release, a purchase request and close.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { ApiError, financeV2Api } from "@finops/api-client";

import { openCloseRun } from "../src/lib/close";
import { createRequisition } from "../src/lib/workbench";
import { CloseScreen } from "../src/screens/close/CloseScreen";
import { ReleasePaymentScreen } from "../src/screens/payments/ReleasePaymentScreen";
import { ProcurementScreen } from "../src/screens/procurement/ProcurementScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    replace: jest.fn(),
    back: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => {
  const { Text } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      children,
      headerActions = [],
    }: {
      children: React.ReactNode;
      headerActions?: Array<{ label: string; onPress: () => void }>;
    }) => (
      <>
        {headerActions.map((a) => (
          <Text key={a.label} onPress={a.onPress}>
            {a.label}
          </Text>
        ))}
        {children}
      </>
    ),
  };
});
jest.mock("../src/components/date-field", () => ({ DateField: () => null }));
jest.mock("../src/screens/purchases/OrdersList", () => ({
  OrdersList: () => null,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1", isPending: false }),
}));
jest.mock("../src/lib/payments", () => ({
  ...jest.requireActual("../src/lib/payments"),
  getPaymentIntent: jest.fn(async () => ({
    intent_id: "pi-1",
    book_id: "book-1",
    lifecycle: "APPROVED",
    connector: "SANDBOX",
    value_date: "2026-12-01",
    total: "10.0000",
    currency: "INR",
    targets: [],
  })),
}));
jest.mock("../src/lib/workbench", () => ({
  ...jest.requireActual("../src/lib/workbench"),
  listRequisitions: jest.fn(async () => ({ items: [] })),
  createRequisition: jest.fn(),
}));
jest.mock("../src/lib/close", () => ({
  ...jest.requireActual("../src/lib/close"),
  listCloseDefinitions: jest.fn(async () => [
    { definition_id: "d1", status: "ACTIVE", version: 1, name: "Monthly" },
  ]),
  listFiscalPeriods: jest.fn(async () => [
    {
      id: "p1",
      name: "November 2026",
      state: "OPEN",
      start_date: "2026-11-01",
      end_date: "2026-11-30",
    },
  ]),
  listCloseChecks: jest.fn(async () => []),
  openCloseRun: jest.fn(),
}));

const unknown = new ApiError(422, "server", "unknown", "OUTCOME_UNKNOWN");
const closed = new ApiError(
  422,
  "conflict",
  "November is closed.",
  "PERIOD_CLOSED",
);

beforeEach(() => {
  mockParams = {};
  jest
    .spyOn(financeV2Api, "capabilities")
    .mockResolvedValue({ operations: [] } as never);
});

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

describe("the way to the recovery screens", () => {
  it("checks the outcome of a payment release", async () => {
    mockParams = { intent: "pi-1" };
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockRejectedValue(unknown);
    mountScreen(<ReleasePaymentScreen />);
    fireEvent.press(
      await screen.findByRole("button", { name: "Record payment" }),
    );
    await waitFor(() => expect(mockPush).toHaveBeenCalled());
    const key = command.mock.calls[0]![2];
    expect(mockPush).toHaveBeenCalledWith(
      `/recovery/unknown?op=payments.release&key=${encodeURIComponent(key)}&back=${encodeURIComponent("/payments/release?intent=pi-1")}`,
    );
  });

  it("checks the outcome of a purchase request", async () => {
    jest.mocked(createRequisition).mockRejectedValue(unknown);
    mountScreen(<ProcurementScreen />);
    fireEvent.press(screen.getByText("Request a purchase"));
    fireEvent.changeText(
      await screen.findByPlaceholderText("e.g. 20 packing cartons"),
      "Cartons",
    );
    fireEvent.press(screen.getByText("Continue"));
    fireEvent.press(await screen.findByText("Skip"));
    fireEvent.press(await screen.findByRole("button", { name: "Request" }));
    await waitFor(() => expect(mockPush).toHaveBeenCalled());
    expect(mockPush.mock.calls[0]![0]).toContain(
      "/recovery/unknown?op=procurement.requisition.create&key=requisition-",
    );
  });

  it("says why a locked month stops the close", async () => {
    jest.mocked(openCloseRun).mockRejectedValue(closed);
    mountScreen(<CloseScreen />);
    await waitFor(() =>
      expect(mockPush).toHaveBeenCalledWith(
        "/recovery/period-blocked?back=%2Fclose&reason=November%20is%20closed.",
      ),
    );
  });
});
