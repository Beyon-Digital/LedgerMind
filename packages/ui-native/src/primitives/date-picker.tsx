import React, { useState } from "react";
import {
  Keyboard,
  Platform,
  StyleSheet,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import DateTimePicker from "@react-native-community/datetimepicker";

import { Button } from "../atoms";
import { useTheme } from "../theme";
import { PickerField } from "./picker-field";
import { Sheet } from "./sheet";
import { useControllable } from "./use-controllable";

export interface DatePickerProps {
  /** The date as ISO `YYYY-MM-DD`, or `null` for none, when the caller holds it.
   * Leave it out and the field holds its own, from `defaultValue`. */
  value?: string | null;
  defaultValue?: string | null;
  onValueChange?: (value: string | null) => void;
  /** First and last day that may be chosen, as ISO dates. */
  min?: string;
  max?: string;
  /** How the date is written. Default: the phone's own way. */
  locale?: string;
  /** What the date is for: it names the field and titles the picker. */
  label?: string;
  placeholder?: string;
  disabled?: boolean;
  /** A field that is not required can be emptied. */
  required?: boolean;
  invalid?: boolean;
  style?: StyleProp<ViewStyle>;
}

const ISO = /^(\d{4})-(\d{2})-(\d{2})$/;

/** Local midnight of an ISO day, the way the platform pickers read a `Date`;
 * null when the text is not a real day. */
export function dayFromIso(iso: string | null | undefined): Date | null {
  const match = ISO.exec(iso?.trim() ?? "");
  if (!match) return null;
  const [year, month, day] = [match[1], match[2], match[3]].map(Number) as [
    number,
    number,
    number,
  ];
  const date = new Date(year, month - 1, day);
  return date.getMonth() === month - 1 && date.getDate() === day ? date : null;
}

export function isoFromDay(date: Date): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${String(date.getFullYear()).padStart(4, "0")}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
}

/** The web `DatePicker` on native, over the platform's own picker (a Material
 * dialog on Android, the wheel in a sheet on iOS). Dates go in and come out as
 * ISO days and are never passed through a time zone. There is no typing, so the
 * web's entry errors do not arise; `min` and `max` bound the picker instead. */
export function DatePicker({
  value: valueProp,
  defaultValue = null,
  onValueChange,
  min,
  max,
  locale,
  label,
  placeholder = "Pick a date",
  disabled,
  required = true,
  invalid,
  style,
}: DatePickerProps): React.JSX.Element {
  const { resolved } = useTheme();
  const [value, setValue] = useControllable<string | null>(
    valueProp,
    defaultValue,
    onValueChange,
  );
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<Date>(() => new Date());
  const day = dayFromIso(value);
  // Text that is not a day is shown as it is, never replaced by a guess.
  const text = day
    ? day.toLocaleDateString(locale, {
        day: "numeric",
        month: "short",
        year: "numeric",
      })
    : value || placeholder;
  const bounds = {
    minimumDate: dayFromIso(min) ?? undefined,
    maximumDate: dayFromIso(max) ?? undefined,
  };
  return (
    <>
      <PickerField
        text={text}
        filled={Boolean(value)}
        icon="calendar"
        label={label}
        disabled={disabled}
        invalid={invalid}
        onPress={() => {
          setDraft(day ?? new Date());
          Keyboard.dismiss();
          setOpen(true);
        }}
        style={style}
      />
      {Platform.OS === "android" && open ? (
        <DateTimePicker
          value={draft}
          mode="date"
          {...bounds}
          {...(required ? {} : { neutralButton: { label: "Clear" } })}
          onChange={(event, selected) => {
            setOpen(false);
            if (event.type === "neutralButtonPressed") setValue(null);
            else if (event.type === "set" && selected)
              setValue(isoFromDay(selected));
          }}
        />
      ) : null}
      {Platform.OS === "ios" ? (
        <Sheet
          open={open}
          title={label ?? placeholder}
          onClose={() => setOpen(false)}
          footer={
            <>
              {!required && value ? (
                <Button
                  variant="ghost"
                  onPress={() => {
                    setValue(null);
                    setOpen(false);
                  }}
                >
                  Clear
                </Button>
              ) : null}
              <Button
                style={styles.done}
                onPress={() => {
                  setValue(isoFromDay(draft));
                  setOpen(false);
                }}
              >
                Done
              </Button>
            </>
          }
        >
          <DateTimePicker
            value={draft}
            mode="date"
            display="spinner"
            themeVariant={resolved}
            {...bounds}
            onChange={(_event, selected) => {
              if (selected) setDraft(selected);
            }}
            style={styles.wheel}
          />
        </Sheet>
      ) : null}
    </>
  );
}

const styles = StyleSheet.create({
  wheel: { alignSelf: "center", marginVertical: 8 },
  done: { flex: 1 },
});
