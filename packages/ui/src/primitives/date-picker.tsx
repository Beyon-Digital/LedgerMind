import { ArrowLeft, ArrowRight, Calendar } from "../icons";
import * as React from "react";

import { cn } from "../lib/utils";
import { Button } from "./button";
import {
  addDays,
  addMonths,
  clampIsoDate,
  datePattern,
  daysInMonth,
  firstDayOfWeek,
  formatDisplayDate,
  fullDateLabel,
  monthCaption,
  monthGrid,
  parseIsoDate,
  parseTypedDate,
  toIsoDate,
  todayIsoDate,
  weekdayNames,
  weekdayOf,
} from "./date-iso";
import { Input } from "./field";
import { Popover, PopoverAnchor, PopoverContent, PopoverTrigger } from "./popover";
import { useControllable } from "./use-controllable";

/** Why typed text was not taken as the date. */
export type DateEntryError = "unparseable" | "before-min" | "after-max";

export interface DatePickerLabels {
  /** Names the calendar button and the calendar it opens. */
  calendar: string;
  previousMonth: string;
  nextMonth: string;
}

const defaultLabels: DatePickerLabels = {
  calendar: "Choose date",
  previousMonth: "Previous month",
  nextMonth: "Next month",
};

export interface DatePickerProps {
  /**
   * The date as ISO `YYYY-MM-DD`, or `null` for none, when the caller holds it.
   * Leave it out and the field holds its own, starting at `defaultValue`.
   */
  value?: string | null;
  defaultValue?: string | null;
  /** The new date as ISO `YYYY-MM-DD`, or `null` when the field is emptied or its text is not a usable date. */
  onValueChange?: (value: string | null) => void;
  /** The earliest and latest dates allowed, ISO `YYYY-MM-DD`, inclusive. */
  min?: string;
  max?: string;
  /** BCP 47 tag for the written order, the names and the week's first day. Default: the browser's. */
  locale?: string;
  /** The first column of the calendar, 0 Sunday to 6 Saturday. Default: the locale's. */
  weekStartsOn?: number;
  /**
   * Told when typed text is refused, with the reason, and told `null` when the
   * field is next emptied or given a usable date. The field marks itself
   * invalid; saying why is the caller's (a `Field` error).
   */
  onEntryError?: (reason: DateEntryError | null) => void;
  id?: string;
  /** Adds a hidden input with this name carrying the ISO value, for a plain form post. */
  name?: string;
  /** Default: the locale's written shape, for example `DD/MM/YYYY`. */
  placeholder?: string;
  disabled?: boolean;
  required?: boolean;
  invalid?: boolean;
  "aria-label"?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
  labels?: Partial<DatePickerLabels>;
  className?: string;
}

/**
 * A date field. Type a date in the locale's order (or ISO), or open the
 * calendar. Dates go in and come out as ISO `YYYY-MM-DD` strings and are never
 * passed through a time zone, so the day chosen is the day stored.
 *
 * Keyboard: Enter takes the typed text; Arrow Down opens the calendar. In the
 * calendar the arrows move by day and week, Home and End go to the ends of the
 * week, Page Up and Page Down change the month (with Shift, the year), Enter or
 * Space chooses and Esc closes. Days outside `min` and `max` cannot be reached.
 */
