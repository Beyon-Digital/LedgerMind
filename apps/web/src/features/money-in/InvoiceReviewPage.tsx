//! `screen.invoice-review` — the decision checkpoint: render the stored
//! draft, show exactly what issuing will freeze (net, tax by component and
//! gross from `commercial/preview_totals`, the server calculator), then
//! `commercial.document.issue` → `invoice-issued`. Nothing is added up here.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useState } from "react";

import { Button, DataCard, ErrorState, PageHeader } from "@finops/ui";
import { Button as ActionButton, InlineError } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { LineTaxSection } from "../suite/LineTaxSection";
import {
  codeWordsOf,
  describeTaxRefusal,
  taxDateLabel,
  type DescribedRefusal,
} from "../suite/lineTax";
import { saveDraftTax, TaxSaveError } from "../suite/lineTaxApi";
import {
  discardInvoiceDraft,
  getDocumentHeader,
  issueInvoice,
  listCommercialContacts,
  listDocumentLines,
  receiptError,
  receiptSucceeded,
} from "./api";
import { documentRef, todayIsoDate } from "./model";
import { InvoiceTotalsPreview, useTotalsPreview } from "./InvoiceTotalsPreview";
import { DecisionBar, LaneLoading, LaneNotice, Money, partyName, StatusPill } from "./shared";

