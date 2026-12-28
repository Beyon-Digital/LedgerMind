//! Adding a bank statement: any file, then what was found in it, then its
//! payments are in the books and waiting to be sorted. The file says which
//! bank and account it is, and its own balances say whether it was read right;
//! the person only looks and agrees. A format that needs answers goes to the
//! longer import.

import React, { useEffect, useRef, useState } from "react";
import { StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  formatAmount,
  readingTotals,
  type StatementReading,
} from "@finops/api-client";
import { radius } from "@finops/design-tokens";
import {
  Button,
  Card,
  EmptyState,
  FormField,
  ListRow,
  MoneyText,
  NIcon,
  NText,
  Notice,
  TextField,
  toast,
  useTheme,
} from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { useDocumentSource } from "../../components/document-source";
import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import { Choices, Wizard } from "../../components/wizard";
import { useEntryKey } from "../../lib/attempt-key";
import { bankPlace, placeFor } from "../../lib/bank-place";
import type { PickedDocument } from "../../lib/documents";
import { usePrimaryBook } from "../../lib/finance";
import { useCan } from "../../lib/items";
import { openBankAccount } from "../../lib/setup-commands";
import {
  addPayments,
  knownAccounts,
  openStatement,
  openStored,
  type KnownAccount,
  type Opened,
} from "../../lib/statement-add";
import { handStatement, takeStatement } from "../../lib/statement-file";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ImportStatementScreen } from "./ImportStatementScreen";

const NEW = "new";
/** Enough to recognise the statement; the rest opens on request. */
const FIRST = 4;

export function AddStatementScreen(): React.JSX.Element {
  const router = useRouter();
  const params = useLocalSearchParams<{ media?: string; name?: string }>();
  const source = useDocumentSource("Bank statement", "files");
  const [name, setName] = useState(params.name ?? "");
  const open = useMutation({
    mutationFn: async (
      from: { picked: PickedDocument } | { media: string } | null,
    ): Promise<Opened | null> => {
      if (from && "media" in from)
        return openStored(from.media, params.name ?? "Statement");
      const picked = from?.picked ?? (await source.choose());
      if (!picked) return null;
      setName(picked.name);
      return openStatement(picked);
    },
    // Another machine's format goes on in the longer import.
    onSuccess: (opened) => {
      if (opened?.kind === "ask") handStatement(opened.file);
    },
  });
  const { mutate } = open;
  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    const picked = takeStatement();
    if (picked) mutate({ picked });
    else if (params.media) mutate({ media: params.media });
    // Straight to the file: that is what the person came to do.
    else mutate(null);
  }, [mutate, params.media]);

  if (open.data?.kind === "ask") return <ImportStatementScreen />;
  if (open.data?.kind === "read")
    return (
      <Found
        key={open.data.name}
        found={open.data}
        onAnother={() => open.reset()}
      />
    );
  const reading = open.isPending && name !== "";
  return (
    <ScreenShell route="/banking" title="Add a bank statement">
      {reading ? (
        <View style={{ gap: 12 }}>
          <NText variant="body">{`Reading ${name}`}</NText>
          <RowsSkeleton label={`Reading ${name}`} rows={5} />
        </View>
      ) : (
        <>
          {open.error ? (
            <Notice tone="danger" title="That didn’t work">
              {queryError(open.error)}
            </Notice>
          ) : null}
          {open.data?.kind === "none" ? (
            <Notice
              tone="warning"
              title="No payments found"
              action={
                <Button
                  variant="secondary"
                  size="sm"
                  onPress={() => router.push("/money/documents/new" as never)}
                >
                  It’s a bill or receipt
                </Button>
              }
            >
              {`${open.data.name} doesn’t look like a bank statement.`}
            </Notice>
          ) : null}
          <EmptyState
            illustration="documents"
            title="Add your statement"
            body="PDF, photo, Excel or CSV, as your bank gives it"
            action={
              <Button size="lg" icon="upload" onPress={() => mutate(null)}>
                {open.data || open.error
                  ? "Choose another file"
                  : "Choose the file"}
              </Button>
            }
          />
        </>
      )}
      {source.sheet}
    </ScreenShell>
  );
}

