//! Categorize a bank line (requirement 4.3): pick the account, optionally a
//! contact and a memo, read one line saying what will be posted, and confirm.
//! The server posts the entry and matches the line at most once.

import React, { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  FormField,
  NText,
  Notice,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { attemptKey } from "../../lib/attempt-key";
import { accountOptions, useChart, usePartyOptions } from "../../lib/pickers";
import { invalidateLedgerWrites, workspaceKeys } from "../../lib/query";
import {
  categorizeLine,
  CommandRefused,
  MEMO_MAX,
  oneStepRefusal,
  type CategorizeInput,
  type ReviewLine,
} from "../../lib/standard";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { RefusalNotice } from "./RefusalNotice";

export const lineTitle = (line: ReviewLine): string =>
  line.payee || line.description || line.reference || "Bank line";

export function CategorizeSheet({
  line,
  bookId,
  fundingAccountId,
  separate = false,
  onClose,
}: {
  line: ReviewLine;
  bookId: string;
  /** The bank's own ledger account, which a line cannot be filed to. */
  fundingAccountId: string | null;
  /** The person says this is not the payment already in the books. */
  separate?: boolean;
  onClose: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const chart = useChart();
  const out = line.direction === "OUT";
  // Money out is filed against a vendor, money in against a customer.
  const parties = usePartyOptions(out ? "VENDOR" : "CUSTOMER");
  const [accountId, setAccountId] = useState("");
  const [partyId, setPartyId] = useState("");
  const [memo, setMemo] = useState(
    (line.description ?? lineTitle(line)).slice(0, MEMO_MAX),
  );
  const [confirming, setConfirming] = useState(false);
  const attempt = useRef<{ payload: string; key: string } | null>(null);

  const accounts = accountOptions(
    chart.data ?? [],
    out ? ["EXPENSE"] : ["REVENUE", "INCOME"],
    fundingAccountId,
  );
  const account = accounts.find((a) => a.value === accountId);
  const amount = formatAmount(line.amount, line.currency);

  const save = useMutation({
    meta: { success: "Categorized" },
    mutationFn: () => {
      const input: CategorizeInput = {
        bank_line_id: line.bank_line_id,
        book_id: bookId,
        account_id: accountId,
        party_id: partyId || null,
        memo: memo.trim() || lineTitle(line).slice(0, MEMO_MAX),
        ...(separate ? { confirm_separate_entry: true } : {}),
      };
      // The same entry retried replays its receipt; a changed one is new.
      const payload = JSON.stringify(input);
      if (attempt.current?.payload !== payload)
        attempt.current = {
          payload,
          key: attemptKey("banking.line.categorize"),
        };
      return categorizeLine(input, attempt.current.key);
    },
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]);
      onClose();
    },
    onError: (error) => {
      if (error instanceof CommandRefused) attempt.current = null;
      // The queue was behind the books: read it again so the line offers Match.
      if (oneStepRefusal(error) === "recorded")
        void client.invalidateQueries({
          queryKey: workspaceKeys.banking(tenant),
        });
    },
  });

  const change = (set: (value: string) => void) => (value: string) => {
    setConfirming(false);
    set(value);
  };

  return (
    <Sheet
      open
      title="Categorize"
      subtitle={`${lineTitle(line)} · ${shortDate(line.booking_date)} · ${amount} ${out ? "out" : "in"}`}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          {confirming ? (
            <Button loading={save.isPending} onPress={() => save.mutate()}>
              Confirm
            </Button>
          ) : (
            <Button disabled={!account} onPress={() => setConfirming(true)}>
              Categorize
            </Button>
          )}
        </>
      }
    >
      <FormField label="Account">
        <SearchPicker
          label="Account"
          placeholder={chart.isLoading ? "Loading…" : "Choose an account"}
          value={accountId}
          options={accounts}
          onChange={change(setAccountId)}
        />
      </FormField>
      <FormField label={out ? "Vendor" : "Customer"}>
        <SearchPicker
          label={out ? "Vendor" : "Customer"}
          placeholder="Optional"
          clearLabel={out ? "No vendor" : "No customer"}
          value={partyId}
          options={parties}
          onChange={change(setPartyId)}
        />
      </FormField>
      <FormField label="Memo">
        <TextField
          accessibilityLabel="Memo"
          maxLength={MEMO_MAX}
          value={memo}
          onChangeText={change(setMemo)}
        />
      </FormField>
      {chart.error ? (
        <Notice tone="danger">{queryError(chart.error)}</Notice>
      ) : null}
      {save.error ? (
        <RefusalNotice
          error={save.error}
          hint="Close this and choose Match."
          onLeave={onClose}
        />
      ) : null}
      {confirming && account ? (
        <NText
          variant="strong"
          color={colors.textPrimary}
          accessibilityLiveRegion="polite"
        >
          {separate
            ? `Post a second entry of ${amount} ${out ? "out" : "in"} to ${account.label}?`
            : `Post ${amount} ${out ? "out" : "in"} to ${account.label}?`}
        </NText>
      ) : null}
    </Sheet>
  );
}
