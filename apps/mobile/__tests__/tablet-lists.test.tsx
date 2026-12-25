//! The main lists at two widths: the platform's list on a phone, a table with
//! headings where there is room. The same records, words and amounts.

import React from "react";
import { Text, useWindowDimensions } from "react-native";
import { fireEvent, screen } from "@testing-library/react-native";
import type { RecordColumn } from "@finops/ui-native";

import { RecordRows } from "../src/components/record-rows";
import { ScreenShell } from "../src/components/shell";
import { mountScreen, stopQueries } from "../test-support/mount";

jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => true }),
  Stack: { Screen: () => null },
}));
jest.mock("react-native/Libraries/Utilities/useWindowDimensions", () => ({
  __esModule: true,
  default: jest.fn(),
}));
const width = (value: number) =>
  jest
    .mocked(useWindowDimensions)
    .mockReturnValue({ width: value, height: 1100, scale: 2, fontScale: 1 });
afterEach(stopQueries);

interface Order {
  id: string;
  vendor: string;
  total: string;
}
const orders: Order[] = [
  { id: "1", vendor: "Acme", total: "₹1,200.00" },
  { id: "2", vendor: "Zed", total: "₹40.00" },
];
const columns: RecordColumn<Order>[] = [
  { id: "vendor", label: "Vendor", cell: (order) => order.vendor },
  { id: "total", label: "Amount", numeric: true, cell: (order) => order.total },
];
const more = {
  hasNextPage: true,
  isFetchingNextPage: false,
  isError: false,
  fetchNextPage: jest.fn(),
};

const list = (opened = jest.fn()) => {
  mountScreen(
    <RecordRows
      label="Orders"
      rows={orders}
      rowId={(order) => order.id}
      columns={columns}
      row={(order) => ({ title: order.vendor, amount: order.total })}
      onPressRow={(order) => () => opened(order.id)}
      more={more}
      onRefresh={async () => undefined}
    />,
  );
  return opened;
};

describe.each([
  ["phone", 390, false],
  ["tablet", 834, true],
] as const)("a list of records on a %s", (_name, points, headings) => {
  beforeEach(() => width(points));

  it("shows every record, opens one and fetches more", () => {
    const opened = list();
    expect(screen.queryByText("Vendor") !== null).toBe(headings);
    expect(screen.getByText("₹1,200.00")).toBeTruthy();
    fireEvent.press(screen.getByText("Zed"));
    expect(opened).toHaveBeenCalledWith("2");
    fireEvent.press(screen.getByText("Show more"));
    expect(more.fetchNextPage).toHaveBeenCalled();
  });
});

describe("a page on a tablet", () => {
  const measure = (props: { measure?: "page" | "list" }) => {
    const view = mountScreen(
      <ScreenShell route="/assets" title="Assets" {...props}>
        <Text>Body</Text>
      </ScreenShell>,
    );
    const tree = JSON.stringify(view.toJSON());
    view.unmount();
    return /"maxWidth":(\d+)/.exec(tree)?.[1];
  };

  it("keeps a record at a reading width and gives a list more room", () => {
    width(1194);
    expect(measure({})).toBe("760");
    expect(measure({ measure: "list" })).toBe("1100");
  });

  it("fills a phone", () => {
    width(390);
    expect(measure({})).toBeUndefined();
  });
});
