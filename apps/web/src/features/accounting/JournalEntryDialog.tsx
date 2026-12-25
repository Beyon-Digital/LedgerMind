//! A manual journal entry (`journal.post`): a description, a date and lines
//! whose debits equal their credits to the last digit. It posts at once, so a
//! refusal keeps the form as it was and says why.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ApiError, formatAmount, isMoneyString } from "@finops/api-client";
import { Plus, X } from "@finops/ui/icons";
import {
  Button,
  DatePicker,
  Dialog,
  DialogClose,
  DialogContent,
  EntityPicker,
  Field,
  InlineError,
  Input,
  type PickerItem,
} from "@finops/ui/primitives";

import { activeTenantId } from "../../lib/active-workspace";
import { useBaseCurrency } from "../../lib/base-currency";
import { journalTotals, postJournalEntry } from "../../lib/finance";
import { invalidateLedgerWrites } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { inWords } from "../common/list";
import { failureMessage, searchAccounts, succeeded } from "../suite/api";

/** The books know an account by its number, which is what is sent. */
interface AccountItem extends PickerItem {
  number: string;
}

interface EntryLine {
  rowId: number;
  account: AccountItem | null;
  debit: string;
  credit: string;
}

const REASONS: ReadonlyArray<[RegExp, string]> = [
  [
    /PERIOD_CLOSED|period_(closed|not_open)/,
    "That period is closed. Choose a date in an open one.",
  ],
  [/account_(missing|inactive|not_active)/, "One of these accounts can’t be used. Choose another."],
];

const reasonWords = (text: string): string =>
  REASONS.find(([pattern]) => pattern.test(text))?.[1] ?? inWords(new Error(text));

/** The server answered and said no, so nothing was posted. */
class Refused extends Error {}

const isBlank = (line: EntryLine) => !line.account && !line.debit.trim() && !line.credit.trim();