function Found({
  found,
  onAnother,
}: {
  found: Extract<Opened, { kind: "read" }>;
  onAnother: () => void;
}): React.JSX.Element {
  const { reading } = found;
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const can = useCan();
  const accounts = useQuery({
    queryKey: [...workspaceKeys.banking(tenant), "known-accounts"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => knownAccounts({ signal }),
  });
  const [picked, setPicked] = useState<string | null>(null);
  const openKey = useEntryKey("bank-account");
  const currency = reading.currency || "INR";
  const usable = (accounts.data ?? []).filter((a) => a.currency === currency);
  const suggested = accountFor(reading, usable, can("banking.account.open"));
  const chosen = picked ?? suggested;
  // Asked for only when the statement does not print the account's number.
  const [typed, setTyped] = useState("");
  const last4 = reading.accountLast4 || typed;
  const newName = [reading.bank || "Bank account", last4]
    .filter(Boolean)
    .join(" ");

  const add = useMutation({
    mutationFn: async () => {
      const bookId = book.data;
      if (!bookId) throw new Error("Your books are still loading. Try again.");
      let account = usable.find((a) => a.bank_account_id === chosen);
      if (!account) {
        const made = await openBankAccount(
          {
            display_name: newName,
            institution: reading.bank,
            currency,
            last_digits: last4,
            ledger_account_id: await placeFor(
              { name: newName, currency },
              bookId,
            ),
          },
          openKey.key(),
        );
        const id = (made as { bank_account_id?: unknown }).bank_account_id;
        // The account is there now, whatever happens to the payments.
        const now = await knownAccounts();
        await client.invalidateQueries({
          queryKey: workspaceKeys.banking(tenant),
        });
        account =
          now.find((a) => a.bank_account_id === id) ??
          now.find((a) => a.display_name === newName);
        if (!account) throw new Error("The bank account was not added.");
        setPicked(account.bank_account_id);
      }
      // One opened without a place in the books gets it now, or nothing on the
      // statement could be sorted.
      await bankPlace(account.bank_account_id, bookId);
      const done = await addPayments({
        name: found.name,
        reading,
        mediaId: found.mediaId,
        account,
        bookId,
      });
      return { ...done, account };
    },
    onSuccess: async ({ added, already, account }) => {
      await client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
      toast.success(
        added === 0
          ? "These payments were already added"
          : `${counted(added)} added${already ? `, ${already} already there` : ""}`,
      );
      router.replace(
        `/banking/review?bank_account_id=${account.bank_account_id}` as never,
      );
    },
    onError: (error) => openKey.settle(error),
  });

  const totals = readingTotals(reading);
  const first = reading.payments[0]!;
  const last = reading.payments.at(-1)!;
  const wrong = reading.payments.filter((p) => !p.proven).length;
  const rows = (from: number, to?: number) =>
    reading.payments
      .slice(from, to)
      .map((payment, at) => (
        <ListRow
          key={from + at}
          icon={payment.direction === "IN" ? "money-in" : "money-out"}
          title={payment.payee}
          subtitle={shortDate(payment.date)}
          status={
            payment.proven ? undefined : { label: "Check", tone: "warning" }
          }
          amount={`${payment.direction === "IN" ? "+" : "−"}${formatAmount(payment.amount, currency)}`}
        />
      ));
  return (
    <Wizard
      title="Add a bank statement"
      steps={[
        {
          key: "found",
          title: `${counted(reading.payments.length)} found`,
          ready:
            !accounts.isLoading &&
            chosen !== null &&
            (chosen !== NEW || last4.length === 4),
          content: (
            <>
              <NText variant="body" color={colors.textSecondary}>
                {`${shortDate(first.date)} to ${shortDate(last.date)}`}
              </NText>
              <View style={styles.totals}>
                {(
                  [
                    ["Money in", totals.moneyIn],
                    ["Money out", totals.moneyOut],
                  ] as const
                ).map(([label, amount]) => (
                  <View
                    key={label}
                    style={[
                      styles.total,
                      {
                        backgroundColor: colors.surfacePrimary,
                        borderColor: colors.borderDefault,
                      },
                    ]}
                  >
                    <NText variant="small" color={colors.textSecondary}>
                      {label}
                    </NText>
                    <MoneyText
                      variant="heading"
                      amount={formatAmount(amount, currency)}
                      color={colors.textPrimary}
                      adjustsFontSizeToFit
                      numberOfLines={1}
                    />
                  </View>
                ))}
              </View>
              {reading.addsUp ? (
                <View style={styles.proof}>
                  <NIcon
                    name="success"
                    size={20}
                    color={colors.positiveDefault}
                  />
                  <NText variant="body" color={colors.textPrimary}>
                    Every balance adds up
                  </NText>
                </View>
              ) : (
                <Notice tone="warning" title="Check these before you add them">
                  {[
                    wrong
                      ? `${wrong === 1 ? "1 payment doesn’t" : `${wrong} payments don’t`} follow from the balance before.`
                      : null,
                    reading.unread
                      ? `${reading.unread === 1 ? "1 line" : `${reading.unread} lines`} couldn’t be read.`
                      : null,
                    reading.closingBalance
                      ? null
                      : "The statement has no balances to check against.",
                  ]
                    .filter(Boolean)
                    .join(" ")}
                </Notice>
              )}
              {accounts.isLoading ? (
                <RowsSkeleton label="Loading your bank accounts" rows={1} />
              ) : (
                <View style={{ gap: 8 }}>
                  <NText variant="label" color={colors.textSecondary}>
                    Which account is it?
                  </NText>
                  <Choices
                    value={chosen}
                    onChange={setPicked}
                    disabled={add.isPending}
                    options={[
                      ...usable.map((account) => ({
                        value: account.bank_account_id,
                        label: account.display_name,
                        detail: account.last4
                          ? `Ends in ${account.last4}`
                          : undefined,
                        icon: "bank" as const,
                      })),
                      // Its own account is there already: a second one with the
                      // same number would only split its payments.
                      ...(can("banking.account.open") &&
                      !usable.some((a) => a.last4 !== "" && a.last4 === last4)
                        ? [
                            {
                              value: NEW,
                              label: newName,
                              detail: "Add as a new account",
                              icon: "plus" as const,
                            },
                          ]
                        : []),
                    ]}
                  />
                  {chosen === NEW && !reading.accountLast4 ? (
                    <FormField label="Last four digits of the account">
                      <TextField
                        accessibilityLabel="Last four digits of the account"
                        keyboardType="number-pad"
                        value={typed}
                        onChangeText={(text) =>
                          setTyped(text.replace(/\D/g, "").slice(-4))
                        }
                      />
                    </FormField>
                  ) : null}
                </View>
              )}
              <Card style={{ paddingVertical: 4 }}>
                {rows(0, FIRST)}
                {reading.payments.length > FIRST ? (
                  <Disclosure
                    label={`See all ${reading.payments.length}`}
                    defaultOpen={false}
                  >
                    {rows(FIRST)}
                  </Disclosure>
                ) : null}
              </Card>
            </>
          ),
        },
      ]}
      pending={add.isPending}
      error={add.error ? queryError(add.error) : null}
      finish={{
        label: `Add ${counted(reading.payments.length)}`,
        onPress: () => add.mutate(),
      }}
      onExit={onAnother}
    />
  );
}

const counted = (n: number) => (n === 1 ? "1 payment" : `${n} payments`);

/** The account the statement's own digits name; else the only one there is,
 * unless its digits say it is another. */
export function accountFor(
  reading: Pick<StatementReading, "accountLast4">,
  accounts: readonly KnownAccount[],
  mayOpen: boolean,
): string | null {
  const same = accounts.find(
    (account) =>
      reading.accountLast4 !== "" && account.last4 === reading.accountLast4,
  );
  if (same) return same.bank_account_id;
  const only = accounts.length === 1 ? accounts[0]! : null;
  if (only && (!only.last4 || reading.accountLast4 === ""))
    return only.bank_account_id;
  return mayOpen ? NEW : (only?.bank_account_id ?? null);
}

const styles = StyleSheet.create({
  totals: { flexDirection: "row", gap: 12 },
  total: {
    flex: 1,
    padding: 16,
    gap: 4,
    borderWidth: 1,
    borderRadius: radius.card,
  },
  proof: { flexDirection: "row", alignItems: "center", gap: 10 },
});
