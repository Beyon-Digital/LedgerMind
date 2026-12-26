import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DatePicker, type DatePickerProps } from "./date-picker";
import { Field } from "./field";

/** "Today" is Friday 25 December 2026 at local noon in every test. */
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(2026, 11, 25, 12, 0, 0));
});
afterEach(() => {
  vi.useRealTimers();
});

function field(): HTMLInputElement {
  return screen.getByRole("textbox", { name: "Invoice date" });
}

function calendarButton(): HTMLElement {
  return screen.getByRole("button", { name: "Choose date" });
}

/**
 * The day button named `text` after its weekday, e.g. "5 December 2026" (which
 * is not "15 December 2026"). A pattern starting with `^` is used as it is.
 */
function day(text: string): HTMLElement {
  const name = new RegExp(text.startsWith("^") ? text : `\\D${text}$`);
  return within(screen.getByRole("grid")).getByRole("button", { name });
}

function Held({
  initial = null,
  onValueChange,
  ...props
}: Omit<DatePickerProps, "value"> & { initial?: string | null }) {
  const [value, setValue] = useState<string | null>(initial);
  return (
    <>
      <DatePicker
        aria-label="Invoice date"
        locale="en-IN"
        {...props}
        value={value}
        onValueChange={(next) => {
          setValue(next);
          onValueChange?.(next);
        }}
      />
      <output>{value ?? "none"}</output>
      <button type="button" onClick={() => setValue("2027-03-31")}>
        Year end
      </button>
      <button type="button" onClick={() => setValue(null)}>
        Reset
      </button>
    </>
  );
}

describe("DatePicker: typed entry", () => {
  it("takes an ISO value in and shows it in the locale's order", () => {
    const { rerender } = render(
      <DatePicker aria-label="Invoice date" locale="en-IN" value="2026-03-05" />,
    );
    expect(field()).toHaveValue("05/03/2026");
    rerender(<DatePicker aria-label="Invoice date" locale="en-US" value="2026-03-05" />);
    expect(field()).toHaveValue("03/05/2026");
    rerender(<DatePicker aria-label="Invoice date" locale="de-DE" value="2026-03-05" />);
    expect(field()).toHaveValue("05.03.2026");
    rerender(<DatePicker aria-label="Invoice date" locale="de-DE" value={null} />);
    expect(field()).toHaveValue("");
    expect(field()).toHaveAttribute("placeholder", "DD.MM.YYYY");
  });

  it("gives ISO out when a typed date is entered, and tidies the text", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held onValueChange={onValueChange} />);
    await user.click(field());
    await user.keyboard("5/3/26");
    // Nothing is sent while the date is half typed.
    expect(onValueChange).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(onValueChange).toHaveBeenCalledTimes(1);
    expect(onValueChange).toHaveBeenCalledWith("2026-03-05");
    expect(field()).toHaveValue("05/03/2026");
    expect(field()).not.toHaveAttribute("aria-invalid");
    expect(screen.getByRole("status")).toHaveTextContent("2026-03-05");
  });

  it("takes the typed date when focus leaves the field", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held onValueChange={onValueChange} />);
    await user.type(field(), "2026-12-31");
    await user.tab();
    expect(onValueChange).toHaveBeenCalledWith("2026-12-31");
    expect(field()).toHaveValue("31/12/2026");
  });

  it("reads the locale's own order: the same keys are a different day in the United States", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held locale="en-US" onValueChange={onValueChange} />);
    await user.type(field(), "5/3/2026{Enter}");
    expect(onValueChange).toHaveBeenCalledWith("2026-05-03");
    expect(field()).toHaveValue("05/03/2026");
  });

  it("does not report a date that was retyped unchanged", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held initial="2026-03-05" onValueChange={onValueChange} />);
    await user.clear(field());
    await user.type(field(), "5.3.2026{Enter}");
    expect(onValueChange).not.toHaveBeenCalled();
    expect(field()).toHaveValue("05/03/2026");
  });

  it("gives null out when the field is emptied", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held initial="2026-03-05" onValueChange={onValueChange} />);
    await user.clear(field());
    await user.tab();
    expect(onValueChange).toHaveBeenCalledWith(null);
    expect(field()).toHaveValue("");
    expect(field()).not.toHaveAttribute("aria-invalid");
  });

  it("submits the form with the typed date already in place on Enter", async () => {
    const user = userEvent.setup();
    const seen: (FormDataEntryValue | null)[] = [];
    render(
      <form
        onSubmit={(event) => {
          event.preventDefault();
          seen.push(new FormData(event.currentTarget).get("issued_on"));
        }}
      >
        <DatePicker aria-label="Invoice date" locale="en-IN" name="issued_on" />
        <button type="submit">Save</button>
      </form>,
    );
    await user.type(field(), "25/12/2026{Enter}");
    expect(seen).toEqual(["2026-12-25"]);
  });
});

