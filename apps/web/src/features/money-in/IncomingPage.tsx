//! `screen.incoming` — the "Money coming in" workspace. KPI strip from
//! `reporting/money_snapshot` (server-computed, per currency), the list
//! from `receivables/list_open_items` + `reporting/ar_aging` residuals.

import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import {
  Button,
  DataCard,
  KPIGrid,
  MetricCard,
  PageHeader,
  RecordRow,
  Segmented,
  Surface,
  Text,
} from "@finops/ui";

import { navigate } from "../../lib/router";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import {
  arAging,
  getMoneySnapshot,
  listCommercialContacts,
  listOpenItems,
  type AgingRow,
  type OpenItem,
} from "./api";
import { isPartPaid, isZeroMoney, openItemBadge, currencySymbol } from "./model";
import { DraftInvoices } from "./DraftInvoices";
import { Money, partyName } from "./shared";

type Segment = "open" | "part" | "settled";

const SEGMENTS: { value: Segment; label: string }[] = [
  { value: "open", label: "Open" },
  { value: "part", label: "Part paid" },
  { value: "settled", label: "Settled" },
];

export function IncomingPage({ tenant }: { tenant: string }): React.JSX.Element {
  const [segment, setSegment] = useState<Segment>("open");
  const [search, setSearch] = useState("");
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  // Customer names — party_id → display name map.
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  // KPI strip — the server-computed money projection for this book.
  const snapshotQuery = useQuery({
    queryKey: [...workspaceKeys.moneyIncoming(bookId, tenant), "snapshot"],
    staleTime: stale.overview,
    enabled: bookId != null,
    queryFn: ({ signal }) => getMoneySnapshot(bookId, null, { signal }),
  });

  // The workspace list — open items (all lifecycles; segment filter below).
  const itemsQuery = useQuery({
    queryKey: workspaceKeys.moneyOpenItems(null, tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listOpenItems({ lifecycle: null }, { signal }),
  });

  // Aging residuals — authoritative per-item open amounts + bucket labels,
  // keyed by open_item_id for the row join. (list_open_items already carries
  // open_amount; aging adds the CURRENT/1-30/… bucket for the row badge.)
  const agingQuery = useQuery({
    queryKey: [...workspaceKeys.moneyIncoming(bookId, tenant), "aging"],
    staleTime: stale.feed,
    enabled: bookId != null,
    queryFn: ({ signal }) => arAging({ book_id: bookId }, { signal }),
  });
  const agingByItem = useMemo(() => {
    const map = new Map<string, AgingRow>();
    for (const row of agingQuery.data?.rows ?? []) map.set(row.open_item_id, row);
    return map;
  }, [agingQuery.data]);

  const items = (itemsQuery.data ?? [])
    .filter((item) => {
      if (segment === "open") return item.lifecycle === "OPEN" && !isPartPaid(item);
      if (segment === "part") return isPartPaid(item);
      return item.lifecycle === "SETTLED";
    })
    .filter((item) => {
      if (!search.trim()) return true;
      const name = partyName(contactsQuery.data, item.party_id);
      return `${name} ${item.document_number}`.toLowerCase().includes(search.trim().toLowerCase());
    });

  const figures = snapshotQuery.data?.figures ?? [];
  const outstanding = figures.filter((f) => f.key === "ar_outstanding");
  const overdue = figures.filter((f) => f.key === "ar_overdue");

  return (
    <div className="lm-page">
      <PageHeader
        title="Money coming in"
        subtitle="Invoices out, what customers owe, and what has landed."
        actions={
          <>
            <Button
              variant="secondary"
              icon="receipt"
              onClick={() => navigate("/app/money/receipts/new")}
            >
              Record receipt
            </Button>
            <Button icon="plus" onClick={() => navigate("/app/money/invoices/new")}>
              New invoice
            </Button>
          </>
        }
      />

      {snapshotQuery.isError ? (
        <Surface tone="secondary" radius="md" style={{ padding: "10px 14px" }}>
          <Text variant="small" color="secondary">
            Receivables snapshot unavailable — {queryError(snapshotQuery.error)}
          </Text>
        </Surface>
      ) : (
        <KPIGrid>
          {(outstanding.length ? outstanding : [null]).map((f, i) => (
            <MetricCard
              key={`out-${f?.currency ?? i}`}
              label={f ? `Outstanding · ${f.currency}` : "Outstanding"}
              value={f?.amount ?? "0.0000"}
              currency={currencySymbol(f?.currency)}
              loading={snapshotQuery.isLoading || book.isLoading}
              footer="Across open invoices"
              footerIcon="receipt"
              tone="accent"
            />
          ))}
          {(overdue.length ? overdue : [null]).map((f, i) => (
            <MetricCard
              key={`due-${f?.currency ?? i}`}
              label={f ? `Overdue · ${f.currency}` : "Overdue"}
              value={f?.amount ?? "0.0000"}
              currency={currencySymbol(f?.currency)}
              loading={snapshotQuery.isLoading || book.isLoading}
              footer="Past due date"
              footerIcon="calendar"
            />
          ))}
        </KPIGrid>
      )}

      <DraftInvoices />

      <DataCard
        title="Receivables"
        subtitle={`${items.length} invoices`}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: "Search customer or invoice…",
          extra: (
            <Segmented
              options={SEGMENTS}
              value={segment}
              onChange={(v) => setSegment(v)}
              aria-label="Invoice state"
            />
          ),
        }}
        loading={itemsQuery.isLoading}
        error={itemsQuery.error ? { message: queryError(itemsQuery.error) } : null}
        onRetry={() => void itemsQuery.refetch()}
        empty={{
          title: segment === "settled" ? "Nothing settled yet" : "Nothing owed",
          body:
            segment === "open"
              ? "Issue an invoice and it lands here the moment the customer owes you."
              : segment === "part"
                ? "Invoices with a partial payment show up here."
                : "Paid invoices appear here for the record.",
          action: (
            <Button
              variant="secondary"
              icon="plus"
              onClick={() => navigate("/app/money/invoices/new")}
            >
              New invoice
            </Button>
          ),
        }}
      >
        {items.map((item: OpenItem) => {
          const badge = openItemBadge(item);
          const aging = agingByItem.get(item.open_item_id);
          const remaining = item.open_amount;
          return (
            <RecordRow
              key={item.open_item_id}
              icon="receipt"
              title={`${item.document_number} · ${partyName(contactsQuery.data, item.party_id)}`}
              subtitle={
                aging
                  ? `Due ${shortDate(item.due_date)} · ${aging.bucket}`
                  : `Due ${shortDate(item.due_date)}`
              }
              status={{ label: badge.label, tone: badge.tone }}
              trailingTop={<Money amount={remaining} currency={item.currency} />}
              trailingBottom={
                !isZeroMoney(item.allocated_total) && isZeroMoney(remaining) === false ? (
                  <Text variant="caption" color="tertiary" tabular>
                    <Money amount={item.allocated_total} currency={item.currency} variant="small" />{" "}
                    received
                  </Text>
                ) : undefined
              }
              onClick={() => navigate(`/app/money/invoices/${item.origin_header_id}`)}
            />
          );
        })}
      </DataCard>

      {agingQuery.isError ? (
        <Text variant="caption" color="tertiary">
          Aging buckets unavailable — {queryError(agingQuery.error)}
        </Text>
      ) : null}
    </div>
  );
}
