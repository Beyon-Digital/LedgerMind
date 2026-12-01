import { useQuery } from "@tanstack/react-query";
import { FilePlus, Plus } from "lucide-react";

import { Button, EmptyState, Icon, MoneyText, PageHeader, Skeleton, Text } from "@finops/ui";
import { rollupJournalLines, scaledMoney } from "@finops/api-client";
import { HeaderAction } from "../../app/HeaderAction";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { displayMoney, usePrimaryBook } from "../../lib/finance";
import { listOpenItems as listPayableOpenItems } from "../payments/paymentsLib";
import { listOpenItems as listReceivableOpenItems } from "../money-in/api";
import { Card, ErrorState } from "../common/States";
import { ExactAmount } from "../common/ExactAmount";

/** Money — separates recorded assets, money customers owe and money owed to
 * suppliers (handoff §2). Entry actions distinguish "record money
 * already received" from "prepare a payment". Reads the reporting
 * overview aggregate — Monetary_Strings verbatim. */
export function MoneyPage(): React.JSX.Element {
  const overview = useQuery({
    queryKey: workspaceKeys.overview(),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  // overview's *_count fields count ledger ACCOUNTS, not open items — the
  // real open counts come from the open-items reads.
  const openReceivables = useQuery({
    queryKey: [...workspaceKeys.overview(), "open-receivable-count"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => listReceivableOpenItems({ lifecycle: "OPEN" }, { signal }),
  });
  const openPayables = useQuery({
    queryKey: [...workspaceKeys.overview(), "open-payable-count", bookId ?? "none"],
    staleTime: stale.feed,
    enabled: bookId != null,
    queryFn: ({ signal }) => listPayableOpenItems({ lifecycle: "OPEN", bookId }, { signal }),
  });

  if (overview.isError) {
    return <ErrorState error={overview.error} onRetry={() => overview.refetch()} />;
  }
  const data = overview.data;
  const activity = rollupJournalLines(data?.activity ?? []);
  // lifecycle OPEN includes fully-settled items — count what still owes.
  const receivableCount = (openReceivables.data ?? []).filter(
    (i) => scaledMoney(i.open_amount) !== 0n,
  ).length;
  const payableCount = (openPayables.data?.items ?? []).filter(
    (i) => scaledMoney(i.open_amount) !== 0n,
  ).length;

  return (
    <div className="lm-page">
      <PageHeader
        title="Money"
        actions={
          <>
            <HeaderAction
              icon={FilePlus}
              label="New bill"
              onClick={() => navigate("/app/money/bills/new")}
            />
            <HeaderAction
              icon={Plus}
              label="New invoice"
              primary
              onClick={() => navigate("/app/money/invoices/new")}
            />
          </>
        }
      />
      <div className="lm-grid-3">
        <MoneyCard
          icon="bank"
          label="Total assets"
          amount={displayMoney(data?.total_assets)}
          href="/app/tools/accounting"
          cta="View accounts"
        />
        <MoneyCard
          icon="receipt"
          label="Customers owe you"
          amount={displayMoney(data?.receivables)}
          caption={`${receivableCount} open`}
          href="/app/money/incoming"
          cta="View incoming"
        />
        <MoneyCard
          icon="document"
          label="You owe suppliers"
          amount={displayMoney(data?.payables)}
          caption={`${payableCount} open`}
          href="/app/money/outgoing"
          cta="View outgoing"
        />
      </div>

      <Card>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fit, minmax(200px, 1fr))",
            gap: 12,
          }}
        >
          <Button
            variant="secondary"
            size="lg"
            icon="receipt"
            onClick={() => navigate("/app/money/receipts/new")}
          >
            Record money received
          </Button>
          <Button
            variant="secondary"
            size="lg"
            icon="payments"
            onClick={() => navigate("/app/tools/payments")}
          >
            Prepare a payment
          </Button>
          <Button
            variant="secondary"
            size="lg"
            icon="upload"
            onClick={() => navigate("/app/money/documents/new")}
          >
            Add a document
          </Button>
          <Button
            variant="secondary"
            size="lg"
            icon="reports"
            onClick={() => navigate("/app/tools/reports")}
          >
            View a report
          </Button>
        </div>
      </Card>

      <section>
        <Text variant="heading" color="primary" style={{ marginBottom: 12 }}>
          Recent activity
        </Text>
        <Card>
          {overview.isLoading ? (
            <Skeleton height={64} />
          ) : activity.length === 0 ? (
            <EmptyState
              title="No posted activity yet"
              action={
                <Button
                  variant="secondary"
                  icon="upload"
                  onClick={() => navigate("/app/money/documents/new")}
                >
                  Add a document
                </Button>
              }
            />
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              {activity.slice(0, 6).map((a) => (
                <div
                  key={a.journal_entry_id}
                  style={{
                    display: "flex",
                    alignItems: "baseline",
                    gap: 12,
                    paddingBottom: 12,
                    borderBottom: "1px solid var(--lm-border-default)",
                  }}
                >
                  <Text variant="small" color="tertiary" style={{ width: 90, flex: "none" }}>
                    {new Date(a.posted_at).toLocaleDateString()}
                  </Text>
                  <Text variant="label" color="primary" style={{ flex: 1, minWidth: 0 }} truncate>
                    {a.description}
                  </Text>
                  <MoneyText amount={displayMoney(a.amount)} variant="label" />
                </div>
              ))}
            </div>
          )}
        </Card>
      </section>
    </div>
  );
}

function MoneyCard({
  icon,
  label,
  amount,
  caption,
  href,
  cta,
}: {
  icon: "bank" | "receipt" | "document";
  label: string;
  amount: string;
  caption?: string;
  href: string;
  cta: string;
}): React.JSX.Element {
  return (
    <Card>
      <div
        style={{
          display: "flex",
          alignItems: "center",
          gap: 8,
          color: "var(--lm-accent-strong)",
          marginBottom: 12,
        }}
      >
        <Icon name={icon} size={20} />
        <Text variant="small" color="secondary">
          {label}
        </Text>
      </div>
      <ExactAmount amount={amount} variant="title" style={{ display: "block", marginTop: 6 }} />
      {caption ? (
        <Text as="p" variant="small" color="tertiary" style={{ margin: "4px 0 0" }}>
          {caption}
        </Text>
      ) : null}
      <Button
        variant="ghost"
        size="sm"
        onClick={() => navigate(href)}
        style={{ marginTop: 12, paddingLeft: 0 }}
      >
        {cta} <Icon name="chevron" size={14} />
      </Button>
    </Card>
  );
}
