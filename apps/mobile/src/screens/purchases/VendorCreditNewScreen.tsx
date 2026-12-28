//! A new vendor credit, raised against the bill it corrects (as a credit note is
//! raised against its invoice): choose the posted bill, say why, check, and the
//! whole bill is credited in one command. The amount shown is the bill's own.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import {
  Button,
  EmptyState,
  ErrorState,
  Kv,
  Notice,
  TextField,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { Wizard, WizardReview } from "../../components/wizard";
import { usePrimaryBook } from "../../lib/finance";
import { getCapabilityScope } from "../../lib/preferences";
import {
  createVendorCredit,
  isRefusal,
  listCreditableBills,
  purchaseKeys,
} from "../../lib/purchases";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { getDocumentHeader } from "../money/api";
import { todayIsoDate } from "../money/model";
import { confirm, Field, Loading } from "./shared";
import { useEntryKey } from "../../lib/attempt-key";

const REASON_MAX = 255;

export function VendorCreditNewScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [step, setStep] = useState("bill");
  const [billId, setBillId] = useState("");
  const [reason, setReason] = useState("");
  const [date, setDate] = useState(() => todayIsoDate());
  const attempt = useEntryKey("vendor-credit");

  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
  });
  const bills = useQuery({
    queryKey: [...purchaseKeys.moneyOut(tenant), "creditable", bookId],
    staleTime: stale.feed,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => listCreditableBills(bookId, { signal }),
  });
  const header = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(billId, tenant), "header"],
    staleTime: stale.feed,
    enabled: billId !== "",
    queryFn: ({ signal }) => getDocumentHeader(billId, { signal }),
  });

  const bill = (bills.data ?? []).find((row) => row.header_id === billId);
  const target = header.data;
  const valid = !!bill && !!target?.book_id && !!reason.trim() && !!date;

  const save = useMutation({
    meta: { success: "Vendor credit added" },
    mutationFn: () => {
      const input = {
        billHeaderId: billId,
        expectedVersion: target!.row_version,
        bookId: target!.book_id!,
        reason: reason.trim(),
        accountingDate: date,
      };
      return createVendorCredit(input, attempt.key());
    },
    onSuccess: async () => {
      attempt.settle();
      await Promise.all([
        client.invalidateQueries({
          queryKey: purchaseKeys.moneyOut(tenant),
        }),
        client.invalidateQueries({
          queryKey: workspaceKeys.moneyDocument(billId, tenant),
        }),
        invalidateLedgerWrites(client, tenant),
      ]);
      router.replace("/purchases/vendor-credits" as never);
    },
    onError: (error) => {
      attempt.settle(error);
      void header.refetch();
    },
  });

  const title = "New vendor credit";
  if (scope.isLoading || bills.isLoading || book.isLoading) {
    return (
      <ScreenShell title={title}>
        <Loading />
      </ScreenShell>
    );
  }
  if (scope.error || bills.error) {
    return (
      <ScreenShell title={title}>
        <ErrorState
          title="Couldn’t load bills"
          body={queryError(scope.error ?? bills.error)}
          onRetry={() => {
            void scope.refetch();
            void bills.refetch();
          }}
        />
      </ScreenShell>
    );
  }
  if (!scope.data?.granted_capabilities.includes("bill:approve")) {
    return (
      <ScreenShell title={title}>
        <EmptyState icon="shield" title="Your role can’t add vendor credits" />
      </ScreenShell>
    );
  }
  if ((bills.data ?? []).length === 0) {
    return (
      <ScreenShell title={title}>
        <EmptyState icon="receipt" title="No posted bills to credit" />
      </ScreenShell>
    );
  }

  const amount = bill ? formatMoney(bill.gross_total, bill.currency) : null;
  const billName = bill
    ? [bill.document_number ?? bill.temporary_ref, bill.party_name]
        .filter(Boolean)
        .join(" · ")
    : null;
  // A lost answer: the credit may be in the books.
  const unknown = save.isError && !isRefusal(save.error);

  return (
    <Wizard
      title={title}
      step={step}
      onStep={(next) => {
        // Going on means a refusal was dealt with.
        if (next === "review" && save.isError && !unknown) save.reset();
        setStep(next);
      }}
      pending={save.isPending}
      error={save.error ? queryError(save.error) : null}
      errorTone={unknown ? "warning" : "danger"}
      steps={[
        {
          key: "bill",
          title: "Which bill are you crediting?",
          ready: valid,
          content: (
            <View>
              <Field label="Bill to credit">
                <SearchPicker
                  label="Bill to credit"
                  placeholder="Choose a bill"
                  value={billId}
                  options={(bills.data ?? []).map((row) => ({
                    value: row.header_id,
                    label: [
                      row.document_number ?? row.temporary_ref,
                      row.party_name,
                    ]
                      .filter(Boolean)
                      .join(" · "),
                    subtitle: formatMoney(row.gross_total, row.currency),
                  }))}
                  onChange={setBillId}
                />
              </Field>
              {amount ? (
                <Kv
                  label="Credit amount"
                  value={amount}
                  style={{ marginBottom: 14 }}
                />
              ) : null}
              {header.error ? (
                <Notice
                  tone="danger"
                  style={{ marginBottom: 14 }}
                  action={
                    <Button
                      variant="ghost"
                      size="sm"
                      onPress={() => void header.refetch()}
                    >
                      Try again
                    </Button>
                  }
                >
                  {`Couldn’t read the bill. ${queryError(header.error)}`}
                </Notice>
              ) : null}
              <Field label="Reason">
                <TextField
                  accessibilityLabel="Reason"
                  maxLength={REASON_MAX}
                  value={reason}
                  onChangeText={setReason}
                />
              </Field>
              <Field label="Date">
                <DateField value={date} onChange={setDate} />
              </Field>
            </View>
          ),
        },
        {
          key: "review",
          title: "All correct?",
          ready: valid,
          content: (
            <WizardReview
              disabled={save.isPending}
              onEdit={setStep}
              groups={[
                {
                  step: "bill",
                  title: "Vendor credit",
                  rows: [
                    { label: "Bill", value: billName },
                    { label: "Credit amount", value: amount },
                    { label: "Reason", value: reason.trim() },
                    { label: "Date", value: date && shortDate(date) },
                  ],
                },
              ]}
            />
          ),
        },
      ]}
      finish={{
        label: "Add vendor credit",
        onPress: () =>
          confirm(
            `Credit ${formatMoney(bill!.gross_total, bill!.currency)} against this bill?`,
            "Add vendor credit",
            () => save.mutate(),
            "It posts to the books.",
          ),
      }}
    />
  );
}
