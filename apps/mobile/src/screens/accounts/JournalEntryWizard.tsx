//! A journal entry, a question at a time: what it is, then its lines one by one,
//! then all of it before it goes to the ledger. The screen holds the entry, so
//! what was typed and the key of a try with no answer outlive a closed wizard.

import React, { useState } from "react";
import { View } from "react-native";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { businessToday, formatMoney } from "@finops/api-client";
import {
  Button,
  FormField,
  Kv,
  ListRow,
  Notice,
  Segmented,
  TextField,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { Wizard, WizardReview } from "../../components/wizard";
import { useEntryKey } from "../../lib/attempt-key";
import { useBaseCurrency } from "../../lib/base-currency";
import {
  add,
  formatQty,
  MONEY_SCALE,
  parseDec,
  sign,
  sub,
  ZERO,
  type Dec,
} from "../../lib/decimal";
import { postJournalEntry, type BookAccount } from "../../lib/finance";
import { invalidateLedgerWrites } from "../../lib/query";
import { activeTenantId } from "../../lib/workspace";
import { fmtDate } from "../../lib/workbench";

type Side = "debit" | "credit";

interface EntryLine {
  /** The account's number. */
  account: string;
  side: Side;
  amount: string;
}

const SIDES: { value: Side; label: string }[] = [
  { value: "debit", label: "Debit" },
  { value: "credit", label: "Credit" },
];

/** What one side adds up to, exactly. */
function total(lines: readonly EntryLine[], side: Side): Dec {
  return lines
    .filter((line) => line.side === side)
    .reduce(
      (sum, line) => add(sum, parseDec(line.amount, MONEY_SCALE) ?? ZERO),
      ZERO,
    );
}

/** The step a refusal is about, when it names one. */
function refusedStep(error: unknown): string | null {
  const text = error instanceof Error ? error.message : "";
  if (/period|accounting_date/i.test(text)) return "what";
  if (/unbalanced|line:|lines_|account/i.test(text)) return "lines";
  return null;
}

export function useJournalEntry(bookId: string | null, onPosted: () => void) {
  const [description, setDescription] = useState("");
  const [valueDate, setValueDate] = useState(() => businessToday());
  const [lines, setLines] = useState<readonly EntryLine[]>([]);
  const [step, setStep] = useState("what");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const entry = useEntryKey("journal.post");
  const post = useMutation({
    meta: { success: "Entry posted" },
    mutationFn: (spec: Parameters<typeof postJournalEntry>[1]) =>
      postJournalEntry(bookId ?? "", spec, entry.key()),
    onSuccess: () => {
      entry.settle();
      return invalidateLedgerWrites(queryClient, activeTenantId() ?? "default");
    },
    onError: (reason) => entry.settle(reason),
  });
  const submit = async () => {
    setError("");
    try {
      await post.mutateAsync({
        description: description.trim(),
        accounting_date: valueDate,
        lines: lines.map((line) => ({
          account_number: line.account.trim(),
          debit: line.side === "debit" ? line.amount.trim() : "0.0000",
          credit: line.side === "credit" ? line.amount.trim() : "0.0000",
        })),
      });
      onPosted();
      setDescription("");
      setLines([]);
      setStep("what");
    } catch (reason) {
      const text = reason instanceof Error ? reason.message : "";
      setError(
        text.includes("posting_unbalanced")
          ? "Debits and credits must be equal."
          : text || "Entry could not be posted.",
      );
      const about = refusedStep(reason);
      if (about) setStep(about);
    }
  };
  return {
    description,
    setDescription,
    valueDate,
    setValueDate,
    lines,
    setLines,
    step,
    setStep,
    error,
    setError,
    posting: post.isPending,
    submit,
  };
}

/** One line: the account, its side and the amount. */
function LineSheet({
  line,
  isNew,
  accounts,
  failed,
  onSave,
  onRemove,
  onClose,
}: {
  line: EntryLine;
  isNew: boolean;
  accounts: readonly BookAccount[] | undefined;
  /** The chart could not be read: the number is typed instead. */
  failed: boolean;
  onSave: (line: EntryLine) => void;
  onRemove: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const [draft, setDraft] = useState(line);
  const edit = (patch: Partial<EntryLine>) =>
    setDraft((old) => ({ ...old, ...patch }));
  return (
    <Sheet
      open
      title={isNew ? "New line" : "Edit line"}
      onClose={onClose}
      footer={
        <View style={{ flex: 1, gap: 10 }}>
          <Button
            block
            disabled={!draft.account.trim() || !draft.amount.trim()}
            onPress={() => onSave(draft)}
          >
            {isNew ? "Add" : "Save"}
          </Button>
          {isNew ? null : (
            <Button block variant="ghost" onPress={onRemove}>
              Remove line
            </Button>
          )}
        </View>
      }
    >
      <FormField label={failed ? "Account number" : "Account"}>
        {failed ? (
          <TextField
            value={draft.account}
            onChangeText={(account) => edit({ account })}
            keyboardType="number-pad"
          />
        ) : (
          <SearchPicker
            label="Account"
            value={draft.account}
            placeholder={accounts ? "Choose an account" : "Loading accounts"}
            disabled={!accounts}
            options={(accounts ?? [])
              .filter((a) => a.is_active || a.account_number === draft.account)
              .map((a) => ({
                value: a.account_number,
                label: a.account_name,
                subtitle: a.account_number,
              }))}
            onChange={(account) => edit({ account })}
          />
        )}
      </FormField>
      <FormField label="Side">
        <Segmented<Side>
          value={draft.side}
          onChange={(side) => edit({ side })}
          options={SIDES}
        />
      </FormField>
      <FormField label="Amount">
        <TextField
          value={draft.amount}
          onChangeText={(amount) => edit({ amount })}
          placeholder="0.00"
          keyboardType="decimal-pad"
        />
      </FormField>
    </Sheet>
  );
}

export function JournalEntryWizard({
  entry,
  accounts,
  accountsFailed,
  onExit,
}: {
  entry: ReturnType<typeof useJournalEntry>;
  accounts: readonly BookAccount[] | undefined;
  accountsFailed: boolean;
  onExit: () => void;
}): React.JSX.Element {
  const base = useBaseCurrency();
  const { lines } = entry;
  /** The line that is open; `lines.length` is a new one. */
  const [open, setOpen] = useState<number | null>(null);
  const debits = total(lines, "debit");
  const credits = total(lines, "credit");
  const apart = sub(debits, credits);
  const size = sign(apart) < 0 ? sub(credits, debits) : apart;
  const even = sign(apart) === 0;
  const nameOf = (number: string) =>
    accounts?.find((a) => a.account_number === number)?.account_name ?? number;
  const off = even
    ? null
    : `Debits and credits are ${formatMoney(formatQty(size), base)} apart.`;
  const change = (next: readonly EntryLine[]) => {
    entry.setLines(next);
    setOpen(null);
  };

  return (
    <>
      <Wizard
        title="Journal entry"
        step={entry.step}
        onStep={entry.setStep}
        onNext={() => entry.setError("")}
        onExit={onExit}
        pending={entry.posting}
        error={entry.error || null}
        finish={{ label: "Post entry", onPress: () => void entry.submit() }}
        steps={[
          {
            key: "what",
            title: "What is this entry for?",
            content: (
              <View>
                <FormField label="Description">
                  <TextField
                    value={entry.description}
                    onChangeText={entry.setDescription}
                    placeholder="Client deposit"
                  />
                </FormField>
                <FormField label="Date">
                  <DateField
                    label="Date"
                    value={entry.valueDate}
                    onChange={entry.setValueDate}
                  />
                </FormField>
              </View>
            ),
          },
          {
            key: "lines",
            title: "Which accounts change?",
            ready: lines.length > 0,
            content: (
              <View style={{ gap: 12 }}>
                {lines.map((line, index) => (
                  <ListRow
                    key={index}
                    title={nameOf(line.account)}
                    subtitle={`${line.account} · ${line.side === "debit" ? "Debit" : "Credit"}`}
                    amount={formatMoney(line.amount, base)}
                    onPress={() => setOpen(index)}
                  />
                ))}
                <Button
                  block
                  variant="secondary"
                  icon="plus"
                  onPress={() => setOpen(lines.length)}
                >
                  Add line
                </Button>
                {lines.length > 0 ? (
                  <View>
                    <Kv
                      label="Debits"
                      value={formatMoney(formatQty(debits), base)}
                    />
                    <Kv
                      label="Credits"
                      value={formatMoney(formatQty(credits), base)}
                    />
                  </View>
                ) : null}
              </View>
            ),
          },
          {
            key: "check",
            title: "All correct?",
            content: (
              <>
                {off ? <Notice tone="warning">{off}</Notice> : null}
                <WizardReview
                  disabled={entry.posting}
                  onEdit={entry.setStep}
                  groups={[
                    {
                      step: "what",
                      title: "Entry",
                      rows: [
                        {
                          label: "Description",
                          value: entry.description.trim(),
                        },
                        { label: "Date", value: fmtDate(entry.valueDate) },
                      ],
                    },
                    {
                      step: "lines",
                      title: "Lines",
                      rows: lines.map((line, index) => ({
                        // Numbered: two lines can share an account.
                        label: `${index + 1}. ${nameOf(line.account)}`,
                        value: `${formatMoney(line.amount, base)} ${line.side}`,
                      })),
                    },
                  ]}
                />
              </>
            ),
          },
        ]}
      />
      {open !== null ? (
        <LineSheet
          line={
            lines[open] ?? {
              account: "",
              // The line that would make the entry balance.
              side: sign(apart) > 0 ? "credit" : "debit",
              amount: even ? "" : formatQty(size),
            }
          }
          isNew={open >= lines.length}
          accounts={accounts}
          failed={accountsFailed}
          onSave={(line) =>
            change(
              open < lines.length
                ? lines.map((old, i) => (i === open ? line : old))
                : [...lines, line],
            )
          }
          onRemove={() => change(lines.filter((_, i) => i !== open))}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </>
  );
}
