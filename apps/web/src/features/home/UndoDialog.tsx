//! The confirmation for Undo (requirements 1.3 to 1.5, 1.8): what it will do, the
//! date of a journal reversal (an open period only), and the answers Undo can
//! give: done, "Already undone" (someone else got there first; nothing was
//! written), a refused date to retry with another, or a final refusal in words.
//! Every confirmed attempt carries a fresh idempotency key.

import { useState } from "react";
import type { AgentActivityUndoResult, DoneForYouItem } from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  Input,
  InlineError,
} from "@finops/ui/primitives";

import { refusalReason, useMembers, useOpenPeriods, useUndo } from "../../lib/done-for-you-hooks";
import { formatAmount, relativeWords } from "../tasks/decisions";
import {
  dateInOpenPeriod,
  itemTitle,
  openBounds,
  openPeriodsWords,
  memberName,
  undoRefusal,
  undoSentence,
  type UndoRefusal,
} from "./doneForYouWords";

export function UndoDialog({
  item,
  open,
  onOpenChange,
}: {
  item: DoneForYouItem;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}): React.JSX.Element {
  const choosesDate = item.undo.date_choice === true;
  const undo = useUndo();
  const members = useMembers();
  const periods = useOpenPeriods(open && choosesDate);
  const [date, setDate] = useState("");
  const [refusal, setRefusal] = useState<UndoRefusal | null>(null);
  const [already, setAlready] = useState<AgentActivityUndoResult | null>(null);

  const openPeriods = periods.data ?? null;
  const dateError =
    choosesDate && date && openPeriods && !dateInOpenPeriod(date, openPeriods)
      ? "That date is not in an open period. Choose a date in an open period."
      : null;
  const bounds = openPeriods ? openBounds(openPeriods) : null;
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
      { approvalId: item.approval_id, accountingDate: choosesDate && date ? date : null },
      {
        onSuccess: (result) => {
          if (result.already) setAlready(result);
          else finish();
        },
        onError: (error) => setRefusal(undoRefusal(refusalReason(error))),
      },
    );
  };

  const who = already?.by ? memberName(already.by, members.data ?? []) : null;
  const when = already ? relativeWords(already.at) : null;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        // A command in flight cannot be dismissed: its answer is what the
        // person is waiting for.
        if (undo.isPending) return;
        if (next) onOpenChange(true);
        else finish();
      }}
    >
      <DialogContent
        title={already ? "Already undone" : "Undo this change?"}
        description={already ? undefined : undoSentence(item.undo.compensator)}
        footer={
          already || finalRefusal ? (
            <DialogClose asChild>
              <Button variant="primary">Done</Button>
            </DialogClose>
          ) : (
            <>
              <DialogClose asChild>
                <Button disabled={undo.isPending}>Cancel</Button>
              </DialogClose>
              <Button
                variant="primary"
                disabled={undo.isPending || dateError !== null}
                onClick={confirm}
              >
                {undo.isPending ? "Undoing" : "Undo this change"}
              </Button>
            </>
          )
        }
      >
        <div className="flex flex-col gap-3">
          <p className="m-0 text-sm font-medium text-text">{itemTitle(item)}</p>
          {amount ? <p className="m-0 text-sm tabular-nums text-text-2">{amount}</p> : null}
          {already ? (
            <p role="status" className="m-0 text-sm text-text">
              {[
                "Someone got there first, so nothing was changed.",
                who ? `Undone by ${who}${when ? `, ${when}` : ""}.` : null,
              ]
                .filter(Boolean)
                .join(" ")}
            </p>
          ) : (
            <>
              {choosesDate && !finalRefusal ? (
                <Field label="Date of the reversal" help={help ?? undefined} error={dateError}>
                  {(control) => (
                    <Input
                      {...control}
                      type="date"
                      value={date}
                      min={bounds?.min}
                      max={bounds?.max}
                      disabled={undo.isPending}
                      onChange={(event) => {
                        setDate(event.target.value);
                        setRefusal(null);
                      }}
                    />
                  )}
                </Field>
              ) : null}
              {refusal ? <InlineError message={refusal.words} /> : null}
            </>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
