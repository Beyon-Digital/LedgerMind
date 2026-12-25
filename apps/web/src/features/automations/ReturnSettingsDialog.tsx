//! How GST returns are prepared by themselves: the most in one day, and the days
//! before a due date to be reminded on.

import { useState } from "react";
import { Button, Dialog, DialogClose, DialogContent, Field, Input } from "@finops/ui/primitives";

import type { AutomationRead } from "../../lib/finance";
import {
  dailyCap,
  GST_RETURNS,
  MAX_REMINDER_DAY,
  MAX_REMINDERS,
  MAX_RETURNS_A_DAY,
  reminderDays,
  type ReturnSettings,
} from "../../lib/triggers";

/** The days in "7, 3, 1", most first, or null when they are not days to remind
 * on. Nothing typed means no reminders. */
export function parseDays(text: string): number[] | null {
  const parts = text.split(/[\s,]+/).filter(Boolean);
  if (parts.some((part) => !/^\d{1,2}$/.test(part))) return null;
  const days = [...new Set(parts.map(Number))].sort((a, b) => b - a);
  const fits = days.every((day) => day >= 1 && day <= MAX_REMINDER_DAY);
  return fits && days.length <= MAX_REMINDERS ? days : null;
}

export function ReturnSettingsDialog({
  row,
  pending,
  onSave,
  onClose,
  onCloseFocus,
}: {
  row: AutomationRead | undefined;
  pending: boolean;
  onSave: (settings: ReturnSettings) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const [cap, setCap] = useState(String(dailyCap(row, GST_RETURNS)));
  const [days, setDays] = useState(reminderDays(row, GST_RETURNS).join(", "));
  const [tried, setTried] = useState(false);
  const most = /^\d{1,2}$/.test(cap.trim()) ? Number(cap) : 0;
  const capError =
    most >= 1 && most <= MAX_RETURNS_A_DAY ? null : `Enter 1 to ${MAX_RETURNS_A_DAY}.`;
  const reminders = parseDays(days);
  const daysError = reminders
    ? null
    : `Enter up to ${MAX_REMINDERS} days, each from 1 to ${MAX_REMINDER_DAY}.`;
  const on = row?.state === "ACTIVE";
  return (
    <Dialog open onOpenChange={(open) => !open && !pending && onClose()}>
      <DialogContent
        title="GST returns"
        description="Each return is prepared again when its books change, under your approval rules. A person still files it."
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={pending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={pending} type="submit" form="gst-return-settings">
              {on ? "Save" : "Turn on"}
            </Button>
          </>
        }
      >
        <form
          id="gst-return-settings"
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            setTried(true);
            if (!capError && reminders) onSave({ daily_cap: most, reminder_days: reminders });
          }}
        >
          <Field label="Most returns prepared in a day" required error={tried ? capError : null}>
            {(control) => (
              <Input
                {...control}
                inputMode="numeric"
                autoComplete="off"
                value={cap}
                disabled={pending}
                onChange={(event) => setCap(event.target.value)}
              />
            )}
          </Field>
          <Field label="Days before the due date to remind you" error={tried ? daysError : null}>
            {(control) => (
              <Input
                {...control}
                autoComplete="off"
                value={days}
                disabled={pending}
                onChange={(event) => setDays(event.target.value)}
              />
            )}
          </Field>
        </form>
      </DialogContent>
    </Dialog>
  );
}