export function InvoiceReviewPage({
  tenant,
  headerId,
}: {
  tenant: string;
  headerId: string;
}): React.JSX.Element {
  const [error, setError] = useState("");
  const [refusal, setRefusal] = useState<DescribedRefusal | null>(null);
  const [taxNotice, setTaxNotice] = useState("");
  const [requestedOrdinal, setRequestedOrdinal] = useState<number | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const queryClient = useQueryClient();
  const clearRequest = useCallback(() => setRequestedOrdinal(null), []);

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
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const header = headerQuery.data;
  const lines = linesQuery.data ?? [];
  const previewQuery = useTotalsPreview(
    tenant,
    headerId,
    header?.row_version ?? 0,
    header?.status === "DRAFT",
  );
  const previewLines = new Map((previewQuery.data?.lines ?? []).map((l) => [l.line_key, l]));

  const issue = useMutation({
    mutationFn: () =>
      issueInvoice(tenant, {
        header_id: headerId,
        expected_version: header?.row_version ?? 0,
        book_id: header?.book_id ?? "",
        accounting_date: todayIsoDate(),
        issue_date: todayIsoDate(),
      }),
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const discard = useMutation({
    mutationFn: () =>
      discardInvoiceDraft(tenant, headerId, header?.row_version ?? 0, header?.book_id ?? null),
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  /** After the draft's tax changed: an earlier refusal is out of date. */
  const refreshDraft = async () => {
    setRefusal(null);
    setTaxNotice("");
    await invalidateMoneyInWrites(queryClient, tenant);
  };

  /** A refusal of the tax rules shows as its sentence with the action that
   * fixes it; any other failure shows as the server worded it. */
  const showFailure = (text: string) => {
    const described = describeTaxRefusal(text, {
      action: "issue",
      codeWords: previewQuery.data ? codeWordsOf(previewQuery.data) : undefined,
    });
    setRefusal(described);
    setError(described ? "" : text);
  };

  const reviewTax = useMutation({
    mutationFn: async (date: string) => {
      await saveDraftTax(
        { headerId, version: header?.row_version ?? 0, bookId: header?.book_id ?? null },
        { tax_date: date },
        { action: "issue" },
      );
      await refreshDraft();
      return date;
    },
    onSuccess: (date) => {
      setRefusal(null);
      setTaxNotice(
        `Tax is now worked out for ${taxDateLabel(date)}. Check each line below, then issue the invoice.`,
      );
    },
    onError: (reason) =>
      setError(reason instanceof TaxSaveError ? reason.message : queryError(reason)),
  });

  const onIssue = async () => {
    setError("");
    setRefusal(null);
    setTaxNotice("");
    try {
      const result = await issue.mutateAsync();
      if (!receiptSucceeded(result)) {
        showFailure(receiptError(result));
        return;
      }
      navigate(`/app/money/invoices/${headerId}/issued`);
    } catch (reason) {
      showFailure(queryError(reason));
    }
  };

  const onDiscard = async () => {
    setError("");
    try {
      const result = await discard.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError(receiptError(result));
        return;
      }
      navigate("/app/money/incoming");
    } catch (reason) {
      setError(queryError(reason));
    }
  };

  if (headerQuery.isLoading) {
    return (
      <div className="lm-page">
        <PageHeader title="Review invoice" subtitle="Loading the draft…" />
        <LaneLoading />
      </div>
    );
  }
  if (headerQuery.isError) {
    return (
      <div className="lm-page">
        <PageHeader title="Review invoice" />
        <ErrorState
          title="Draft unavailable"
          body={queryError(headerQuery.error)}
          onRetry={() => void headerQuery.refetch()}
        />
      </div>
    );
  }
  if (!header) {
    return (
      <div className="lm-page">
        <PageHeader title="Review invoice" />
        <ErrorState title="Not found" body="This draft doesn't exist (or was discarded)." />
      </div>
    );
  }
  if (header.status !== "DRAFT") {
    // Already issued/voided — the review step is moot; send to the detail.
    navigate(`/app/money/invoices/${headerId}`);
    return <div className="lm-page" />;
  }

  return (
    <div className="lm-page">
      <PageHeader
        title="Review invoice"
        subtitle={`${documentRef(header)} — confirm the details before it goes to the customer.`}
        actions={<StatusPill label="Draft" tone="neutral" />}
      />

      <DataCard
        title={documentRef(header)}
        subtitle={partyName(contactsQuery.data, header.party_id)}
      >
        <div className="lm-facts">
          <div>
            <div className="lm-fact-label">Customer</div>
            <div className="lm-fact-value">{partyName(contactsQuery.data, header.party_id)}</div>
          </div>
          <div>
            <div className="lm-fact-label">Currency</div>
            <div className="lm-fact-value">{header.currency}</div>
          </div>
          <div>
            <div className="lm-fact-label">Due date</div>
            <div className="lm-fact-value">
              {header.due_date ? shortDate(header.due_date) : "On receipt"}
            </div>
          </div>
          {header.memo ? (
            <div>
              <div className="lm-fact-label">Memo</div>
              <div className="lm-fact-value">{header.memo}</div>
            </div>
          ) : null}
        </div>
      </DataCard>

      <DataCard
        title="Lines"
        subtitle={linesQuery.isLoading ? "Loading…" : undefined}
        loading={linesQuery.isLoading}
        error={linesQuery.error ? { message: queryError(linesQuery.error) } : null}
        onRetry={() => void linesQuery.refetch()}
        empty={{
          title: "No lines",
          body: "A draft needs at least one line — go back and add one.",
        }}
      >
        <table className="lm-lines">
          <thead>
            <tr>
              <th>Description</th>
              <th className="lm-lines-num">Qty</th>
              <th className="lm-lines-num">Unit price</th>
              <th className="lm-lines-num">Amount</th>
            </tr>
          </thead>
          <tbody>
            {lines.map((line) => (
              <tr key={line.line_id}>
                <td>{line.description}</td>
                <td className="lm-lines-num">{line.quantity}</td>
                <td className="lm-lines-num">
                  <Money amount={line.unit_price} currency={header.currency} variant="body" />
                </td>
                <td className="lm-lines-num">
                  <Money
                    amount={previewLines.get(line.line_id)?.gross}
                    currency={header.currency}
                    variant="body"
                  />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </DataCard>

      <LineTaxSection
        target={{ headerId, version: header.row_version, bookId: header.book_id }}
        currency={header.currency}
        lines={lines}
        query={previewQuery}
        action="issue"
        errorShownElsewhere
        onChanged={refreshDraft}
        requestedOrdinal={requestedOrdinal}
        onRequestHandled={clearRequest}
      />

      <InvoiceTotalsPreview query={previewQuery} currency={header.currency} lines={lines} />

      {refusal ? (
        <InlineError
          message={refusal.sentence}
          action={
            refusal.action?.kind === "choose_code" ? (
              <ActionButton
                size="compact"
                onClick={() =>
                  refusal.action?.kind === "choose_code" &&
                  setRequestedOrdinal(refusal.action.ordinal)
                }
              >
                {refusal.action.label}
              </ActionButton>
            ) : refusal.action?.kind === "review_date" ? (
              <ActionButton
                size="compact"
                disabled={reviewTax.isPending}
                onClick={() =>
                  refusal.action?.kind === "review_date" && reviewTax.mutate(refusal.action.date)
                }
              >
                {refusal.action.label}
              </ActionButton>
            ) : undefined
          }
        />
      ) : null}
      {taxNotice ? (
        <p role="status" className="text-sm text-text-2">
          {taxNotice}
        </p>
      ) : null}
      {error ? <LaneNotice>{error}</LaneNotice> : null}

      {confirmDiscard ? (
        <LaneNotice tone="warning">
          Discard this draft? It can't be recovered — this is permanent.
          <div style={{ display: "flex", gap: 10, marginTop: 8 }}>
            <Button variant="secondary" size="sm" onClick={() => setConfirmDiscard(false)}>
              Keep draft
            </Button>
            <Button
              variant="danger"
              size="sm"
              onClick={() => void onDiscard()}
              loading={discard.isPending}
            >
              Discard
            </Button>
          </div>
        </LaneNotice>
      ) : null}

      <DecisionBar note="Issuing assigns the invoice number, posts revenue, and opens the receivable.">
        <Button variant="ghost" onClick={() => navigate(`/app/money/invoices/${headerId}/edit`)}>
          Edit
        </Button>
        <Button
          variant="secondary"
          onClick={() => setConfirmDiscard(true)}
          disabled={confirmDiscard}
        >
          Discard
        </Button>
        <Button
          icon="check"
          onClick={() => void onIssue()}
          loading={issue.isPending}
          disabled={!previewQuery.isSuccess || previewQuery.isPlaceholderData}
        >
          Issue invoice
        </Button>
      </DecisionBar>
    </div>
  );
}
