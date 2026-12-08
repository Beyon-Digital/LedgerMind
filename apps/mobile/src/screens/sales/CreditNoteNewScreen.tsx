//! A credit note is raised against the invoice it corrects, for all of it: pick
//! the invoice, say why, and the server mirrors the invoice's own lines.

import React, { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import { formatMoney } from "@finops/api-client";
import {
  Button,
  CompletionHero,
  EmptyState,
  ErrorState,
  FormField,
  Notice,
  TextField,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { usePrimaryBook } from "../../lib/finance";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { creditInvoice, listCreditableInvoices } from "../../lib/sales";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { getDocumentHeader } from "../money/api";
import { documentRef, todayIsoDate } from "../money/model";
import { LaneLoading } from "../money/shared";
import { confirmFirst, useSalesCommand } from "./parts";

const REASON_MAX = 255;

export function CreditNoteNewScreen(): React.JSX.Element {
  const params = useLocalSearchParams<{ invoice?: string }>();
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const client = useQueryClient();
  const [invoiceId, setInvoiceId] = useState(params.invoice ?? "");
  const [reason, setReason] = useState("");
  const [date, setDate] = useState(() => todayIsoDate());
  const [touched, setTouched] = useState(false);
  const [issued, setIssued] = useState<{
    headerId: string;
    number: string;
  } | null>(null);

  const invoices = useQuery({
    queryKey: [...workspaceKeys.moneyIn(tenant), "creditable", bookId],
    staleTime: stale.feed,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => listCreditableInvoices(bookId, { signal }),
  });
  // The version and book the command needs come from the invoice itself.
  const header = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(invoiceId, tenant), "header"],
    staleTime: stale.feed,
    enabled: invoiceId !== "",
    queryFn: ({ signal }) => getDocumentHeader(invoiceId, { signal }),
  });

  const trimmed = reason.trim();
  const reasonError = !trimmed
    ? "Say why you are crediting this invoice."
    : trimmed.length > REASON_MAX
      ? `Keep the reason to ${REASON_MAX} characters or fewer.`
      : undefined;

  const credit = useSalesCommand({
    prefix: "invoice-credit",
    run: (key) =>
      creditInvoice(
        header.data!,
        { reason: trimmed, accounting_date: date },
        key,
      ),
    fallback: "The credit note was not issued. Nothing was recorded.",
    onDone: (result) => {
      setIssued(result);
      return invalidateMoneyInWrites(client, tenant);
    },
  });

  const target = header.data;
  const submit = () => {
    setTouched(true);
    credit.clear();
    if (!target || reasonError) return;
    confirmFirst(
      `Issue a credit note for invoice ${documentRef(target)}? This can’t be undone.`,
      "Issue credit note",
      credit.start,
    );
  };

  if (issued) {
    return (
      <ScreenShell title="Credit note">
        <CompletionHero
          title={`Credit note ${issued.number} issued`.replace("  ", " ")}
          detail={target ? `For invoice ${documentRef(target)}` : undefined}
          primaryAction={
            issued.headerId ? (
              <Button
                onPress={() =>
                  router.replace(`/money/invoices/${issued.headerId}` as never)
                }
              >
                View credit note
              </Button>
            ) : undefined
          }
          secondaryAction={
            <Button
              variant="ghost"
              onPress={() => router.replace("/sales/credit-notes" as never)}
            >
              All credit notes
            </Button>
          }
        />
      </ScreenShell>
    );
  }

  const loadError = book.error ?? invoices.error;
  const options = (invoices.data ?? []).map((doc) => ({
    value: doc.header_id,
    label: `${doc.document_number ?? doc.temporary_ref} · ${doc.party_name ?? ""}`,
    subtitle: formatMoney(doc.gross_total, doc.currency),
  }));
  // Opened from an invoice the list has not reached.
  if (target && !options.some((o) => o.value === target.header_id)) {
    options.unshift({
      value: target.header_id,
      label: documentRef(target),
      subtitle: formatMoney(target.gross_total, target.currency),
    });
  }

  return (
    <ScreenShell title="New credit note">
      {loadError ? (
        <ErrorState
          title="Couldn’t load invoices"
          body={queryError(loadError)}
          onRetry={() => {
            void book.refetch();
            void invoices.refetch();
          }}
        />
      ) : invoices.isPending ? (
        <LaneLoading />
      ) : options.length === 0 && !invoiceId ? (
        <EmptyState icon="document" title="No issued invoices" />
      ) : (
        <>
          <FormField label="Invoice to credit">
            <SearchPicker
              label="Invoice to credit"
              value={invoiceId}
              placeholder="Choose an invoice"
              options={options}
              onChange={(next) => {
                setInvoiceId(next);
                credit.clear();
              }}
            />
          </FormField>
          {header.isError ? (
            <ErrorState
              title="Couldn’t load that invoice"
              body={queryError(header.error)}
              onRetry={() => void header.refetch()}
            />
          ) : null}
          <FormField label="Reason">
            <TextField
              value={reason}
              onChangeText={setReason}
              accessibilityLabel="Reason"
              invalid={touched && !!reasonError}
              multiline
            />
          </FormField>
          {touched && reasonError ? (
            <Notice tone="warning">{reasonError}</Notice>
          ) : null}
          <FormField label="Accounting date">
            <DateField value={date} onChange={setDate} />
          </FormField>
          {touched && !invoiceId ? (
            <Notice tone="warning">Choose an invoice.</Notice>
          ) : null}
          {credit.error ? <Notice tone="warning">{credit.error}</Notice> : null}
          <Button
            block
            loading={credit.pending}
            disabled={invoiceId !== "" && !target}
            onPress={submit}
          >
            Issue credit note
          </Button>
        </>
      )}
    </ScreenShell>
  );
}
