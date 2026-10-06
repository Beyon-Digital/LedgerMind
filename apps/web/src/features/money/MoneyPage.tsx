import { useQuery } from "@tanstack/react-query";

import { Button, MoneyText, Text } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { displayMoney } from "../../lib/finance";
import { Card, ErrorState } from "../common/States";

/** Money — separates cash, money customers owe and money owed to
 * suppliers (handoff §2). Entry actions distinguish "record money
 * already received" from "prepare a payment". Reads the reporting
 * overview aggregate — Monetary_Strings verbatim. */
export function MoneyPage(): React.JSX.Element {
  const overview = useQuery({
    queryKey: workspaceKeys.overview(),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });

  if (overview.isError) {
    return <ErrorState error={overview.error} onRetry={() => overview.refetch()} />;
  }
  const data = overview.data;

  return (
    <div className="lm-page">
      <div className="lm-grid-3">
        <MoneyCard
          label="Cash"
          amount={displayMoney(data?.total_assets)}
          caption="Balances across accounts"
          href="/app/money/bank"
          cta="Bank activity"
        />
        <MoneyCard
          label="Customers owe you"
          amount={displayMoney(data?.receivables)}
          caption={`${data?.receivable_count ?? 0} open`}
          href="/app/money/incoming"
          cta="See what's coming in"
        />
        <MoneyCard
          label="You owe suppliers"
          amount={displayMoney(data?.payables)}
          caption={`${data?.payable_count ?? 0} open`}
          href="/app/money/outgoing"
          cta="See what's going out"
        />
      </div>

      <Card>
        <Text variant="heading" color="primary">
          What do you want to do?
        </Text>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fit, minmax(200px, 1fr))",
            gap: 12,
            marginTop: 14,
          }}
        >
          <Button variant="secondary" size="lg" onClick={() => navigate("/app/money/receipts/new")}>
            Record money received
          </Button>
          <Button variant="secondary" size="lg" onClick={() => navigate("/app/tools/payments")}>
            Prepare a payment
          </Button>
          <Button
            variant="secondary"
            size="lg"
            onClick={() => navigate("/app/money/documents/new")}
          >
            Add a document
          </Button>
          <Button variant="secondary" size="lg" onClick={() => navigate("/app/tools/reports")}>
            View a report
          </Button>
        </div>
      </Card>

      <section>
        <Text variant="heading" color="primary" style={{ marginBottom: 12 }}>
          Recent activity
        </Text>
        <Card>
          {(data?.activity ?? []).length === 0 ? (
            <Text variant="body" color="secondary">
              No posted activity yet. Journals you post appear here with their source.
            </Text>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              {data!.activity.slice(0, 6).map((a) => (
                <div
                  key={a.id}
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
                  <Text variant="small" color="secondary" truncate style={{ maxWidth: 140 }}>
                    {a.account_name}
                  </Text>
                  <MoneyText
                    amount={displayMoney(
                      a.debit_amount !== "0.0000" ? a.debit_amount : a.credit_amount,
                    )}
                    variant="label"
                  />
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
  label,
  amount,
  caption,
  href,
  cta,
}: {
  label: string;
  amount: string;
  caption: string;
  href: string;
  cta: string;
}): React.JSX.Element {
  return (
    <Card>
      <Text variant="small" color="secondary">
        {label}
      </Text>
      <MoneyText amount={amount} variant="title" style={{ display: "block", marginTop: 6 }} />
      <Text variant="small" color="tertiary" style={{ marginTop: 4 }}>
        {caption}
      </Text>
      <Button
        variant="ghost"
        size="sm"
        onClick={() => navigate(href)}
        style={{ marginTop: 12, paddingLeft: 0 }}
      >
        {cta} →
      </Button>
    </Card>
  );
}