describe("DatePicker: invalid entry", () => {
  it("marks text that is not a date, keeps it to be corrected, and drops the old date", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    const onEntryError = vi.fn();
    render(<Held initial="2026-03-05" onValueChange={onValueChange} onEntryError={onEntryError} />);
    await user.clear(field());
    await user.type(field(), "31/02/2026");
    await user.tab();
    expect(field()).toHaveAttribute("aria-invalid", "true");
    expect(field()).toHaveValue("31/02/2026");
    expect(onValueChange).toHaveBeenCalledWith(null);
    expect(onEntryError).toHaveBeenLastCalledWith("unparseable");
    expect(screen.getByRole("status")).toHaveTextContent("none");

    // Correcting it clears the mark and sends the date.
    await user.clear(field());
    await user.type(field(), "28/02/2026{Enter}");
    expect(field()).not.toHaveAttribute("aria-invalid");
    expect(field()).toHaveValue("28/02/2026");
    expect(onValueChange).toHaveBeenLastCalledWith("2026-02-28");
    expect(onEntryError).toHaveBeenLastCalledWith(null);
    expect(onEntryError).toHaveBeenCalledTimes(2);
  });

  it.each(["tomorrow", "25 Dec 2026", "25/12", "99/99/9999"])("refuses %s", async (text) => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    const onEntryError = vi.fn();
    render(<Held onValueChange={onValueChange} onEntryError={onEntryError} />);
    await user.type(field(), `${text}{Enter}`);
    expect(field()).toHaveAttribute("aria-invalid", "true");
    expect(field()).toHaveValue(text);
    expect(onEntryError).toHaveBeenCalledWith("unparseable");
    // There was no date before, so there is no change to report.
    expect(onValueChange).not.toHaveBeenCalled();
  });

  it("lets the caller's new value replace refused text", async () => {
    const user = userEvent.setup();
    const onEntryError = vi.fn();
    render(<Held onEntryError={onEntryError} />);
    await user.type(field(), "nonsense{Enter}");
    expect(field()).toHaveAttribute("aria-invalid", "true");
    await user.click(screen.getByRole("button", { name: "Year end" }));
    expect(field()).toHaveValue("31/03/2027");
    expect(field()).not.toHaveAttribute("aria-invalid");
    expect(onEntryError).toHaveBeenLastCalledWith(null);
  });

  it("shows the caller's own invalid mark and wires a Field's label and error", () => {
    render(
      <Field label="Invoice date" error="Enter the invoice date">
        {(control) => <DatePicker {...control} locale="en-IN" />}
      </Field>,
    );
    expect(field()).toHaveAttribute("aria-invalid", "true");
    expect(field()).toHaveAccessibleDescription("Enter the invoice date");
  });
});

