//! One quote. A draft can be issued, edited or discarded; an issued quote is
//! converted into one draft invoice. A quote posts nothing.

import React from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import { formatMoney } from "@finops/api-client";
import {
  ErrorState,
  NativeButton,
  NativeForm,
  NativeHost,
  NativeRow,
  NativeSection,
  Notice,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import {
  convertQuote,
  getQuoteConversion,
  SalesRefused,
} from "../../lib/sales";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import {
  discardInvoiceDraft,
  getDocumentHeader,
  issueInvoice,
  listCommercialContacts,
  listDocumentLines,
  receiptError,
  receiptSucceeded,
} from "../money/api";
import { documentRef, todayIsoDate } from "../money/model";
import { LaneLoading, partyName } from "../money/shared";
import { confirmFirst, useSalesCommand } from "./parts";

export function QuoteScreen(): React.JSX.Element {
  const headerId = useLocalSearchParams<{ id: string }>().id ?? "";
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const document = workspaceKeys.moneyDocument(headerId, tenant);

  const headerQuery = useQuery({
    queryKey: [...document, "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const header = headerQuery.data;
  const linesQuery = useQuery({
    queryKey: [...document, "lines"],
    staleTime: stale.feed,
    enabled: header != null,
    queryFn: ({ signal }) => listDocumentLines(headerId, { signal }),
  });
  const conversion = useQuery({
    queryKey: [...document, "conversion"],
    staleTime: stale.feed,
    enabled: header?.status === "ISSUED",
    queryFn: ({ signal }) => getQuoteConversion(headerId, { signal }),
  });
  const contacts = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const refresh = () => invalidateMoneyInWrites(client, tenant);

  const issue = useSalesCommand({
    prefix: "quote-issue",
    run: async () => {
      const result = await issueInvoice(tenant, {
        header_id: headerId,
        expected_version: header?.row_version ?? 0,
        book_id: header?.book_id ?? "",
        accounting_date: todayIsoDate(),
        issue_date: todayIsoDate(),
      });
      if (!receiptSucceeded(result))
        throw new SalesRefused(receiptError(result));
    },
    fallback: "The quote could not be issued.",
    success: "Quote issued",
    onDone: refresh,
  });
  const discard = useSalesCommand({
    prefix: "quote-discard",
    run: async () => {
      const result = await discardInvoiceDraft(
        tenant,
        headerId,
        header?.row_version ?? 0,
        header?.book_id ?? null,
      );
      if (!receiptSucceeded(result))
        throw new SalesRefused(receiptError(result));
    },
    fallback: "The draft could not be discarded.",
    success: "Draft discarded",
    onDone: () => {
      router.replace("/sales/quotes" as never);
      return refresh();
    },
  });
  const convert = useSalesCommand({
    prefix: "quote-convert",
    run: (key) => convertQuote(headerId, key, header?.book_id ?? null),
    fallback: "The quote could not be converted. Nothing was recorded.",
    success: "Draft invoice created",
    onDone: async (invoiceId) => {
      await refresh();
      if (invoiceId) router.push(`/money/invoices/${invoiceId}` as never);
    },
  });

  if (headerQuery.isPending) {
    return (
      <ScreenShell title="Quote">
        <LaneLoading />
      </ScreenShell>
    );
  }
  if (headerQuery.isError || !header) {
    return (
      <ScreenShell title="Quote">
        <ErrorState
          title="Quote unavailable"
          body={
            headerQuery.error
              ? queryError(headerQuery.error)
              : "This quote doesn’t exist."
          }
          onRetry={() => void headerQuery.refetch()}
        />
      </ScreenShell>
    );
  }

  const draft = header.status === "DRAFT";
  const issued = header.status === "ISSUED";
  const status = draft ? "Draft" : issued ? "Issued" : "Void";
  const commands = [issue, discard, convert];
  const busy = commands.some((c) => c.pending);
  const error = commands.find((c) => c.error)?.error;
  const start = (command: (typeof commands)[number]) => {
    commands.forEach((c) => c.clear());
    command.start();
  };
  const customer = partyName(contacts.data, header.party_id);

  return (
    <ScreenShell
      title={documentRef(header)}
      scroll={false}
      bleed
      headerActions={[
        {
          icon: "refresh",
          label: "Refresh",
          onPress: () => void refresh(),
        },
      ]}
    >
      {error ? (
        <View style={{ paddingHorizontal: 16 }}>
          <Notice tone="warning">{error}</Notice>
        </View>
      ) : null}
      <NativeHost>
        <NativeForm>
          <NativeSection title="Quote">
            <NativeRow title="Status" value={status} />
            <NativeRow
              title="Customer"
              value={customer}
              onPress={
                header.party_id
                  ? () =>
                      router.push(
                        `/contacts/${encodeURIComponent(header.party_id!)}` as never,
                      )
                  : undefined
              }
            />
            {header.issue_date ? (
              <NativeRow title="Issued" value={shortDate(header.issue_date)} />
            ) : null}
            {header.due_date ? (
              <NativeRow title="Due" value={shortDate(header.due_date)} />
            ) : null}
            {header.memo ? (
              <NativeRow title="Memo" subtitle={header.memo} />
            ) : null}
            {/* A draft's header totals are zero until it is issued. */}
            {draft ? null : (
              <>
                <NativeRow
                  title="Net"
                  amount={formatMoney(header.net_total, header.currency)}
                />
                <NativeRow
                  title="Tax"
                  amount={formatMoney(header.tax_total, header.currency)}
                />
                <NativeRow
                  title="Total"
                  amount={formatMoney(header.gross_total, header.currency)}
                />
              </>
            )}
          </NativeSection>

          {draft ? (
            <NativeSection>
              <NativeButton
                label="Issue quote"
                disabled={busy}
                onPress={() =>
                  confirmFirst(
                    "Issue this quote? It can no longer be edited.",
                    "Issue quote",
                    () => start(issue),
                  )
                }
              />
              <NativeButton
                label="Edit"
                variant="secondary"
                disabled={busy}
                onPress={() =>
                  router.push(`/sales/quotes/new?headerId=${headerId}` as never)
                }
              />
              <NativeButton
                label="Discard"
                variant="plain"
                disabled={busy}
                onPress={() =>
                  confirmFirst(
                    "Permanently discard this draft?",
                    "Discard draft",
                    () => start(discard),
                    { keep: "Keep draft", destructive: true },
                  )
                }
              />
            </NativeSection>
          ) : issued ? (
            <NativeSection>
              {conversion.data ? (
                <NativeRow
                  title="Converted to an invoice"
                  value="Open invoice"
                  onPress={() =>
                    router.push(
                      `/money/invoices/${conversion.data!.invoice_header_id}` as never,
                    )
                  }
                />
              ) : conversion.isError ? (
                <NativeRow
                  title="Couldn’t check for an invoice"
                  value="Try again"
                  onPress={() => void conversion.refetch()}
                />
              ) : conversion.isPending ? (
                <NativeRow title="Loading" />
              ) : (
                <NativeButton
                  label="Convert to invoice"
                  disabled={busy}
                  onPress={() =>
                    confirmFirst(
                      "Convert this quote into a draft invoice?",
                      "Convert",
                      () => start(convert),
                    )
                  }
                />
              )}
            </NativeSection>
          ) : null}

          <NativeSection title="Lines">
            {linesQuery.isPending ? (
              <NativeRow title="Loading" />
            ) : linesQuery.isError ? (
              <NativeRow
                title="Couldn’t load the lines"
                value="Try again"
                onPress={() => void linesQuery.refetch()}
              />
            ) : linesQuery.data.length === 0 ? (
              <NativeRow title="No lines" />
            ) : (
              linesQuery.data.map((line) => (
                <NativeRow
                  key={line.line_id}
                  title={line.description}
                  subtitle={`${line.quantity} × ${formatMoney(line.unit_price, header.currency)}`}
                  amount={formatMoney(line.gross_amount, header.currency)}
                />
              ))
            )}
          </NativeSection>
        </NativeForm>
      </NativeHost>
    </ScreenShell>
  );
}
