//! What a person's or a shop's payments were for. One tap on a usual answer
//! picks it, one button files them all. An open invoice or bill can be chosen
//! instead when there is one payment, and any payment can be done on its own.

import React, { useRef, useState } from "react";
import { StyleSheet, View } from "react-native";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { formatAmount, type OpenDocument } from "@finops/api-client";
import {
  Button,
  Choice,
  FormField,
  ListRow,
  Notice,
  Switch,
  haptic,
  toast,
} from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { RowsSkeleton } from "../../components/skeletons";
import type { BookAccount } from "../../lib/finance";
import { accountOptions } from "../../lib/pickers";
import { invalidateLedgerWrites, workspaceKeys } from "../../lib/query";
import {
  documentName,
  likelyAnswer,
  linkLine,
  sortGroup,
  type PayeeGroup,
  type quickAnswers,
} from "../../lib/sorting";
import type { ReviewLine } from "../../lib/standard";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { RefusalNotice } from "./RefusalNotice";
import { paymentsWord, span } from "./ReviewScreen";

export function GroupSheet({
  group,
  bookId,
  fundingAccountId,
  accounts,
  accountsLoading,
  answers,
  documents,
  mayRemember,
  onSingle,
  onClose,
}: {
  group: PayeeGroup;
  bookId: string;
  fundingAccountId: string | null;
  accounts: readonly BookAccount[];
  accountsLoading: boolean;
  answers: ReturnType<typeof quickAnswers>;
  /** Open invoices for money in, open bills for money out. */
  documents: readonly OpenDocument[];
  mayRemember: boolean;
  /** Opens one payment with everything there is to say about it. */
  onSingle: (line: ReviewLine) => void;
  onClose: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const keys = useRef(new Map<string, string>());
  const likely = likelyAnswer(group.name, answers);
  const [accountId, setAccountId] = useState(likely?.account.id ?? "");
  const [documentId, setDocumentId] = useState("");
  const [remember, setRemember] = useState(mayRemember);
  const ordered = likely
    ? [...answers].sort(
        (a, b) =>
          Number(b.account.id === likely.account.id) -
          Number(a.account.id === likely.account.id),
      )
    : answers;
  const many = group.lines.length > 1;
  const out = group.direction === "OUT";
  const account = accounts.find((a) => a.id === accountId);
  const document = documents.find((d) => d.open_item_id === documentId);
  const choose = (id: string) => {
    haptic.selection();
    keys.current.clear();
    setDocumentId("");
    setAccountId(id);
  };

  const save = useMutation({
    mutationFn: async () => {
      if (document) {
        await linkLine(
          group.lines[0]!,
          document,
          { fundingAccountId, bookId },
          keys.current,
        );
        return { done: 1, refused: 0 };
      }
      return sortGroup(
        {
          lines: group.lines,
          name: group.name,
          account: account!,
          bookId,
          fundingAccountId,
          remember,
        },
        keys.current,
      );
    },
    onSuccess: ({ done, refused }) => {
      if (done > 0)
        toast.success(document ? "Linked" : `${paymentsWord(done)} sorted`);
      if (refused === 0) onClose();
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
  });
  const other =
    account && !answers.some((answer) => answer.account.id === account.id);

  return (
    <Sheet
      open
      title={group.name}
      subtitle={[
        paymentsWord(group.lines.length),
        span(group),
        `${formatAmount(group.total, group.currency)} ${out ? "out" : "in"}`,
      ].join(" · ")}
      onClose={() => {
        if (!save.isPending) onClose();
      }}
      footer={
        <View style={{ flex: 1, gap: 12 }}>
          {mayRemember && !document ? (
            <Switch
              label={`Do this for ${group.name} next time`}
              checked={remember}
              disabled={save.isPending}
              onCheckedChange={(next) => {
                keys.current.clear();
                setRemember(next);
              }}
            />
          ) : null}
          <Button
            block
            size="lg"
            loading={save.isPending}
            disabled={save.isPending || (!account && !document)}
            onPress={() => save.mutate()}
          >
            {document
              ? `Link to ${documentName(document)}`
              : many
                ? `Sort all ${group.lines.length}`
                : "Sort it"}
          </Button>
        </View>
      }
    >
      <View style={styles.body}>
        {save.error ? <RefusalNotice error={save.error} /> : null}
        {save.data?.refused ? (
          <Notice tone="warning">
            {`${paymentsWord(save.data.refused)} couldn’t be sorted this way. Open them one at a time below.`}
          </Notice>
        ) : null}
        {accountsLoading ? (
          <RowsSkeleton label="Loading your accounts" rows={3} />
        ) : (
          <View style={styles.answers}>
            {ordered.map((answer) => (
              <Choice
                key={answer.account.id}
                icon={answer.icon}
                title={answer.label}
                subtitle={
                  likely?.account.id === answer.account.id
                    ? "Most likely"
                    : undefined
                }
                selected={accountId === answer.account.id && !document}
                disabled={save.isPending}
                onPress={() => choose(answer.account.id)}
              />
            ))}
          </View>
        )}
        <FormField label="Something else">
          <SearchPicker
            label="Something else"
            placeholder="Search all accounts"
            value={other && !document ? accountId : ""}
            options={accountOptions(
              [...accounts],
              out ? ["EXPENSE"] : ["REVENUE", "INCOME"],
              fundingAccountId,
            )}
            onChange={choose}
            disabled={save.isPending}
          />
        </FormField>
        {!many && documents.length > 0 ? (
          <FormField label={out ? "Pays a bill" : "Pays an invoice"}>
            <SearchPicker
              label={out ? "Pays a bill" : "Pays an invoice"}
              placeholder={out ? "Choose the bill" : "Choose the invoice"}
              clearLabel="None"
              value={documentId}
              options={documents.map((d) => ({
                value: d.open_item_id,
                label: `${documentName(d)} · ${formatAmount(d.open_amount, d.currency)}`,
                subtitle: d.party_name,
              }))}
              onChange={(id) => {
                keys.current.clear();
                setDocumentId(id);
              }}
              disabled={save.isPending}
            />
          </FormField>
        ) : null}
        <Disclosure label={many ? "One at a time" : "More about this payment"}>
          {group.lines.map((line) => (
            <ListRow
              key={line.bank_line_id}
              title={formatAmount(line.amount, line.currency)}
              subtitle={[
                shortDate(line.booking_date),
                line.description ?? line.reference,
              ]
                .filter(Boolean)
                .join(" · ")}
              onPress={save.isPending ? undefined : () => onSingle(line)}
            />
          ))}
        </Disclosure>
      </View>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  body: { gap: 14, paddingBottom: 4 },
  answers: { gap: 8 },
});
