//! A sheet that makes one change: its fields, what went wrong in words, and one
//! button. While a try may have been recorded its fields are locked, so trying
//! again sends the same change with the same key.

import React from "react";
import { View } from "react-native";
import { Button, FormField, Notice, TextField } from "@finops/ui-native";

import { DateField } from "./date-field";
import { Sheet } from "./sheet";

export const REASON_MAX = 255;

/** Today as an ISO day on this phone. */
export function today(now: Date = new Date()): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}

export interface CommandState {
  start: () => void;
  pending: boolean;
  error: string | null;
  unknown: boolean;
  clear: () => void;
}

export function CommandSheet({
  open,
  title,
  detail,
  confirm,
  command,
  ready = true,
  destructive = false,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  /** What the change does, when the title does not say it. */
  detail?: string;
  /** The button's words. */
  confirm: string;
  command: CommandState;
  /** The fields are filled in. */
  ready?: boolean;
  destructive?: boolean;
  onClose: () => void;
  /** The fields. They get `locked` while a try may have been recorded. */
  children?: (locked: boolean) => React.ReactNode;
}): React.JSX.Element {
  const locked = command.pending || command.unknown;
  return (
    <Sheet
      open={open}
      title={title}
      subtitle={detail}
      onClose={() => {
        if (command.pending) return;
        command.clear();
        onClose();
      }}
    >
      <View style={{ gap: 12, paddingBottom: 4 }}>
        {children?.(locked)}
        {command.error ? (
          <Notice tone={command.unknown ? "warning" : "danger"}>
            {command.error}
          </Notice>
        ) : null}
        <Button
          block
          variant={destructive ? "danger" : "primary"}
          loading={command.pending}
          disabled={command.pending || (!ready && !command.unknown)}
          onPress={command.start}
        >
          {command.unknown ? "Try again" : confirm}
        </Button>
      </View>
    </Sheet>
  );
}

/** The two fields most changes to a posted record ask for. */
export function ReasonAndDate({
  reason,
  onReason,
  date,
  onDate,
  locked,
  optionalReason = false,
  maxLength = REASON_MAX,
  placeholder,
}: {
  reason: string;
  onReason: (text: string) => void;
  /** Left out when the change has no date of its own. */
  date?: string;
  onDate?: (iso: string) => void;
  locked: boolean;
  optionalReason?: boolean;
  maxLength?: number;
  placeholder?: string;
}): React.JSX.Element {
  return (
    <>
      <FormField label="Reason">
        <TextField
          accessibilityLabel="Reason"
          multiline
          maxLength={maxLength}
          editable={!locked}
          placeholder={placeholder ?? (optionalReason ? "Optional" : undefined)}
          value={reason}
          onChangeText={onReason}
        />
      </FormField>
      {date !== undefined && onDate ? (
        <FormField label="Accounting date">
          <DateField
            label="Accounting date"
            value={date}
            onChange={onDate}
            disabled={locked}
          />
        </FormField>
      ) : null}
    </>
  );
}