export const DatePicker = React.forwardRef<HTMLInputElement, DatePickerProps>(function DatePicker(
  {
    value: valueProp,
    defaultValue = null,
    onValueChange,
    min,
    max,
    locale,
    weekStartsOn,
    onEntryError,
    id,
    name,
    placeholder,
    disabled,
    required,
    invalid,
    labels: labelsProp,
    className,
    ...aria
  },
  ref,
) {
  const labels = { ...defaultLabels, ...labelsProp };
  const [value, setValue] = useControllable<string | null>(valueProp, defaultValue, onValueChange);
  const selected = parseIsoDate(value) ? value : null;
  const minIso = parseIsoDate(min) ? (min as string) : null;
  const maxIso = parseIsoDate(max) ? (max as string) : null;

  // What is being typed, or text that was refused; null shows the chosen date.
  const [draft, setDraft] = React.useState<string | null>(null);
  const [entryError, setEntryError] = React.useState<DateEntryError | null>(null);
  const [open, setOpen] = React.useState(false);
  // The day the arrow keys are on; the calendar shows its month.
  const [focusDay, setFocusDay] = React.useState(() => todayIsoDate());

  const onEntryErrorRef = React.useRef(onEntryError);
  onEntryErrorRef.current = onEntryError;
  const reportedError = React.useRef<DateEntryError | null>(null);
  const report = (reason: DateEntryError | null) => {
    setEntryError(reason);
    if (reportedError.current === reason) return;
    reportedError.current = reason;
    onEntryErrorRef.current?.(reason);
  };

  // The last value this field sent out. A different one arriving is the
  // caller's doing (a reset, a preset), so what was typed gives way to it.
  const sent = React.useRef(selected);
  React.useEffect(() => {
    if (selected === sent.current) return;
    sent.current = selected;
    setDraft(null);
    report(null);
    // Runs on the value alone; `report` only touches refs and its own setter.
  }, [selected]);

  const send = (next: string | null) => {
    sent.current = next;
    if (next !== selected) setValue(next);
  };

  const takeText = (text: string) => {
    if (text.trim() === "") {
      send(null);
      setDraft(null);
      report(null);
      return;
    }
    const iso = parseTypedDate(text, locale);
    const reason: DateEntryError | null =
      iso === null
        ? "unparseable"
        : minIso && iso < minIso
          ? "before-min"
          : maxIso && iso > maxIso
            ? "after-max"
            : null;
    if (reason !== null) {
      // The text stays to be corrected, and the old date is dropped: a form
      // must not go on holding a date its field no longer shows.
      send(null);
      setDraft(text);
      report(reason);
      return;
    }
    send(iso);
    setDraft(null);
    report(null);
  };

  /** Open the calendar on `start`'s month (today's when there is no date). */
  const openCalendar = (start: string | null) => {
    setFocusDay(clampIsoDate(start ?? todayIsoDate(), minIso, maxIso));
    setOpen(true);
  };
  const changeOpen = (next: boolean) => {
    if (next) openCalendar(selected);
    else setOpen(false);
  };

  const choose = (iso: string) => {
    send(iso);
    setDraft(null);
    report(null);
    setOpen(false);
  };

  const contentRef = React.useRef<HTMLDivElement>(null);
  const focusDayButton = (iso: string) => {
    contentRef.current?.querySelector<HTMLButtonElement>(`[data-date="${iso}"]`)?.focus();
  };
  // Set when a key moved the day, so focus follows it once the grid has drawn.
  const followFocus = React.useRef(false);
  React.useEffect(() => {
    if (!open || !followFocus.current) return;
    followFocus.current = false;
    focusDayButton(focusDay);
  }, [open, focusDay]);

  const moveTo = (iso: string, follow: boolean) => {
    followFocus.current = follow;
    setFocusDay(clampIsoDate(iso, minIso, maxIso));
  };

  const firstDay =
    weekStartsOn !== undefined && Number.isInteger(weekStartsOn)
      ? ((weekStartsOn % 7) + 7) % 7
      : firstDayOfWeek(locale);
  const view = parseIsoDate(focusDay) ?? parseIsoDate(todayIsoDate())!;
  const monthStart = toIsoDate({ year: view.year, month: view.month, day: 1 });
  const monthEnd = toIsoDate({
    year: view.year,
    month: view.month,
    day: daysInMonth(view.year, view.month),
  });
  const previousOff = minIso !== null && monthStart <= minIso;
  const nextOff = maxIso !== null && monthEnd >= maxIso;
  const today = todayIsoDate();
  const captionId = React.useId();

  const onGridKeyDown = (event: React.KeyboardEvent) => {
    const column = (weekdayOf(focusDay) - firstDay + 7) % 7;
    const target =
      event.key === "ArrowLeft"
        ? addDays(focusDay, -1)
        : event.key === "ArrowRight"
          ? addDays(focusDay, 1)
          : event.key === "ArrowUp"
            ? addDays(focusDay, -7)
            : event.key === "ArrowDown"
              ? addDays(focusDay, 7)
              : event.key === "Home"
                ? addDays(focusDay, -column)
                : event.key === "End"
                  ? addDays(focusDay, 6 - column)
                  : event.key === "PageUp"
                    ? addMonths(focusDay, event.shiftKey ? -12 : -1)
                    : event.key === "PageDown"
                      ? addMonths(focusDay, event.shiftKey ? 12 : 1)
                      : null;
    if (target === null) return;
    event.preventDefault();
    moveTo(target, true);
  };

  return (
    <Popover open={open} onOpenChange={changeOpen}>
      <PopoverAnchor asChild>
        <div data-slot="date-picker" className={cn("relative flex w-full items-center", className)}>
          <Input
            ref={ref}
            id={id}
            autoComplete="off"
            value={draft ?? (selected ? formatDisplayDate(selected, locale) : "")}
            placeholder={placeholder ?? datePattern(locale)}
            disabled={disabled}
            required={required}
            invalid={invalid || entryError !== null}
            className="pr-11"
            onChange={(event) => setDraft(event.target.value)}
            onBlur={() => {
              if (draft !== null) takeText(draft);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && draft !== null) {
                // Not prevented: Enter still submits the form, with the date in place.
                takeText(draft);
              } else if (event.key === "ArrowDown") {
                event.preventDefault();
                if (draft === null) {
                  openCalendar(selected);
                } else {
                  // Take what was typed first, and open on it when it is a date.
                  const typed = parseTypedDate(draft, locale);
                  takeText(draft);
                  openCalendar(typed);
                }
              }
            }}
            {...aria}
          />
          <PopoverTrigger asChild>
            <button
              type="button"
              data-slot="date-picker-trigger"
              aria-label={labels.calendar}
              disabled={disabled}
              className={cn(
                "absolute right-0 top-0 inline-flex size-10 items-center justify-center rounded-control border-0 bg-transparent p-0",
                "text-text-2 hover:text-text disabled:cursor-not-allowed disabled:opacity-50",
              )}
            >
              <Calendar aria-hidden="true" className="size-4 stroke-icon" />
            </button>
          </PopoverTrigger>
        </div>
      </PopoverAnchor>
      {name ? <input type="hidden" name={name} value={selected ?? ""} /> : null}
      <PopoverContent
        ref={contentRef}
        align="start"
        aria-label={labels.calendar}
        className="flex flex-col gap-2 p-3"
        onOpenAutoFocus={(event) => {
          // Land on the day, not on the first button in the popover.
          event.preventDefault();
          focusDayButton(focusDay);
        }}
      >
        <div className="flex items-center justify-between gap-2">
          <Button
            variant="ghost"
            size="icon"
            aria-label={labels.previousMonth}
            aria-disabled={previousOff || undefined}
            className="aria-disabled:opacity-50"
            onClick={() => {
              if (!previousOff) moveTo(addMonths(focusDay, -1), false);
            }}
          >
            <ArrowLeft aria-hidden="true" />
          </Button>
          <div id={captionId} aria-live="polite" className="text-sm font-medium text-text">
            {monthCaption(view.year, view.month, locale)}
          </div>
          <Button
            variant="ghost"
            size="icon"
            aria-label={labels.nextMonth}
            aria-disabled={nextOff || undefined}
            className="aria-disabled:opacity-50"
            onClick={() => {
              if (!nextOff) moveTo(addMonths(focusDay, 1), false);
            }}
          >
            <ArrowRight aria-hidden="true" />
          </Button>
        </div>
        <table
          role="grid"
          aria-labelledby={captionId}
          data-slot="date-picker-grid"
          className="w-full border-collapse"
          onKeyDown={onGridKeyDown}
        >
          <thead>
            <tr>
              {weekdayNames(locale, firstDay).map((weekday) => (
                <th
                  key={weekday.long}
                  scope="col"
                  aria-label={weekday.long}
                  className="h-8 p-0 text-center text-xs font-medium text-text-3"
                >
                  {weekday.short}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {monthGrid(view.year, view.month, firstDay).map((week, row) => (
              <tr key={row}>
                {week.map((iso, column) => {
                  if (iso === null) return <td key={column} role="gridcell" className="p-0" />;
                  const isSelected = iso === selected;
                  const isToday = iso === today;
                  const outside =
                    (minIso !== null && iso < minIso) || (maxIso !== null && iso > maxIso);
                  return (
                    <td
                      key={column}
                      role="gridcell"
                      aria-selected={isSelected}
                      className="p-0 text-center"
                    >
                      <button
                        type="button"
                        data-slot="date-picker-day"
                        data-date={iso}
                        tabIndex={iso === focusDay ? 0 : -1}
                        disabled={outside}
                        aria-label={fullDateLabel(iso, locale)}
                        aria-current={isToday ? "date" : undefined}
                        onClick={() => choose(iso)}
                        className={cn(
                          "inline-flex size-10 items-center justify-center rounded-full border p-0 text-sm tabular-nums",
                          "pointer-coarse:size-11 disabled:cursor-not-allowed disabled:opacity-50",
                          // Chosen is a filled disc, today an outlined one: told
                          // apart by shape and weight, not by colour.
                          isSelected
                            ? "border-accent bg-accent font-semibold text-accent-fg hover:bg-accent-hover"
                            : "bg-transparent text-text hover:bg-surface-2 disabled:hover:bg-transparent",
                          !isSelected &&
                            (isToday ? "border-border-strong font-semibold" : "border-transparent"),
                        )}
                      >
                        {parseIsoDate(iso)!.day}
                      </button>
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </PopoverContent>
    </Popover>
  );
});
