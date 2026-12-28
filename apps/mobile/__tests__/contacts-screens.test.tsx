//! All contacts with what each owes and is owed, and one contact's record.

import React from "react";
import { Alert } from "react-native";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2Api, requestJson } from "@finops/api-client";

import { AllContactsScreen } from "../src/screens/contacts/AllContactsScreen";
import { ContactRecordScreen } from "../src/screens/contacts/ContactRecordScreen";
import { ContactsScreen } from "../src/screens/contacts/ContactsScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    back: jest.fn(),
    replace: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("@finops/api-client", () => ({
  ...jest.requireActual("@finops/api-client"),
  requestJson: jest.fn(),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));

const page = (items: unknown[]) => ({ items, next_cursor: null });

const record = {
  party_id: "p1",
  display_name: "Zed Traders",
  status: "ACTIVE",
  notes: "",
  row_version: 5,
  roles: ["CUSTOMER", "VENDOR"],
  default_payment_terms_id: null,
  default_payment_terms: null,
  credit_limit: "250000.0000",
  default_currency: "INR",
  tax_treatment: "REGISTERED",
  warnings: [],
  duplicates: [],
  merged_into: null,
  merged_from: [],
  addresses: [],
  channels: [
    {
      channel_id: "c1",
      channel: "EMAIL",
      channel_value: "ap@zed.test",
      is_primary: true,
    },
  ],
  tax_identities: [],
};

let reads: Record<string, unknown> = {};
const command = jest.fn();

beforeEach(() => {
  reads = {
    "commercial/search_parties": page([
      {
        party_id: "p1",
        display_name: "Zed Traders",
        status: "ACTIVE",
        roles: ["CUSTOMER"],
        email: "ap@zed.test",
        balances: [
          { currency: "INR", receivable: "500.0000", payable: "20.0000" },
        ],
      },
      {
        party_id: "p2",
        display_name: "Acme Supplies",
        status: "INACTIVE",
        roles: ["VENDOR"],
        email: null,
        balances: [
          { currency: "INR", receivable: "0.0000", payable: "10.0000" },
          { currency: "USD", receivable: "0.0000", payable: "3.5000" },
        ],
      },
    ]),
    "commercial/get_party": record,
    "commercial/list_payment_terms": page([]),
    "commercial/list_beneficiaries": page([]),
    "commercial/list_headers": page([
      {
        header_id: "h1",
        document_kind: "INVOICE",
        status: "ISSUED",
        document_number: "INV-7",
        temporary_ref: "tmp",
        currency: "INR",
        issue_date: "2026-11-01",
        due_date: null,
        gross_total: "118.0000",
        lines_gross_total: "118.0000",
        created_at: "2026-11-01T00:00:00+00:00",
      },
    ]),
  };
  jest.mocked(requestJson).mockImplementation(async (path: string) => {
    if (path.startsWith("/api/v1/preferences"))
      return { base_currency: "INR", country: "IN" } as never;
    const name = path.split("?")[0]!.replace("/api/v2/finance/reads/", "");
    if (!(name in reads)) throw new Error(`no fixture for ${name}`);
    return { ok: true, data: reads[name] } as never;
  });
  jest
    .spyOn(financeV2Api, "capabilities")
    .mockResolvedValue({ ok: true, data: { operations: [] } } as never);
  command.mockResolvedValue({ receipt: { state: "SUCCEEDED", result: {} } });
  jest.spyOn(financeV2Api, "commandWithRecovery").mockImplementation(command);
});

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
  mockParams = {};
});

describe("a new customer", () => {
  it("warns of similar records as the name is typed, and opens one", async () => {
    mockParams = { new: "1" };
    reads["commercial/list_contacts"] = page([]);
    reads["commercial/find_party_duplicates"] = {
      items: [
        {
          party_id: "p1",
          display_name: "Zed Traders",
          status: "ACTIVE",
          reasons: ["name"],
          row_version: 1,
        },
      ],
    };
    mountScreen(
      <ContactsScreen kind="CUSTOMER" title="Customers" plural="Customers" />,
    );
    fireEvent.changeText(
      await screen.findByPlaceholderText("Ada Supplies"),
      "Zed",
    );
    expect(
      await screen.findByText("Similar records already exist."),
    ).toBeTruthy();
    expect(screen.getByText("similar name")).toBeTruthy();
    fireEvent.press(screen.getByText("Zed Traders"));
    expect(mockPush).toHaveBeenLastCalledWith("/contacts/p1");
  });
});

describe("All contacts", () => {
  it("says what each owes and is owed, per currency, and opens the record", async () => {
    mountScreen(<AllContactsScreen />);
    // One each way, too, goes under the name.
    await screen.findByText(/Owes you ₹500\.00 · You owe ₹20\.00$/);
    // Two currencies one way wrap under the name, with the status in words.
    expect(
      screen.getByText("Inactive · Vendor · You owe ₹10.00 · You owe $3.50"),
    ).toBeTruthy();
    fireEvent.press(screen.getByText("Zed Traders"));
    expect(mockPush).toHaveBeenLastCalledWith("/contacts/p1");
  });

  it("shows a failed load with a retry", async () => {
    delete reads["commercial/search_parties"];
    mountScreen(<AllContactsScreen />);
    await screen.findByText("Contacts could not be loaded");
    expect(screen.getByText("Try again")).toBeTruthy();
  });
});