describe("DatePicker: min and max", () => {
  const year = { min: "2026-04-01", max: "2027-03-31" };

  it("refuses a typed date outside the range and says which side", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    const onEntryError = vi.fn();
    render(<Held {...year} onValueChange={onValueChange} onEntryError={onEntryError} />);
    await user.type(field(), "31/03/2026{Enter}");
    expect(field()).toHaveAttribute("aria-invalid", "true");
    expect(onEntryError).toHaveBeenLastCalledWith("before-min");
    await user.clear(field());
    await user.type(field(), "01/04/2027{Enter}");
    expect(onEntryError).toHaveBeenLastCalledWith("after-max");
    expect(onValueChange).not.toHaveBeenCalled();
    // The ends of the range are inside it.
    await user.clear(field());
    await user.type(field(), "01/04/2026{Enter}");
    expect(onValueChange).toHaveBeenLastCalledWith("2026-04-01");
    await user.clear(field());
    await user.type(field(), "31/03/2027{Enter}");
    expect(onValueChange).toHaveBeenLastCalledWith("2027-03-31");
    expect(field()).not.toHaveAttribute("aria-invalid");
  });

  it("disables days outside the range and stops the month buttons at its ends", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(
      <Held initial="2026-04-10" min="2026-04-08" max="2026-05-20" onValueChange={onValueChange} />,
    );
    await user.click(calendarButton());
    expect(await screen.findByText("April 2026")).toBeInTheDocument();
    expect(day("7 April 2026")).toBeDisabled();
    expect(day("8 April 2026")).toBeEnabled();
    const previous = screen.getByRole("button", { name: "Previous month" });
    const next = screen.getByRole("button", { name: "Next month" });
    expect(previous).toHaveAttribute("aria-disabled", "true");
    expect(next).not.toHaveAttribute("aria-disabled");
    await user.click(previous);
    expect(screen.getByText("April 2026")).toBeInTheDocument();

    await user.click(day("7 April 2026"));
    expect(onValueChange).not.toHaveBeenCalled();

    await user.click(next);
    expect(screen.getByText("May 2026")).toBeInTheDocument();
    expect(next).toHaveAttribute("aria-disabled", "true");
    expect(next).toHaveFocus();
    expect(day("20 May 2026")).toBeEnabled();
    expect(day("21 May 2026")).toBeDisabled();
    await user.click(next);
    expect(screen.getByText("May 2026")).toBeInTheDocument();
  });

  it("cannot be walked out of the range with the keyboard", async () => {
    const user = userEvent.setup();
    render(<Held initial="2026-04-09" min="2026-04-08" max="2026-04-12" />);
    await user.click(calendarButton());
    await waitFor(() => expect(day("9 April 2026")).toHaveFocus());
    await user.keyboard("{ArrowLeft}{ArrowLeft}{ArrowLeft}");
    expect(day("8 April 2026")).toHaveFocus();
    await user.keyboard("{PageDown}");
    expect(day("12 April 2026")).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(day("12 April 2026")).toHaveFocus();
    expect(screen.getByText("April 2026")).toBeInTheDocument();
  });

  it("opens on the nearest allowed day when today is outside the range", async () => {
    const user = userEvent.setup();
    render(<Held min="2027-04-01" />);
    await user.click(calendarButton());
    expect(await screen.findByText("April 2027")).toBeInTheDocument();
    await waitFor(() => expect(day("1 April 2027")).toHaveFocus());
  });
});