export function JournalEntryDialog({
  bookId,
  onClose,
  onSaved,
  returnFocusRef,
}: {
  bookId: string;
  onClose: () => void;
  onSaved: () => void;
  returnFocusRef?: React.RefObject<HTMLElement | null>;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const base = useBaseCurrency();
  const [description, setDescription] = useState("");
  const [date, setDate] = useState<string | null>(() => new Date().toISOString().slice(0, 10));
  const rowIds = useRef(0);
  const newLine = (): EntryLine => ({
    rowId: rowIds.current++,
    account: null,
    debit: "",
    credit: "",
  });
  const [lines, setLines] = useState<EntryLine[]>(() => [newLine(), newLine()]);
  const [submitted, setSubmitted] = useState(false);
  /** Refusals so far: the entry's key holds until the server says no. */
  const refusals = useRef(0);

  const post = useMutation({
    // Money-affecting: no optimistic balances. The key comes from the content,
    // so a retry after a lost answer replays the entry instead of doubling it.
    mutationFn: async () => {
      const tenant = activeTenantId() ?? "default";
      let result;
      try {
        result = await postJournalEntry(
          tenant,
          bookId,
          {
            description: description.trim(),
            accounting_date: date!,
            lines: lines
              .filter((line) => line.account)
              .map((line) => ({
                account_number: line.account!.number,
                debit: line.debit.trim() || "0.0000",
                credit: line.credit.trim() || "0.0000",
              })),
          },
          {},
          refusals.current,
        );
      } catch (error) {
        if (error instanceof ApiError && error.status >= 400 && error.status < 500) {
          refusals.current += 1;
          throw new Refused(reasonWords(error.message));
        }
        throw error;
      }
      // A refusal can come back as an ordinary answer.
      if (!succeeded(result)) {
        refusals.current += 1;
        throw new Refused(reasonWords(failureMessage(result)));
      }
    },
    meta: { success: "Entry posted" },
    onSuccess: async () => {
      onSaved();
      onClose();
      await invalidateLedgerWrites(queryClient, activeTenantId() ?? "default");
    },
  });

  const update = (rowId: number, patch: Partial<EntryLine>) => {
    if (post.isError) post.reset();
    setLines((current) =>
      current.map((line) => (line.rowId === rowId ? { ...line, ...patch } : line)),
    );
  };

  // The exact-decimal gate: an unbalanced entry never leaves the screen.
  const totals = journalTotals(lines);
  const shown = (total: string) => formatAmount(total.replaceAll(",", ""), base);
  const canSubmit = totals.balanced && totals.valid && !post.isPending;

  // Two lines are the least an entry has; a further one left blank is left out.
  const needsAccount = (line: EntryLine, index: number) =>
    !line.account && (index < 2 || !isBlank(line));
  const amountError = (text: string) =>
    text.trim() && !isMoneyString(text) ? "Enter an amount, such as 1000.00." : null;
  const submit = () => {
    setSubmitted(true);
    if (!canSubmit || !description.trim() || !date || lines.some(needsAccount)) return;
    post.mutate();
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !post.isPending && onClose()}>
      <DialogContent
        title="Journal entry"
        description="Posts to the ledger immediately."
        size="lg"
        onCloseAutoFocus={(event) => {
          if (!returnFocusRef?.current?.isConnected) return;
          event.preventDefault();
          returnFocusRef.current.focus();
        }}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={post.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              type="submit"
              form="journal-entry-form"
              variant="primary"
              pending={post.isPending}
              disabled={!canSubmit}
            >
              Post entry
            </Button>
          </>
        }
      >
        <form
          id="journal-entry-form"
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field
              label="Description"
              required
              error={submitted && !description.trim() ? "Enter a description." : null}
            >
              {(control) => (
                <Input
                  {...control}
                  value={description}
                  autoComplete="off"
                  onChange={(event) => setDescription(event.target.value)}
                />
              )}
            </Field>
            <Field label="Date" required error={submitted && !date ? "Enter a date." : null}>
              {(control) => <DatePicker {...control} value={date} onValueChange={setDate} />}
            </Field>
          </div>
          <ul aria-label="Lines" className="m-0 flex list-none flex-col p-0">
            {lines.map((line, index) => (
              <li
                key={line.rowId}
                role="group"
                aria-label={`Line ${index + 1}`}
                className="flex flex-col gap-3 border-t border-border py-4"
              >
                <div className="flex items-end gap-2">
                  <Field
                    label="Account"
                    required={index < 2}
                    className="min-w-0 flex-1"
                    error={submitted && needsAccount(line, index) ? "Choose an account." : null}
                  >
                    {(control) => (
                      <EntityPicker<AccountItem>
                        {...control}
                        value={line.account}
                        onChange={(account) => update(line.rowId, { account })}
                        search={async (q, signal) => {
                          const page = await searchAccounts(
                            { q: q || undefined, limit: 25 },
                            { signal },
                            bookId,
                          );
                          return page.items
                            .filter((account) => account.is_active)
                            .map((account) => ({
                              id: account.id,
                              label: `${account.account_number} ${account.account_name}`,
                              number: account.account_number,
                            }));
                        }}
                        placeholder="Choose an account"
                        searchPlaceholder="Search by number or name"
                        emptyText="No accounts found"
                      />
                    )}
                  </Field>
                  {lines.length > 2 ? (
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Remove line ${index + 1}`}
                      onClick={() =>
                        setLines((current) => current.filter((l) => l.rowId !== line.rowId))
                      }
                    >
                      <X aria-hidden="true" />
                    </Button>
                  ) : null}
                </div>
                <div className="grid grid-cols-2 gap-3">
                  <Field label="Debit" error={amountError(line.debit)}>
                    {(control) => (
                      <Input
                        {...control}
                        inputMode="decimal"
                        placeholder="0.0000"
                        autoComplete="off"
                        className="tabular-nums"
                        value={line.debit}
                        onChange={(event) => update(line.rowId, { debit: event.target.value })}
                      />
                    )}
                  </Field>
                  <Field label="Credit" error={amountError(line.credit)}>
                    {(control) => (
                      <Input
                        {...control}
                        inputMode="decimal"
                        placeholder="0.0000"
                        autoComplete="off"
                        className="tabular-nums"
                        value={line.credit}
                        onChange={(event) => update(line.rowId, { credit: event.target.value })}
                      />
                    )}
                  </Field>
                </div>
              </li>
            ))}
          </ul>
          <Button
            className="self-start"
            onClick={() => setLines((current) => [...current, newLine()])}
          >
            <Plus aria-hidden="true" />
            Add line
          </Button>
          <p
            role="status"
            data-testid="journal-totals"
            className="m-0 text-sm tabular-nums text-text-2"
          >
            Debits {shown(totals.debitTotal)} · Credits {shown(totals.creditTotal)}
            {!totals.balanced ? ` · Difference ${shown(totals.difference)}` : ""}
          </p>
          {post.isError ? <InlineError message={queryError(post.error)} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}
