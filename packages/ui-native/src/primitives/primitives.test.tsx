import React, { useState } from "react";
import { Platform, StyleSheet, useWindowDimensions } from "react-native";
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";

import { ThemeProvider } from "../theme";
import {
  Checkbox,
  Combobox,
  DatePicker,
  Pagination,
  PaginationLoadMore,
  Progress,
  RecordTable,
  Switch,
  useRowSelection,
  type RecordColumn,
} from "./index";
import { dayFromIso, isoFromDay } from "./date-picker";

jest.mock("react-native/Libraries/Utilities/useWindowDimensions", () => ({
  __esModule: true,
  default: jest.fn(),
}));
const width = (value: number) =>
  jest
    .mocked(useWindowDimensions)
    .mockReturnValue({ width: value, height: 900, scale: 2, fontScale: 1 });

beforeEach(() => width(390));
afterEach(() => jest.restoreAllMocks());

const mount = (node: React.ReactNode) =>
  render(
    <SafeAreaProvider
      initialMetrics={{
        frame: { x: 0, y: 0, width: 390, height: 844 },
        insets: { top: 0, left: 0, right: 0, bottom: 0 },
      }}
    >
      <ThemeProvider>{node}</ThemeProvider>
    </SafeAreaProvider>,
  );

describe("Checkbox", () => {
  it("is named by its words, says its state and asks for the other one", () => {
    const change = jest.fn();
    mount(<Checkbox checked={false} onCheckedChange={change} label="Paid" />);
    const box = screen.getByRole("checkbox", { name: "Paid", checked: false });
    fireEvent.press(box);
    expect(change).toHaveBeenCalledWith(true);
    // Held by the caller: it does not change by itself.
    expect(screen.getByRole("checkbox", { checked: false })).toBeTruthy();
  });

  it("holds its own state from defaultChecked", () => {
    mount(<Checkbox defaultChecked accessibilityLabel="Row 1" />);
    fireEvent.press(screen.getByRole("checkbox", { checked: true }));
    expect(screen.getByRole("checkbox", { checked: false })).toBeTruthy();
  });

  it("says mixed when some are chosen, and asks for all of them", () => {
    const change = jest.fn();
    mount(<Checkbox checked="indeterminate" onCheckedChange={change} />);
    fireEvent.press(screen.getByRole("checkbox", { checked: "mixed" }));
    expect(change).toHaveBeenCalledWith(true);
  });

  it("does not answer when disabled, and is at least 44 points", () => {
    const change = jest.fn();
    mount(<Checkbox disabled label="Paid" onCheckedChange={change} />);
    const box = screen.getByRole("checkbox", { disabled: true });
    fireEvent.press(box);
    expect(change).not.toHaveBeenCalled();
    expect(StyleSheet.flatten(box.props.style).minHeight).toBe(44);
  });
});

describe("Switch", () => {
  it("is named by its words and toggles", () => {
    const change = jest.fn();
    mount(<Switch checked onCheckedChange={change} label="Reminders" />);
    fireEvent.press(
      screen.getByRole("switch", { name: "Reminders", checked: true }),
    );
    expect(change).toHaveBeenCalledWith(false);
  });

  it("holds its own state, and does not answer when disabled", () => {
    const view = mount(<Switch accessibilityLabel="Own" />);
    fireEvent.press(screen.getByRole("switch", { checked: false }));
    expect(screen.getByRole("switch", { checked: true })).toBeTruthy();
    view.unmount();
    mount(<Switch accessibilityLabel="Off" disabled />);
    fireEvent.press(screen.getByRole("switch"));
    expect(screen.getByRole("switch", { checked: false })).toBeTruthy();
  });
});

describe("Progress", () => {
  const value = () => screen.getByRole("progressbar").props.accessibilityValue;

  it("gives the share done as text", () => {
    mount(<Progress accessibilityLabel="Close" value={3} max={12} />);
    expect(value()).toMatchObject({ now: 25, text: "25%" });
  });

  it("takes the caller's words, and holds odd values to the range", () => {
    const view = mount(
      <Progress accessibilityLabel="a" value={99} max={12} valueText="Done" />,
    );
    expect(value()).toMatchObject({ now: 100, text: "Done" });
    view.unmount();
    mount(<Progress accessibilityLabel="b" value={Number.NaN} max={0} />);
    expect(value()).toMatchObject({ now: 0 });
  });
});

