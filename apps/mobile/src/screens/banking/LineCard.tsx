//! One bank payment the server already explains: an entry in the books, a match
//! it worked out, a payment you exported, or a rule. It says what it is linked
//! to, and one button agrees.

import React, { useRef } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Beside,
  Button,
  Card,
  IconChip,
  MoneyText,
  Notice,
  NText,
  useTheme,
} from "@finops/ui-native";

import { answered, attemptKey, useEntryKey } from "../../lib/attempt-key";
import { confirmPayment } from "../../lib/payment-confirm";
import {
  NOTHING_SAID,
  creditOutcome,
  purchaseRefusal,
  useCreditPreview,
  type Bought,
} from "../../lib/purchase-facts";
import { fetchMatch, matchNeedsDecision } from "../../lib/payments";
import { invalidateLedgerWrites, workspaceKeys } from "../../lib/query";
import {
  acceptRule,
  confirmSuggestedMatch,
  matchRecordedEntry,
  oneStepRefusal,
  paymentOf,
  ruleOf,
  type ReviewLine,
  type RuleOutcome,
} from "../../lib/standard";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { lineTitle } from "./CategorizeSheet";
import { RefusalNotice } from "./RefusalNotice";

export function LineCard({
  line,
  bookId,
  ruled,
  reading,
  onCategorize,
}: {
  line: ReviewLine;
  bookId: string | null;
  /** Where this line's rule sends it. */
  ruled: RuleOutcome | undefined;
  /** Still reading the rules, so what this one says is not known yet. */
  reading: boolean;
  onCategorize: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const key = useRef<string | null>(null);
  const out = line.direction === "OUT";
  const title = lineTitle(line);
  const suggestion = line.suggestion;
  const recorded = line.recorded_entry ?? null;
  const matchKey = useRef<string | null>(null);
  const name = `${title}, ${formatAmount(line.amount, line.currency)}`;

  const confirm = useMutation({
    meta: { success: "Match confirmed" },
    mutationFn: async () => {
      if (!suggestion || !bookId) throw new Error("No book to post to.");
      const match = await fetchMatch(suggestion.match_id);
      if (!match || !matchNeedsDecision(match.state))
        throw new Error("This match was already decided.");
      key.current ??= attemptKey("recon.match");
      await confirmSuggestedMatch(
        {
          match_id: suggestion.match_id,
          state: match.state,
          row_version: match.row_version,
        },
        bookId,
        key.current,
      );
    },
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
    onError: (error) => {
      if (answered(error)) key.current = null;
    },
  });

  const match = useMutation({
    meta: { success: "Matched" },
    mutationFn: async () => {
      if (!recorded || !bookId) throw new Error("No book to match in.");
      matchKey.current ??= attemptKey("banking.line.categorize");
      await matchRecordedEntry(
        {
          bank_line_id: line.bank_line_id,
          book_id: bookId,
          match_journal_id: recorded.journal_id,
        },
        matchKey.current,
      );
    },
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
    onError: (error) => {
      if (answered(error)) matchKey.current = null;
      if (oneStepRefusal(error) === "unmatchable")
        void client.invalidateQueries({
          queryKey: workspaceKeys.banking(tenant),
        });
    },
  });
  const payment = paymentOf(line);
  const paymentEntry = useEntryKey("payment-run-confirm");
  const pay = useMutation({
    meta: { success: "Payment recorded" },
    mutationFn: async () => {
      if (!payment || !bookId) throw new Error("No book to record in.");
      await confirmPayment(
        {
          bank_line_id: line.bank_line_id,
          book_id: bookId,
          payment_run_line_id: payment.payment_run_line_id,
        },
        paymentEntry.key(),
      );
    },
    onSuccess: () => {
      paymentEntry.settle();
      return Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]);
    },
    onError: (error) => paymentEntry.settle(error),
  });
  const rule = ruleOf(line);
  // What the rule says was bought decides whether its GST is claimed.
  const bought: Bought =
    rule && out && ruled?.tax_code
      ? {
          taxCode: ruled.tax_code,
          itemId: ruled.catalog_item_id ?? "",
          code: ruled.hsn_sac ?? "",
          answer: null,
        }
      : NOTHING_SAID;
  const credit = useCreditPreview(
    { kind: "line", bankLineId: line.bank_line_id },
    bought,
    ruled?.party_id ?? "",
  );
  const outcome = credit.data
    ? creditOutcome(credit.data, bought, "GST")
    : null;
  const ruleKey = useRef<string | null>(null);
  const accept = useMutation({
    meta: { success: "Posted" },
    mutationFn: async () => {
      if (!bookId) throw new Error("No book to post to.");
      ruleKey.current ??= attemptKey("banking.rule.apply");
      await acceptRule(line, bookId, ruleKey.current);
    },
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
    onError: (error) => {
      if (answered(error)) ruleKey.current = null;
    },
  });
  const busy =
    confirm.isPending || match.isPending || accept.isPending || pay.isPending;

  return (
    <Card>
      <View style={{ gap: 10 }}>
        <View
          style={{ flexDirection: "row", gap: 12, alignItems: "flex-start" }}
        >
          <IconChip icon={out ? "money-out" : "money-in"} />
          <Beside
            end={
              <>
                <MoneyText
                  variant="strong"
                  amount={formatAmount(line.amount, line.currency)}
                />
                <NText variant="small" color={colors.textSecondary}>
                  {out ? "Money out" : "Money in"}
                </NText>
              </>
            }
          >
            <NText variant="strong" color={colors.textPrimary}>
              {title}
            </NText>
            <NText variant="small" color={colors.textTertiary}>
              {`${shortDate(line.booking_date)} · ${line.bank_account_name}`}
            </NText>
          </Beside>
        </View>
        {recorded ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Already in your books: ${recorded.label} · ${shortDate(recorded.accounting_date)}`}
          </NText>
        ) : null}
        {suggestion ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Looks like ${suggestion.label}`}
          </NText>
        ) : null}
        {payment ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Your payment to ${payment.party_name} · ${shortDate(payment.pay_date)}`}
          </NText>
        ) : null}
        {pay.error ? <RefusalNotice error={pay.error} /> : null}
        {rule ? (
          <NText variant="label" color={colors.textSecondary}>
            {`You usually file this as ${ruled?.account_name ?? rule.name}`}
          </NText>
        ) : null}
        {outcome ? (
          <NText
            variant="small"
            color={
              outcome.undecided ? colors.warningDefault : colors.textSecondary
            }
          >
            {`${outcome.tax.label} ${formatAmount(outcome.tax.amount, line.currency)}. ${outcome.undecided ? "Added to the cost: the rule doesn’t say enough about what was bought." : outcome.why}`}
          </NText>
        ) : credit.error ? (
          <NText variant="small" color={colors.warningDefault}>
            {purchaseRefusal(credit.error) ?? "Couldn’t work out its GST."}
          </NText>
        ) : null}
        {accept.error ? <RefusalNotice error={accept.error} /> : null}
        {confirm.error ? (
          <Notice tone="danger">{queryError(confirm.error)}</Notice>
        ) : null}
        {match.error ? <RefusalNotice error={match.error} /> : null}
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
          {payment ? (
            <Button
              icon="check"
              loading={pay.isPending}
              disabled={busy || !bookId}
              accessibilityLabel={`Record payment to ${payment.party_name}: ${name}`}
              onPress={() => pay.mutate()}
            >
              Record payment
            </Button>
          ) : null}
          {recorded ? (
            <Button
              icon="check"
              loading={match.isPending}
              disabled={busy || !bookId}
              accessibilityLabel={`Match: ${name}`}
              onPress={() => match.mutate()}
            >
              Match
            </Button>
          ) : null}
          {suggestion ? (
            <Button
              variant={recorded ? "secondary" : "primary"}
              icon="check"
              loading={confirm.isPending}
              disabled={busy || !bookId}
              accessibilityLabel={`Confirm match: ${name}`}
              onPress={() => confirm.mutate()}
            >
              Confirm
            </Button>
          ) : null}
          {rule ? (
            <Button
              icon="check"
              loading={accept.isPending}
              disabled={busy || !bookId || reading || credit.pending}
              accessibilityLabel={`Accept ${rule.name}: ${name}`}
              onPress={() => accept.mutate()}
            >
              Accept
            </Button>
          ) : null}
          <Button
            variant="secondary"
            disabled={busy || !bookId}
            accessibilityLabel={`${recorded || payment ? "Not the same payment" : "Categorize"}: ${name}`}
            onPress={onCategorize}
          >
            {recorded || payment ? "Not the same payment" : "Categorize"}
          </Button>
          {line.open_session_id ? (
            <Button
              variant="ghost"
              accessibilityLabel={`Set aside or exclude: ${name}`}
              onPress={() =>
                router.push(
                  `/banking/match?session=${line.open_session_id}&line=${line.bank_line_id}` as never,
                )
              }
            >
              More
            </Button>
          ) : null}
        </View>
      </View>
    </Card>
  );
}
