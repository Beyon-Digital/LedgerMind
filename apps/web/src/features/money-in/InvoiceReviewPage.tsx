//! `screen.invoice-review` — the decision checkpoint: render the stored
//! draft (header + server-computed line columns), then
//! `commercial.document.issue` → `invoice-issued`. Contract gap: no
//! `commercial/preview` read exists, so a draft's aggregate totals render
//! only when the stored columns carry them; otherwise the lines' stored
//! per-line amounts stand in and a note says totals land at issue.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { Button, DataCard, ErrorState, PageHeader } from "@finops/ui";

import { navigate } from "../../lib/router";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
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
import { DecisionBar, LaneLoading, LaneNotice, Money, partyName, StatusPill } from "./shared";

export function InvoiceReviewPage({
  tenant,
  headerId,
}: {
  tenant: string;
  headerId: string;
}): React.JSX.Element {
  const [error, setError] = useState("");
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
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const header = headerQuery.data;
  const lines = linesQuery.data ?? [];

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

  const onIssue = async () => {
    setError("");
    try {
      const result = await issue.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError(receiptError(result));
        return;
      }
      navigate(`/app/money/invoices/${headerId}/issued`);
    } catch (reason) {
      setError(queryError(reason));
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

  const hasTotals = !(
    header.gross_total === "0.0000" && lines.every((l) => l.gross_amount === "0.0000")
  );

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
        subtitle={
          linesQuery.isLoading
            ? "Loading…"
            : hasTotals
              ? "Stored amounts"
              : "Amounts are calculated and stored when the draft saves"
        }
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
                    amount={line.gross_amount || line.extended}
                    currency={header.currency}
                    variant="body"
                  />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </DataCard>

      {hasTotals ? (
        <DataCard title="Totals">
          <div className="lm-facts">
            <div>
              <div className="lm-fact-label">Net</div>
              <div className="lm-fact-value">
                <Money amount={header.net_total} currency={header.currency} />
              </div>
            </div>
            <div>
              <div className="lm-fact-label">Tax</div>
              <div className="lm-fact-value">
                <Money amount={header.tax_total} currency={header.currency} />
              </div>
            </div>
            <div>
              <div className="lm-fact-label">Total due</div>
              <div className="lm-fact-value">
                <Money amount={header.gross_total} currency={header.currency} variant="heading" />
              </div>
            </div>
          </div>
        </DataCard>
      ) : (
        <LaneNotice tone="accent">
          Totals are computed when the invoice is issued — the review shows the stored line inputs
          exactly as saved.
        </LaneNotice>
      )}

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
        <Button icon="check" onClick={() => void onIssue()} loading={issue.isPending}>
          Issue invoice
        </Button>
      </DecisionBar>
    </div>
  );
}
