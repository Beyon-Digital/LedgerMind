//! Where cash came from and went, by the indirect method, and that it adds up
//! to the change in the cash accounts. Every figure is the server's.

import React from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  cashFlowTable,
  reports,
  type CashClass,
  type CashFlowSection,
} from "@finops/api-client";
import {
  CardShell,
  EmptyState,
  FinancialReport,
  Kv,
  Notice,
} from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { stale, workspaceKeys } from "../../lib/query";
import type { DateRange } from "../../lib/report-period";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { useReportFile, type OfferFile } from "./ShareReport";

const CLASS_WORDS: Record<CashClass, string> = {
  CASH: "Cash",
  OPERATING: "Operating",
  INVESTING: "Investing",
  FINANCING: "Financing",
};

export function CashFlow({
  range,
  offer,
}: {
  range: DateRange;
  offer: OfferFile;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const statement = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "cash-flow", range],
    staleTime: stale.reports,
    enabled: range.start !== "" && range.start <= range.end,
    queryFn: ({ signal }) => reports.cashFlow(range, { signal }),
  });
  const data = statement.data;
  const empty = data !== undefined && cashFlowTable(data) === null;
  useReportFile(
    offer,
    data && !empty ? { report: "cash_flow", ...range } : null,
  );

  if (statement.error)
    return <Notice tone="danger">{queryError(statement.error)}</Notice>;
  if (empty) return <EmptyState icon="chart" title="No cash moved" />;
  const section = (
    name: string,
    { lines, total }: CashFlowSection,
    profit?: string,
  ) => ({
    name,
    rows: [
      ...(profit === undefined
        ? []
        : [
            { accountNumber: "", accountName: "Net profit", amounts: [profit] },
          ]),
      ...lines.map((line) => ({
        accountNumber: line.account_number,
        accountName: line.account_name,
        amounts: [line.amount],
      })),
    ],
    total: [total],
    totalName: `Net cash from ${name.toLowerCase()}`,
  });
  return (
    <View style={{ gap: 14 }}>
      {data && !data.reconciles ? (
        <Notice tone="warning">
          The books do not balance for this period, so this does not add up.
        </Notice>
      ) : null}
      <FinancialReport
        icon="chart"
        title="Cash flow"
        subtitle={`${shortDate(range.start)} to ${shortDate(range.end)}`}
        columns={["Amount"]}
        currency={data?.currency ?? null}
        loading={!data}
        basis="By accounting date, in the books’ currency"
        sections={
          data
            ? [
                section(
                  "Operating activities",
                  data.operating,
                  data.net_profit,
                ),
                section("Investing activities", data.investing),
                section("Financing activities", data.financing),
                {
                  name: "Cash",
                  rows: [
                    ["Net change in cash", data.net_change],
                    ["Cash at the start", data.cash_at_start],
                  ].map(([accountName, amount]) => ({
                    accountNumber: "",
                    accountName: accountName!,
                    amounts: [amount!],
                  })),
                  total: [data.cash_at_end],
                  totalName: "Cash at the end",
                },
              ]
            : []
        }
      />
      {data && data.defaulted_accounts.length > 0 ? (
        <CardShell>
          <Disclosure
            label={`Placed by the usual rules: ${data.defaulted_accounts.length}`}
          >
            {data.defaulted_accounts.map((account) => (
              <Kv
                key={account.account_id}
                label={`${account.account_number} · ${account.account_name}`}
                value={CLASS_WORDS[account.cash_class]}
              />
            ))}
          </Disclosure>
        </CardShell>
      ) : null}
    </View>
  );
}
