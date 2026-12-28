import React from "react";
import { Alert } from "react-native";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  blankGstDraft,
  blankGstRecord,
  gstApi,
  indiaToday,
  type GstDraft,
  type GstDraftInput,
} from "@finops/api-client";

import { GstReturnScreen } from "../src/screens/tax/GstReturnScreen";
import { monthTitle, recentMonths } from "../src/screens/tax/gst-words";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockBack = jest.fn();
const mockRouter = {
  back: mockBack,
  replace: jest.fn(),
  canGoBack: () => true,
};
jest.mock("expo-router", () => {
  const { View } = jest.requireActual("react-native");
  return {
    useRouter: () => mockRouter,
    Stack: {
      Screen: ({
        options,
      }: {
        options: { headerLeft?: () => React.ReactNode };
      }) => <View>{options.headerLeft?.()}</View>,
    },
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "fixture-tenant",
}));
jest.mock("../src/lib/documents", () => ({
  ...jest.requireActual("../src/lib/documents"),
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
let mockKnown = { name: "", gstin: "" };
jest.mock("../src/screens/tax/use-gst-identity", () => ({
  useGstIdentity: () => mockKnown,
}));

const period = indiaToday().slice(0, 7);
const none = {
  taxable_amount: "0.0000",
  cgst: "0",
  sgst: "0",
  igst: "0",
  cess: "0",
};
const draftOf = (input: GstDraftInput, version = 1): GstDraft =>
  ({
    entity_id: "e",
    version,
    input,
    snapshot_digest: "d",
    created_at: "2026-12-01T00:00:00Z",
    summary: {
      status: "DRAFT",
      as_of: "2026-12-01",
      included: 0,
      needs_review: 1,
      outside_period: 0,
      issues: ["The GSTIN is not confirmed."],
      sales: none,
      purchases: none,
    },
  }) as never;

beforeEach(() => {
  mockKnown = { name: "Aster Studio", gstin: "27ABCDE1234F1Z5" };
  jest.spyOn(gstApi, "draft").mockResolvedValue(null);
});
afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  mockBack.mockClear();
});
const next = () => fireEvent.press(screen.getByText("Continue"));

it("starts with what the books know, but never says it was checked", async () => {
  mountScreen(<GstReturnScreen />);
  expect(await screen.findByText("Which month?")).toBeTruthy();
  expect(screen.getByLabelText(`Month: ${monthTitle(period)}`)).toBeTruthy();
  await waitFor(() =>
    expect(screen.getByLabelText("GSTIN").props.value).toBe("27ABCDE1234F1Z5"),
  );
  expect(screen.getByLabelText("Business name").props.value).toBe(
    "Aster Studio",
  );
  expect(
    screen.getByLabelText("I checked this GSTIN").props.accessibilityState
      .checked,
  ).toBe(false);
});

it("saves the papers to work out the totals, and shares only what was saved", async () => {
  let stored: GstDraftInput | null = null;
  const save = jest.spyOn(gstApi, "save").mockImplementation(async (input) => {
    stored = input;
    return { receipt: { state: "SUCCEEDED" } } as never;
  });
  jest
    .mocked(gstApi.draft)
    .mockImplementation(async () => (stored ? draftOf(stored) : null));
  mountScreen(<GstReturnScreen />);
  await waitFor(() =>
    expect(screen.getByLabelText("Business name").props.value).toBe(
      "Aster Studio",
    ),
  );
  next();
  expect(await screen.findByText("What did you sell and buy?")).toBeTruthy();
  next();
  expect(
    await screen.findByText("Do your purchases match GSTR-2B?"),
  ).toBeTruthy();
  expect(save).not.toHaveBeenCalled();
  // Skipping the match does not skip the saving.
  fireEvent.press(screen.getByText("Skip"));
  expect(await screen.findByText("Do these totals look right?")).toBeTruthy();
  expect(save).toHaveBeenCalledTimes(1);
  expect(save.mock.calls[0]![0]).toMatchObject({
    period,
    business_name: "Aster Studio",
    gstin: "27ABCDE1234F1Z5",
    registration_confirmed: false,
  });
  expect(
    screen.getByText(
      "Nothing checked yet. That does not make this a nil return.",
    ),
  ).toBeTruthy();
  // Counted at once, read when wanted.
  expect(screen.queryByText("The GSTIN is not confirmed.")).toBeNull();
  fireEvent.press(screen.getByText("Open questions (1)"));
  expect(screen.getByText("The GSTIN is not confirmed.")).toBeTruthy();
  next();
  expect(await screen.findByText("Share with your accountant")).toBeTruthy();
  fireEvent.press(screen.getByText("Done"));
  expect(mockBack).toHaveBeenCalled();
});

it("stays before the totals when the papers could not be saved, with the same key next time", async () => {
  const save = jest
    .spyOn(gstApi, "save")
    .mockRejectedValue(new TypeError("Can’t reach the server."));
  mountScreen(<GstReturnScreen />);
  await waitFor(() =>
    expect(screen.getByLabelText("Business name").props.value).toBe(
      "Aster Studio",
    ),
  );
  next();
  await screen.findByText("What did you sell and buy?");
  next();
  await screen.findByText("Do your purchases match GSTR-2B?");
  next();
  expect(await screen.findByText("Can’t reach the server.")).toBeTruthy();
  expect(screen.queryByText("Do these totals look right?")).toBeNull();
  fireEvent.press(await screen.findByText("Continue"));
  await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
  expect(save.mock.calls[1]![1]).toBe(save.mock.calls[0]![1]);
});

it("adds a document, drops one left empty, and asks before losing work", async () => {
  const asks = jest.spyOn(Alert, "alert").mockImplementation(() => {});
  mountScreen(<GstReturnScreen />);
  await screen.findByText("Which month?");
  await waitFor(() =>
    expect(screen.getByLabelText("Business name").props.value).toBe(
      "Aster Studio",
    ),
  );
  next();
  fireEvent.press(await screen.findByText("Add"));
  fireEvent.press(screen.getByText("Type it in"));
  expect(await screen.findByText("What is this?")).toBeTruthy();
  fireEvent.press(screen.getByLabelText("Back"));
  expect(await screen.findByText("Nothing added yet")).toBeTruthy();

  fireEvent.press(screen.getByLabelText("Back"));
  await screen.findByText("Which month?");
  fireEvent.press(screen.getByLabelText("Back"));
  expect(asks.mock.calls.at(-1)![0]).toBe("Save these papers?");
  expect(mockBack).not.toHaveBeenCalled();
});

it("holds at most a hundred documents and advances in a month", async () => {
  jest.mocked(gstApi.draft).mockResolvedValue(
    draftOf({
      ...blankGstDraft(period),
      business_name: "Aster Studio",
      records: Array.from({ length: 100 }, () => blankGstRecord()),
    }),
  );
  mountScreen(<GstReturnScreen />);
  await waitFor(() =>
    expect(screen.getByLabelText("Business name").props.value).toBe(
      "Aster Studio",
    ),
  );
  next();
  expect(
    await screen.findByText("One month holds 100 documents and advances."),
  ).toBeTruthy();
  expect(
    screen.getByRole("button", { name: "Add another" }).props.accessibilityState
      .disabled,
  ).toBe(true);
});

it("shows access failures without creating an empty draft", async () => {
  jest.mocked(gstApi.draft).mockRejectedValue(new Error("Access denied"));
  mountScreen(<GstReturnScreen />);
  await screen.findByText("Access denied");
  expect(screen.queryByText("Continue")).toBeNull();
});

it("names the months back from today", () => {
  expect(recentMonths("2027-01-15", 3)).toEqual([
    "2027-01",
    "2026-12",
    "2026-11",
  ]);
  expect(monthTitle("2026-12")).toBe("December 2026");
});