describe("DatePicker: calendar", () => {
  it("opens as a named dialog on the chosen day and closes on Escape back to its button", async () => {
    const user = userEvent.setup();
    render(<Held initial="2026-11-18" />);
    const button = calendarButton();
    expect(button).toHaveAttribute("aria-haspopup", "dialog");
    expect(button).toHaveAttribute("aria-expanded", "false");
    await user.click(button);
    expect(await screen.findByRole("dialog", { name: "Choose date" })).toBeInTheDocument();
    expect(button).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("grid", { name: "November 2026" })).toBeInTheDocument();
    const chosen = day("18 November 2026");
    await waitFor(() => expect(chosen).toHaveFocus());
    expect(chosen.closest("td")).toHaveAttribute("aria-selected", "true");
    expect(day("17 November 2026").closest("td")).toHaveAttribute("aria-selected", "false");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(button).toHaveFocus();
    expect(screen.getByRole("status")).toHaveTextContent("2026-11-18");
  });

  it("opens on today when there is no date, and marks today", async () => {
    const user = userEvent.setup();
    render(<Held />);
    await user.click(calendarButton());
    expect(await screen.findByText("December 2026")).toBeInTheDocument();
    const today = day("25 December 2026");
    await waitFor(() => expect(today).toHaveFocus());
    expect(today).toHaveAttribute("aria-current", "date");
    expect(today.closest("td")).toHaveAttribute("aria-selected", "false");
    expect(day("24 December 2026")).not.toHaveAttribute("aria-current");
  });

  it("names every day in full, and heads the columns from the locale's first day", async () => {
    const user = userEvent.setup();
    render(<Held locale="en-GB" />);
    await user.click(calendarButton());
    const grid = await screen.findByRole("grid");
    expect(
      within(grid)
        .getAllByRole("columnheader")
        .map((heading) => heading.getAttribute("aria-label")),
    ).toEqual(["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]);
    expect(within(grid).getAllByRole("button")).toHaveLength(31);
    expect(day("^Friday,? 25 December 2026$")).toHaveTextContent("25");
    // 1 December 2026 is a Tuesday: the second column of the first week.
    const firstWeek = within(grid).getAllByRole("row")[1]!;
    expect(within(firstWeek).getAllByRole("gridcell")[1]).toHaveTextContent("1");
  });

  it("starts the week on the day asked for", async () => {
    const user = userEvent.setup();
    render(<Held locale="en-GB" weekStartsOn={0} />);
    await user.click(calendarButton());
    const grid = await screen.findByRole("grid");
    expect(within(grid).getAllByRole("columnheader")[0]).toHaveAttribute("aria-label", "Sunday");
  });

  it("chooses a day by click, gives ISO out, closes and shows it", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held onValueChange={onValueChange} />);
    await user.click(calendarButton());
    await user.click(await waitFor(() => day("9 December 2026")));
    expect(onValueChange).toHaveBeenCalledWith("2026-12-09");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(field()).toHaveValue("09/12/2026");
    expect(calendarButton()).toHaveFocus();
  });

  it("is worked from the keyboard: Arrow Down opens it, the arrows move, Enter chooses", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held initial="2026-12-16" onValueChange={onValueChange} />);
    await user.tab();
    expect(field()).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    await waitFor(() => expect(day("16 December 2026")).toHaveFocus());
    await user.keyboard("{ArrowRight}");
    expect(day("17 December 2026")).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(day("24 December 2026")).toHaveFocus();
    await user.keyboard("{ArrowLeft}{ArrowUp}");
    expect(day("16 December 2026")).toHaveFocus();
    // 16 December 2026 is a Wednesday; en-IN weeks run Sunday to Saturday.
    await user.keyboard("{Home}");
    expect(day("13 December 2026")).toHaveFocus();
    await user.keyboard("{End}");
    expect(day("19 December 2026")).toHaveFocus();
    // Only the day the arrows are on is in the Tab order.
    expect(day("19 December 2026")).toHaveAttribute("tabindex", "0");
    expect(day("18 December 2026")).toHaveAttribute("tabindex", "-1");
    await user.keyboard("{Enter}");
    expect(onValueChange).toHaveBeenCalledWith("2026-12-19");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(field()).toHaveValue("19/12/2026");
  });

  it("chooses with Space as well", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held initial="2026-12-16" onValueChange={onValueChange} />);
    await user.click(calendarButton());
    await waitFor(() => expect(day("16 December 2026")).toHaveFocus());
    await user.keyboard("{ArrowLeft} ");
    expect(onValueChange).toHaveBeenCalledWith("2026-12-15");
  });

  it("opens on the date just typed, taking it first", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held onValueChange={onValueChange} />);
    // The text is set directly, not typed key by key. When a typed-in input
    // loses focus, user-event dispatches a `change` through the testing
    // library's `act` wrapper; here focus leaves inside React's own flush, as
    // the calendar takes it, and React reports that nested call as an
    // un-awaited `act`. That is the harness, not a path a person can take.
    await user.click(field());
    fireEvent.change(field(), { target: { value: "15/01/2027" } });
    await user.keyboard("{ArrowDown}");
    expect(onValueChange).toHaveBeenCalledWith("2027-01-15");
    expect(await screen.findByText("January 2027")).toBeInTheDocument();
    await waitFor(() => expect(day("15 January 2027")).toHaveFocus());
  });
});