describe("a contact record", () => {
  beforeEach(() => {
    mockParams = { id: "p1" };
  });

  it("has a summary, transactions and details, and asks Copilot about the party", async () => {
    mountScreen(<ContactRecordScreen />);
    await screen.findByText("₹2,50,000.00");
    expect(screen.getByText("Customer, Vendor")).toBeTruthy();
    fireEvent.press(screen.getByLabelText("Ask Copilot about Zed Traders"));
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=party%3Ap1&label=Zed+Traders",
    );

    fireEvent.press(screen.getByText("Transactions"));
    fireEvent.press(await screen.findByText("Invoice INV-7"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/invoices/h1");

    fireEvent.press(screen.getByText("Details"));
    expect(await screen.findByText("ap@zed.test")).toBeTruthy();
    expect(screen.getByText("No addresses yet.")).toBeTruthy();
    await screen.findByText("No bank details yet.");
  });

  it("removes an email only after asking, against the version it read", async () => {
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    mountScreen(<ContactRecordScreen />);
    fireEvent.press(await screen.findByText("Details"));
    fireEvent.press(await screen.findByText("ap@zed.test"));
    fireEvent.press(screen.getByText("Remove"));
    expect(command).not.toHaveBeenCalled();
    alert.mock.calls[0]![2]![1]!.onPress!();
    await waitFor(() => expect(command).toHaveBeenCalled());
    expect(command.mock.calls[0]![0]).toBe("commercial.party.update");
    expect(command.mock.calls[0]![1]).toMatchObject({
      party_id: "p1",
      expected_version: 5,
      remove_channel_ids: ["c1"],
    });
  });

  it("saves edited details and shows a refusal inline", async () => {
    command.mockResolvedValue({
      receipt: { state: "FAILED", error_reason: "version_conflict" },
    });
    mountScreen(<ContactRecordScreen />);
    fireEvent.press(await screen.findByText("Edit details"));
    fireEvent.press(screen.getByText("More"));
    fireEvent.changeText(screen.getByLabelText("Credit limit"), "5000.50");
    fireEvent.press(screen.getByText("Save"));
    await screen.findByText(
      "Someone changed this record. Reload it and try again.",
    );
    expect(command.mock.calls[0]![1]).toMatchObject({
      credit_limit: "5000.50",
    });
  });

  it("adds an address with a state from the list, the rare fields under More", async () => {
    mountScreen(<ContactRecordScreen />);
    fireEvent.press(await screen.findByText("Details"));
    fireEvent.press(await screen.findByText("Add address"));
    expect(screen.queryByLabelText("Address line 2")).toBeNull();
    fireEvent.changeText(screen.getByLabelText("Street address"), "1 MG Road");
    fireEvent.press(screen.getByLabelText("State: Choose a state"));
    fireEvent.press(await screen.findByText("Maharashtra"));
    fireEvent.press(screen.getByText("More"));
    expect(screen.getByLabelText("Country: India")).toBeTruthy();
    fireEvent.press(screen.getAllByText("Add address").at(-1)!);
    await waitFor(() => expect(command).toHaveBeenCalled());
    expect(command.mock.calls[0]![1]).toMatchObject({
      addresses: [
        {
          address_kind: "BILLING",
          line1: "1 MG Road",
          line2: null,
          city: null,
          region: "Maharashtra",
          postal_code: null,
          country_code: "IN",
          is_primary: false,
        },
      ],
    });
  });

  it("sends a bank account number once and shows only its masked form after", async () => {
    command.mockImplementation(async (operation: string) => ({
      receipt:
        operation === "commercial.bank_detail.store"
          ? {
              state: "SUCCEEDED",
              result: { secret_ref: "s1", account_display: "•••• 6789" },
            }
          : { state: "DENIED", error_reason: "no" },
    }));
    mountScreen(<ContactRecordScreen />);
    fireEvent.press(await screen.findByText("Details"));
    fireEvent.press(await screen.findByText("Add bank details"));
    fireEvent.press(screen.getByText("Save payee"));
    expect(screen.getByText("Enter the account number.")).toBeTruthy();
    expect(command).not.toHaveBeenCalled();
    fireEvent.changeText(
      screen.getByLabelText("Account number"),
      "1234 5678-9",
    );
    fireEvent.press(screen.getByText("Save payee"));
    await screen.findByText(/the payee was not recorded/);
    expect(command.mock.calls[0]!.slice(0, 2)).toEqual([
      "commercial.bank_detail.store",
      { account_number: "123456789" },
    ]);
    expect(command.mock.calls[1]!.slice(0, 2)).toEqual([
      "commercial.beneficiary.register",
      {
        party_id: "p1",
        label: "Main account",
        currency: "INR",
        secret_ref: "s1",
        account_display: "•••• 6789",
      },
    ]);
    expect(screen.queryByLabelText("Account number")).toBeNull();
    expect(screen.getByText("•••• 6789")).toBeTruthy();
    // Trying again records the payee, and does not send the number again.
    fireEvent.press(screen.getByText("Save payee"));
    await waitFor(() => expect(command).toHaveBeenCalledTimes(3));
    expect(command.mock.calls[2]![0]).toBe("commercial.beneficiary.register");
  });
});
