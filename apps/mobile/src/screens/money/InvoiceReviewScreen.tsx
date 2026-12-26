//! `screen.invoice-review` — the decision checkpoint (native): render the
//! stored draft (header + server-computed line columns) and what the books
//! settled for each line's tax, then `commercial.document.issue` →
//! `invoice-issued`. An unresolved line shows its candidates, and picking one
//! sends `commercial.document.update` (a manual choice, no reason). Any other
//! tax refusal is explained in words with a pointer to the web app. Same
//! contract gap as web: stored line columns stand in for totals and the notice
//! says they land at issue.

import React, { useMemo, useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { Redirect, useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  DataCard,
  ErrorState,
  NText,
  useTheme,
  Beside,
} from "@finops/ui-native";

import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import {
  discardInvoiceDraft,
  getDocumentHeader,
  getDraftTaxPreview,
  issueInvoice,
  listCommercialContacts,
  listDocumentLines,
  receiptError,
  receiptSucceeded,
  saveLineTaxChoice,
} from "./api";
import { LineTaxCard } from "./LineTaxCard";
import {
  failureNotice,
  taxView,
  type FailureNotice,
  type LineTaxRow,
} from "./lineTaxView";
import { documentRef, documentWords, todayIsoDate } from "./model";
import {
  DecisionBar,
  Fact,
  LaneLoading,
  LaneNotice,
  Money,
  partyName,
} from "./shared";

export function InvoiceReviewScreen(): React.JSX.Element {
  const params = useLocalSearchParams<{ headerId: string }>();
  const headerId = params.headerId ?? "";
  const router = useRouter();
  const tenant = useActiveTenant();
  const { colors } = useTheme();
  const [error, setError] = useState<FailureNotice | null>(null);
  const [savingLineId, setSavingLineId] = useState<string | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const queryClient = useQueryClient();

  const headerQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const linesQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "lines"],
    staleTime: stale.feed,
    enabled: headerQuery.data != null,
    queryFn: ({ signal }) => listDocumentLines(headerId, { signal }),
  });
  const taxQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "tax"],
    staleTime: stale.feed,
    enabled: headerQuery.data != null && headerQuery.data.status === "DRAFT",
    queryFn: ({ signal }) => getDraftTaxPreview(headerId, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const header = headerQuery.data;
  const words = documentWords(header?.kind);
  const isInvoice = words.noun === "invoice";
  const lines = linesQuery.data ?? [];
  const preview = taxQuery.data ?? null;
  const tax = useMemo(
    () =>
      preview
        ? taxView(linesQuery.data ?? [], preview, header?.currency)
        : null,
    [preview, linesQuery.data, header?.currency],
  );
  const refreshing =
    headerQuery.isFetching || linesQuery.isFetching || taxQuery.isFetching;

  const issue = useMutation({
    mutationFn: () =>
      issueInvoice(tenant, {
        header_id: headerId,
        expected_version: header?.row_version ?? 0,
        book_id: header?.book_id ?? "",
        accounting_date: todayIsoDate(),
        issue_date: todayIsoDate(),
      }),
    onSettled: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const discard = useMutation({
    mutationFn: () =>
      discardInvoiceDraft(
        tenant,
        headerId,
        header?.row_version ?? 0,
        header?.book_id ?? null,
      ),
    onSettled: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const saveChoice = useMutation({
    mutationFn: (pick: { row: LineTaxRow; code: string }) =>
      saveLineTaxChoice(
        tenant,
        {
          header_id: headerId,
          expected_version: header?.row_version ?? 0,
          lines,
          preview: preview as NonNullable<typeof preview>,
          ordinal: pick.row.ordinal,
          code: pick.code,
        },
        header?.book_id ?? null,
      ),
    onSettled: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const onIssue = async () => {
    setError(null);
    try {
      const result = await issue.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError(failureNotice(receiptError(result), preview));
        return;
      }
      // The "issued" moment is the invoice's; other kinds open their record.
      router.push(
        `/money/invoices/${headerId}${isInvoice ? "/issued" : ""}` as never,
      );
    } catch (reason) {
      setError(failureNotice(queryError(reason), preview));
    }
  };

  const onChoose = async (row: LineTaxRow, code: string) => {
    if (!preview) return;
    setError(null);
    setSavingLineId(row.lineId);
    try {
      const result = await saveChoice.mutateAsync({ row, code });
      if (!receiptSucceeded(result)) {
        setError(failureNotice(receiptError(result), preview));
      }
    } catch (reason) {
      setError(failureNotice(queryError(reason), preview));
    } finally {
      setSavingLineId(null);
    }
  };

  const onDiscard = async () => {
    setError(null);
    try {
      const result = await discard.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError({ sentence: receiptError(result), hint: null, tax: false });
        return;
      }
      router.push(words.list as never);
    } catch (reason) {
      setError({ sentence: queryError(reason), hint: null, tax: false });
    }
  };

  if (headerQuery.isLoading) {
    return (
      <ScreenShell route="/money/incoming" title="Review invoice">
        <LaneLoading />
      </ScreenShell>
    );
  }
  if (headerQuery.isError) {
    return (
      <ScreenShell route="/money/incoming" title="Review invoice">
        <ErrorState
          title="Draft unavailable"
          body={queryError(headerQuery.error)}
          onRetry={() => void headerQuery.refetch()}
        />
      </ScreenShell>
    );
  }
  if (!header) {
    return (
      <ScreenShell route="/money/incoming" title="Review invoice">
        <ErrorState
          title="Not found"
          body="This draft doesn't exist (or was discarded)."
        />
      </ScreenShell>
    );
  }
  // In its place, so Back doesn't come here and be sent on again.
  if (header.status !== "DRAFT")
    return <Redirect href={`/money/invoices/${headerId}` as never} />;

  const hasTotals = !(
    header.gross_total === "0.0000" &&
    lines.every((l) => l.gross_amount === "0.0000")
  );

  return (
    <ScreenShell
      route="/money/incoming"
      title={`Review ${words.noun}`}
      scroll={false}
    >
      <View style={{ flex: 1 }}>
        <ScrollView contentContainerStyle={styles.body}>
          <NText variant="small" color={colors.textTertiary}>
            {documentRef(header)} — confirm the details before it goes to the
            customer.
          </NText>

          <DataCard
            icon="document"
            title={documentRef(header)}
            subtitle={partyName(contactsQuery.data, header.party_id)}
          >
            <View style={styles.facts}>
              <Fact label="Customer">
                {partyName(contactsQuery.data, header.party_id)}
              </Fact>
              <Fact label="Currency">{header.currency}</Fact>
              <Fact label="Due date">
                {header.due_date ? shortDate(header.due_date) : "On receipt"}
              </Fact>
              {header.memo ? <Fact label="Memo">{header.memo}</Fact> : null}
            </View>
          </DataCard>

          <DataCard
            icon="tasks"
            title="Lines"
            subtitle={
              linesQuery.isLoading
                ? "Loading…"
                : hasTotals
                  ? "Stored amounts"
                  : "Amounts are calculated and stored when the draft saves"
            }
            loading={linesQuery.isLoading}
            error={
              linesQuery.error
                ? { message: queryError(linesQuery.error) }
                : null
            }
            onRetry={() => void linesQuery.refetch()}
            empty={{
              title: "No lines",
              body: "A draft needs at least one line — go back and add one.",
            }}
          >
            {lines.map((line) => (
              <Beside
                key={line.line_id}
                align="center"
                style={styles.lineRow}
                end={
                  <Money
                    amount={line.gross_amount || line.extended}
                    currency={header.currency}
                    variant="smallMedium"
                  />
                }
              >
                <NText
                  variant="smallMedium"
                  color={colors.textPrimary}
                  numberOfLines={2}
                >
                  {line.description}
                </NText>
                <NText variant="small" color={colors.textTertiary}>
                  {`Quantity ${line.quantity}`}
                </NText>
              </Beside>
            ))}
          </DataCard>

          <LineTaxCard
            view={tax}
            currency={header.currency}
            loading={taxQuery.isLoading}
            error={taxQuery.error ? queryError(taxQuery.error) : null}
            onRetry={() => void taxQuery.refetch()}
            savingLineId={savingLineId}
            disabled={refreshing}
            onSave={(row, code) => void onChoose(row, code)}
          />

          {hasTotals ? (
            <DataCard icon="accounting" title="Totals">
              <View style={styles.facts}>
                <Fact label="Net">
                  <Money amount={header.net_total} currency={header.currency} />
                </Fact>
                <Fact label="Tax">
                  <Money amount={header.tax_total} currency={header.currency} />
                </Fact>
                <Fact label="Total due">
                  <Money
                    amount={header.gross_total}
                    currency={header.currency}
                    variant="heading"
                  />
                </Fact>
              </View>
            </DataCard>
          ) : (
            <LaneNotice>
              Totals are computed when the invoice is issued — the review shows
              the stored line inputs exactly as saved.
            </LaneNotice>
          )}

          {error ? (
            <LaneNotice tone="warning">
              {error.hint ? `${error.sentence} ${error.hint}` : error.sentence}
            </LaneNotice>
          ) : null}

          {confirmDiscard ? (
            <LaneNotice tone="warning">
              Discard this draft? It can't be recovered — this is permanent.
            </LaneNotice>
          ) : null}
          {confirmDiscard ? (
            <View style={{ flexDirection: "row", gap: 10 }}>
              <Button
                variant="secondary"
                size="sm"
                style={{ flex: 1 }}
                onPress={() => setConfirmDiscard(false)}
              >
                Keep draft
              </Button>
              <Button
                variant="danger"
                size="sm"
                style={{ flex: 1 }}
                onPress={() => void onDiscard()}
                loading={discard.isPending}
              >
                Discard
              </Button>
            </View>
          ) : null}
        </ScrollView>

        <DecisionBar
          note={
            isInvoice
              ? "Issuing assigns the invoice number, posts revenue, and records the amount owed to you."
              : undefined
          }
        >
          <Button
            variant="ghost"
            onPress={() =>
              router.push(`/money/invoices/${headerId}/edit` as never)
            }
          >
            Edit
          </Button>
          <Button
            variant="secondary"
            onPress={() => setConfirmDiscard(true)}
            disabled={confirmDiscard}
          >
            Discard
          </Button>
          <Button
            icon="check"
            style={{ flex: 1 }}
            onPress={() => void onIssue()}
            loading={issue.isPending}
            disabled={refreshing || savingLineId !== null}
          >
            Issue {words.noun}
          </Button>
        </DecisionBar>
      </View>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  body: { paddingBottom: 20, gap: 14 },
  facts: { flexDirection: "row", flexWrap: "wrap" },
  lineRow: { paddingVertical: 6 },
});