describe("DatePicker: month navigation", () => {
  it("moves a month at a time with the buttons, across the year's end, and announces it", async () => {
    const user = userEvent.setup();
    render(<Held initial="2026-12-31" />);
    await user.click(calendarButton());
    const caption = await screen.findByText("December 2026");
    expect(caption).toHaveAttribute("aria-live", "polite");
    await user.click(screen.getByRole("button", { name: "Next month" }));
    expect(caption).toHaveTextContent("January 2027");
    expect(screen.getByRole("grid", { name: "January 2027" })).toBeInTheDocument();
    // Focus stays on the button so it can be pressed again.
    expect(screen.getByRole("button", { name: "Next month" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(caption).toHaveTextContent("February 2027");
    // 31 December has no 31 February: the day held for the arrows is the month's last.
    expect(day("28 February 2027")).toHaveAttribute("tabindex", "0");
    expect(within(screen.getByRole("grid")).getAllByRole("button")).toHaveLength(28);
    await user.click(screen.getByRole("button", { name: "Previous month" }));
    await user.click(screen.getByRole("button", { name: "Previous month" }));
    await user.click(screen.getByRole("button", { name: "Previous month" }));
    expect(caption).toHaveTextContent("November 2026");
    // Looking at other months chooses nothing.
    expect(screen.getByRole("status")).toHaveTextContent("2026-12-31");
  });

  it("moves by month with Page Up and Page Down, by year with Shift, and by week across months", async () => {
    const user = userEvent.setup();
    render(<Held initial="2024-02-29" />);
    await user.click(calendarButton());
    await waitFor(() => expect(day("29 February 2024")).toHaveFocus());
    await user.keyboard("{PageDown}");
    expect(day("29 March 2024")).toHaveFocus();
    expect(screen.getByText("March 2024")).toBeInTheDocument();
    await user.keyboard("{PageUp}{PageUp}");
    expect(day("29 January 2024")).toHaveFocus();
    await user.keyboard("{PageDown}{Shift>}{PageDown}{/Shift}");
    // 29 February 2024 a year on is 28 February 2025.
    expect(day("28 February 2025")).toHaveFocus();
    await user.keyboard("{Shift>}{PageUp}{/Shift}");
    expect(day("28 February 2024")).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(day("6 March 2024")).toHaveFocus();
    expect(screen.getByText("March 2024")).toBeInTheDocument();
    await user.keyboard("{ArrowUp}{ArrowUp}");
    expect(day("21 February 2024")).toHaveFocus();
  });
});

describe("DatePicker: controlled, uncontrolled, disabled", () => {
  it("holds its own date from defaultValue", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(
      <DatePicker
        aria-label="Invoice date"
        locale="en-IN"
        defaultValue="2026-03-05"
        onValueChange={onValueChange}
      />,
    );
    expect(field()).toHaveValue("05/03/2026");
    await user.click(calendarButton());
    await user.click(await waitFor(() => day("12 March 2026")));
    expect(onValueChange).toHaveBeenCalledWith("2026-03-12");
    expect(field()).toHaveValue("12/03/2026");
  });

  it("shows only what the caller holds when controlled", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    const { rerender } = render(
      <DatePicker
        aria-label="Invoice date"
        locale="en-IN"
        value="2026-03-05"
        onValueChange={onValueChange}
      />,
    );
    await user.clear(field());
    await user.type(field(), "12/03/2026{Enter}");
    expect(onValueChange).toHaveBeenCalledWith("2026-03-12");
    // The caller did not take it, so the field shows the caller's date.
    expect(field()).toHaveValue("05/03/2026");
    rerender(
      <DatePicker
        aria-label="Invoice date"
        locale="en-IN"
        value="2026-03-12"
        onValueChange={onValueChange}
      />,
    );
    expect(field()).toHaveValue("12/03/2026");
  });

  it("follows the caller's value, including back to nothing", async () => {
    const user = userEvent.setup();
    render(<Held initial="2026-03-05" />);
    await user.click(screen.getByRole("button", { name: "Year end" }));
    expect(field()).toHaveValue("31/03/2027");
    await user.click(screen.getByRole("button", { name: "Reset" }));
    expect(field()).toHaveValue("");
  });

  it("shows nothing for a value that is not an ISO date", () => {
    render(<DatePicker aria-label="Invoice date" locale="en-IN" value="05/03/2026" />);
    expect(field()).toHaveValue("");
  });

  it("carries the ISO value in a hidden input when given a name", async () => {
    const user = userEvent.setup();
    const { container } = render(
      <DatePicker aria-label="Invoice date" locale="en-IN" name="issued_on" defaultValue={null} />,
    );
    const hidden = container.querySelector<HTMLInputElement>('input[name="issued_on"]')!;
    expect(hidden).toHaveAttribute("type", "hidden");
    expect(hidden).toHaveValue("");
    await user.type(field(), "25/12/2026{Enter}");
    expect(hidden).toHaveValue("2026-12-25");
  });

  it("cannot be typed in or opened when disabled", async () => {
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(
      <DatePicker
        aria-label="Invoice date"
        locale="en-IN"
        disabled
        defaultValue="2026-03-05"
        onValueChange={onValueChange}
      />,
    );
    expect(field()).toBeDisabled();
    expect(calendarButton()).toBeDisabled();
    await user.type(field(), "1");
    await user.click(calendarButton());
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(field()).toHaveValue("05/03/2026");
    expect(onValueChange).not.toHaveBeenCalled();
  });

  it("carries the slots the focus ring is keyed on and takes its own button names", async () => {
    const user = userEvent.setup();
    render(
      <DatePicker
        aria-label="Invoice date"
        locale="en-IN"
        required
        labels={{ calendar: "Open calendar", previousMonth: "Earlier", nextMonth: "Later" }}
      />,
    );
    expect(field()).toHaveAttribute("data-slot", "input");
    expect(field()).toBeRequired();
    const button = screen.getByRole("button", { name: "Open calendar" });
    expect(button).toHaveAttribute("data-slot", "date-picker-trigger");
    expect(button.className).toContain("size-10");
    await user.click(button);
    expect(await screen.findByRole("dialog", { name: "Open calendar" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Later" })).toBeInTheDocument();
    const today = day("25 December 2026");
    expect(today).toHaveAttribute("data-slot", "date-picker-day");
    expect(today.className).toContain("size-10");
    expect(today.className).toContain("tabular-nums");
  });
});

describe("DatePicker: no time zone shift", () => {
  const original = process.env.TZ;
  afterEach(() => {
    if (original === undefined) delete process.env.TZ;
    else process.env.TZ = original;
  });

  // The far ends of the map, where a date run through local midnight or UTC
  // midnight lands on the day before or after.
  const zones: [string, number][] = [
    ["Pacific/Kiritimati", -840],
    ["Pacific/Pago_Pago", 660],
    ["America/Los_Angeles", 480],
    ["Asia/Kolkata", -330],
  ];

  it.each(zones)("keeps the day typed, shown and picked the same in %s", async (zone, offset) => {
    process.env.TZ = zone;
    expect(new Date(Date.UTC(2026, 0, 1)).getTimezoneOffset()).toBe(offset);
    vi.setSystemTime(new Date(2026, 11, 25, 12, 0, 0));
    const user = userEvent.setup();
    const onValueChange = vi.fn();
    render(<Held initial="2026-01-01" onValueChange={onValueChange} />);

    // ISO in: shown as the same day.
    expect(field()).toHaveValue("01/01/2026");

    // Picked: the day's name, the ISO out and the text shown all agree.
    await user.click(calendarButton());
    expect(await screen.findByText("January 2026")).toBeInTheDocument();
    const first = day("^Thursday,? 1 January 2026$");
    expect(first.closest("td")).toHaveAttribute("aria-selected", "true");
    expect(first).toHaveAttribute("data-date", "2026-01-01");
    await user.click(day("^Saturday,? 31 January 2026$"));
    expect(onValueChange).toHaveBeenLastCalledWith("2026-01-31");
    expect(field()).toHaveValue("31/01/2026");

    // Typed: the last day of a year, and a day on a daylight-saving change.
    await user.clear(field());
    await user.type(field(), "31/12/2026{Enter}");
    expect(onValueChange).toHaveBeenLastCalledWith("2026-12-31");
    await user.clear(field());
    await user.type(field(), "08/03/2026{Enter}");
    expect(onValueChange).toHaveBeenLastCalledWith("2026-03-08");
    expect(field()).toHaveValue("08/03/2026");
    expect(screen.getByRole("status")).toHaveTextContent("2026-03-08");
  });

  it("takes today from the viewer's calendar, not UTC's", async () => {
    // 20:00 on 31 December in Los Angeles is 04:00 on 1 January in UTC.
    process.env.TZ = "America/Los_Angeles";
    vi.setSystemTime(new Date(Date.UTC(2027, 0, 1, 4, 0, 0)));
    const user = userEvent.setup();
    render(<Held />);
    await user.click(calendarButton());
    expect(await screen.findByText("December 2026")).toBeInTheDocument();
    expect(day("31 December 2026")).toHaveAttribute("aria-current", "date");
  });
});