describe("Pagination", () => {
  it("keeps both buttons, and only the one with somewhere to go answers", () => {
    const previous = jest.fn();
    const next = jest.fn();
    mount(
      <Pagination
        hasPrevious={false}
        hasNext
        onPrevious={previous}
        onNext={next}
      >
        1–50
      </Pagination>,
    );
    fireEvent.press(screen.getByRole("button", { name: "Previous" }));
    fireEvent.press(screen.getByRole("button", { name: "Next" }));
    expect(previous).not.toHaveBeenCalled();
    expect(next).toHaveBeenCalledTimes(1);
    expect(screen.getByText("1–50")).toBeTruthy();
  });

  it("answers to neither while a page is on its way", () => {
    const go = jest.fn();
    mount(
      <Pagination hasPrevious hasNext pending onPrevious={go} onNext={go} />,
    );
    fireEvent.press(screen.getByText("Previous"));
    fireEvent.press(screen.getByText("Next"));
    expect(go).not.toHaveBeenCalled();
  });

  it("offers more only when there is more", () => {
    const more = jest.fn();
    const view = mount(<PaginationLoadMore hasMore onLoadMore={more} />);
    fireEvent.press(screen.getByText("Load more"));
    expect(more).toHaveBeenCalledTimes(1);
    view.unmount();
    mount(<PaginationLoadMore hasMore={false} onLoadMore={more} />);
    expect(screen.queryByText("Load more")).toBeNull();
  });
});

describe("Combobox", () => {
  const options = [
    { value: "1", label: "Office rent", detail: "6100" },
    { value: "2", label: "Travel", detail: "6200", keywords: ["taxi"] },
    { value: "3", label: "Old account", disabled: true },
  ];
  const Field = ({ start = null }: { start?: string | null }) => {
    const [value, setValue] = useState<string | null>(start);
    return (
      <Combobox
        label="Account"
        options={options}
        value={value}
        onValueChange={setValue}
        clearable
      />
    );
  };

  it("searches name, code and hidden words, and shows what was chosen", () => {
    mount(<Field />);
    fireEvent.press(screen.getByLabelText("Account: Select"));
    fireEvent.changeText(screen.getByLabelText("Search"), "RENT 61");
    expect(screen.queryByText("Travel")).toBeNull();
    expect(screen.getByText("Office rent")).toBeTruthy();
    fireEvent.changeText(screen.getByLabelText("Search"), "taxi");
    fireEvent.press(screen.getByText("Travel"));
    expect(screen.getByLabelText("Account: Travel")).toBeTruthy();
  });

  it("says when nothing matches, and does not choose a disabled row", () => {
    mount(<Field />);
    fireEvent.press(screen.getByLabelText("Account: Select"));
    fireEvent.press(screen.getByText("Old account"));
    expect(screen.getByLabelText("Account: Select")).toBeTruthy();
    fireEvent.changeText(screen.getByLabelText("Search"), "zzz");
    expect(screen.getByText("No matches")).toBeTruthy();
  });

  it("clears back to nothing", () => {
    mount(<Field start="1" />);
    fireEvent.press(screen.getByLabelText("Account: Office rent"));
    fireEvent.press(screen.getByText("Clear"));
    expect(screen.getByLabelText("Account: Select")).toBeTruthy();
  });
});

describe("DatePicker", () => {
  const wheel = () => screen.getByTestId("date-time-picker").props;

  it("writes the day the phone's way and stores it as an ISO day", () => {
    const change = jest.fn();
    mount(
      <DatePicker
        label="Bill date"
        locale="en-GB"
        value="2026-03-01"
        onValueChange={change}
      />,
    );
    fireEvent.press(screen.getByLabelText("Bill date: 1 Mar 2026"));
    act(() => wheel().onChange({ type: "set" }, new Date(2026, 11, 31)));
    expect(change).not.toHaveBeenCalled();
    fireEvent.press(screen.getByText("Done"));
    expect(change).toHaveBeenCalledWith("2026-12-31");
  });

  it("bounds the picker, and clears only a field that may be empty", () => {
    const change = jest.fn();
    const view = mount(
      <DatePicker
        value="2026-03-01"
        min="2026-01-01"
        max="2026-12-31"
        required={false}
        locale="en-GB"
        onValueChange={change}
      />,
    );
    fireEvent.press(screen.getByLabelText("1 Mar 2026"));
    expect(wheel().minimumDate).toEqual(new Date(2026, 0, 1));
    expect(wheel().maximumDate).toEqual(new Date(2026, 11, 31));
    fireEvent.press(screen.getByText("Clear"));
    expect(change).toHaveBeenCalledWith(null);
    view.unmount();
    mount(<DatePicker value="2026-03-01" locale="en-GB" />);
    fireEvent.press(screen.getByLabelText("1 Mar 2026"));
    expect(screen.queryByText("Clear")).toBeNull();
  });

  it("uses Android's dialog, with its own way to clear", () => {
    jest.replaceProperty(Platform, "OS", "android");
    const change = jest.fn();
    mount(
      <DatePicker
        value="2026-03-01"
        locale="en-GB"
        required={false}
        onValueChange={change}
      />,
    );
    fireEvent.press(screen.getByLabelText("1 Mar 2026"));
    const { onChange } = wheel();
    act(() => onChange({ type: "dismissed" }, undefined));
    expect(change).not.toHaveBeenCalled();
    act(() => onChange({ type: "set" }, new Date(2026, 1, 28)));
    expect(change).toHaveBeenLastCalledWith("2026-02-28");
    act(() => onChange({ type: "neutralButtonPressed" }, undefined));
    expect(change).toHaveBeenLastCalledWith(null);
  });

  it("never turns text that is not a day into another day", () => {
    mount(<DatePicker value="2026-02-30" />);
    expect(screen.getByText("2026-02-30")).toBeTruthy();
    expect(dayFromIso("2026-02-30")).toBeNull();
    expect(dayFromIso("")).toBeNull();
  });

  it("gives back every day it is given", () => {
    for (let day = 0; day < 800; day += 1) {
      const iso = isoFromDay(new Date(2027, 0, 1 + day));
      expect(isoFromDay(dayFromIso(iso)!)).toBe(iso);
    }
  });
});

