//! The confirmation for Undo (requirements 1.3 to 1.5, 1.8, 9.2): what it will
//! do, the date of a journal reversal (an open period only), and the answers
//! Undo can give: done, "Already undone" (someone else got there first; nothing
//! was written), a refused date to retry with another, or a final refusal in
//! words. Every confirmed attempt carries a fresh idempotency key. Mirrors the
//! web `UndoDialog`.

import React, { useState } from "react";
import { View } from "react-native";
import {
  dateInOpenPeriod,
  formatAmount,
  itemTitle,
  memberName,
  openPeriodsWords,
  relativeWords,
  undoRefusal,
  undoSentence,
  type AgentActivityUndoResult,
  type DoneForYouItem,
  type UndoRefusal,
} from "@finops/api-client";
import { Button, Notice, NText, useTheme } from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { Sheet } from "../../components/sheet";
import { refusalReason } from "../../lib/surface-commands";
import { useOpenPeriods, useUndo } from "../../lib/done-for-you-hooks";

export function UndoSheet({
  item,
  open,
  onOpenChange,
}: {
  item: DoneForYouItem;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const choosesDate = item.undo.date_choice === true;
  const undo = useUndo();
  const periods = useOpenPeriods(open && choosesDate);
  const [date, setDate] = useState("");
  const [refusal, setRefusal] = useState<UndoRefusal | null>(null);
  const [already, setAlready] = useState<AgentActivityUndoResult | null>(null);

  const openPeriods = periods.data ?? null;
  const dateError =
    choosesDate && date && openPeriods && !dateInOpenPeriod(date, openPeriods)
      ? "That date is not in an open period. Choose a date in an open period."
      : null;
  const help = openPeriods
    ? openPeriodsWords(openPeriods)
    : "Leave it empty to use the date of the original entry, or today if its period is closed.";
  const finalRefusal = refusal !== null && !refusal.retry;
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;

  const finish = () => {
    onOpenChange(false);
    undo.reset();
    setRefusal(null);
    setAlready(null);
    setDate("");
  };

  const confirm = () => {
    setRefusal(null);
    undo.mutate(
      {
        approvalId: item.approval_id,
        accountingDate: choosesDate && date ? date : null,
      },
      {
        onSuccess: (result) => {
          if (result.already) setAlready(result);
          else finish();
        },
        onError: (error) => setRefusal(undoRefusal(refusalReason(error))),
      },
    );
  };

  const who = already?.by ? memberName(already.by) : null;
  const when = already ? relativeWords(already.at) : null;

  return (
    <Sheet
      open={open}
      title={already ? "Already undone" : "Undo this change?"}
      subtitle={already ? undefined : undoSentence(item.undo.compensator)}
      onClose={() => {
        // A command in flight cannot be dismissed: its answer is what the
        // person is waiting for.
        if (!undo.isPending) finish();
      }}
      footer={
        already || finalRefusal ? (
          <Button variant="primary" onPress={finish}>
            Done
          </Button>
        ) : (
          <>
            <Button variant="ghost" disabled={undo.isPending} onPress={finish}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={undo.isPending}
              disabled={undo.isPending || dateError !== null}
              onPress={confirm}
            >
              Undo this change
            </Button>
          </>
        )
      }
    >
      <View style={{ gap: 10 }}>
        <NText variant="strong" color={colors.textPrimary}>
          {itemTitle(item)}
        </NText>
        {amount ? (
          <NText variant="label" color={colors.textSecondary}>
            {amount}
          </NText>
        ) : null}
        {already ? (
          <NText
            variant="body"
            color={colors.textPrimary}
            accessibilityRole="alert"
          >
            {[
              "Someone got there first, so nothing was changed.",
              who ? `Undone by ${who}${when ? `, ${when}` : ""}.` : null,
            ]
              .filter(Boolean)
              .join(" ")}
          </NText>
        ) : (
          <>
            {choosesDate && !finalRefusal ? (
              <View style={{ gap: 6 }}>
                <NText variant="label" color={colors.textPrimary}>
                  Date of the reversal
                </NText>
                <DateField
                  value={date}
                  label="Date of the reversal"
                  placeholder="Original date"
                  required={false}
                  disabled={undo.isPending}
                  onChange={(next) => {
                    setDate(next);
                    setRefusal(null);
                  }}
                />
                {dateError ? (
                  <NText variant="small" color={colors.dangerDefault}>
                    {dateError}
                  </NText>
                ) : help ? (
                  <NText variant="small" color={colors.textTertiary}>
                    {help}
                  </NText>
                ) : null}
              </View>
            ) : null}
            {refusal ? <Notice tone="danger">{refusal.words}</Notice> : null}
          </>
        )}
      </View>
    </Sheet>
  );
}