describe("RecordTable", () => {
  interface Bill {
    id: string;
    vendor: string;
    due: string;
    total: string;
  }
  const bills: Bill[] = [
    { id: "a", vendor: "Acme", due: "Due 3 Jan", total: "₹1,20,000.50" },
    { id: "b", vendor: "Zed", due: "Due 9 Jan", total: "₹40.00" },
  ];
  const sort = jest.fn();
  const columns: RecordColumn<Bill>[] = [
    { id: "vendor", label: "Vendor", cell: (b) => b.vendor },
    { id: "due", label: "Due", cell: (b) => b.due },
    {
      id: "total",
      label: "Total",
      cell: (b) => b.total,
      numeric: true,
      sort: "descending",
      onSort: sort,
    },
  ];
  const Table = ({ onPressRow }: { onPressRow?: (b: Bill) => void }) => {
    const selection = useRowSelection(bills.map((b) => b.id));
    return (
      <RecordTable
        accessibilityLabel="Bills"
        columns={columns}
        rows={bills}
        rowId={(b) => b.id}
        onPressRow={onPressRow}
        selection={selection}
      />
    );
  };

  it("stacks each record on a phone, its figure whole and beside its name", () => {
    mount(<Table />);
    expect(screen.queryByText("Vendor")).toBeNull();
    const figure = screen.getByText("₹1,20,000.50");
    expect(StyleSheet.flatten(figure.props.style)).toMatchObject({
      fontVariant: ["tabular-nums"],
      textAlign: "right",
    });
    expect(figure.props.numberOfLines).toBeUndefined();
  });

  it("is a table with headings where there is room", () => {
    width(834);
    mount(<Table />);
    expect(screen.getByRole("header", { name: "Vendor" })).toBeTruthy();
    fireEvent.press(
      screen.getByRole("button", { name: "Total, sorted descending" }),
    );
    expect(sort).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("sort-descending")).toBeTruthy();
  });

  it("reads a row as one sentence and opens it", () => {
    const open = jest.fn();
    mount(<Table onPressRow={open} />);
    fireEvent.press(
      screen.getByRole("button", {
        name: "Acme, Due Due 3 Jan, Total ₹1,20,000.50",
      }),
    );
    expect(open).toHaveBeenCalledWith(bills[0]);
  });

  it("chooses rows, with the head box saying some or all", () => {
    mount(<Table />);
    fireEvent.press(screen.getByRole("checkbox", { name: "Select Acme" }));
    const head = () =>
      screen.getByRole("checkbox", { name: "Select all rows" }).props
        .accessibilityState.checked;
    expect(head()).toBe("mixed");
    fireEvent.press(screen.getByRole("checkbox", { name: "Select all rows" }));
    expect(head()).toBe(true);
    fireEvent.press(screen.getByRole("checkbox", { name: "Select all rows" }));
    expect(head()).toBe(false);
  });

  it("gives no room in columns to a part that no row has", () => {
    const part = (due: string | null) => ({ id: String(due), due });
    const columns = [
      { id: "id", label: "Record", cell: (row: { id: string }) => row.id },
      {
        id: "due",
        label: "Still due",
        numeric: true,
        cell: (row: { due: string | null }) => row.due,
      },
    ];
    const table = (rows: ReturnType<typeof part>[]) => (
      <ThemeProvider>
        <RecordTable
          accessibilityLabel="Records"
          layout="columns"
          columns={columns}
          rows={rows}
          rowId={(row) => row.id}
        />
      </ThemeProvider>
    );
    const view = render(table([part(null)]));
    expect(screen.queryByText("Still due") === null).toBe(true);
    view.rerender(table([part(null), part("5.00")]));
    expect(screen.getByText("Still due")).toBeTruthy();
  });
});
