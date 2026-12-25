//! Whether the ledger's control accounts agree with the open invoices and bills
//! behind them. The server compares them exactly; the phone only says how it went.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Badge,
  DataCard,
  FormField,
  Notice,
  RecordTable,
  type RecordColumn,
} from "@finops/ui-native";

import { today } from "../../components/command-sheet";
import { DateField } from "../../components/date-field";
import { usePrimaryBook } from "../../lib/finance";
import { gapWords, getTieOut, type TieOutRow } from "../../lib/open-reports";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { isZeroMoney } from "../money/model";
import { useReportFile, type OfferFile } from "./ShareReport";

const money = (value: string, row: TieOutRow) =>
  formatAmount(value, row.currency);

const COLUMNS: RecordColumn<TieOutRow>[] = [
  {
    id: "account",
    label: "Account",
    flex: 2,
    cell: (row) =>
      `${row.side === "AR" ? "Invoices" : row.side === "AP" ? "Bills" : row.side} · ${row.account_number}`,
  },
  {
    id: "ledger",
    label: "Ledger",
    numeric: true,
    cell: (row) => money(row.gl_balance, row),
  },
  {
    id: "documents",
    label: "Documents",
    numeric: true,
    cell: (row) => money(row.subledger_residual, row),
  },
  {
    id: "held",
    label: "Held",
    numeric: true,
    cell: (row) => money(row.settlement_held, row),
  },
  {
    id: "difference",
    label: "Difference",
    numeric: true,
    cell: (row) => money(row.difference, row),
  },
  {
    id: "result",
    label: "Result",
    cell: (row) => (isZeroMoney(row.difference) ? "Agrees" : "Differs"),
    render: (row) =>
      isZeroMoney(row.difference) ? (
        <Badge tone="success">Agrees</Badge>
      ) : (
        <Badge tone="danger">Differs</Badge>
      ),
  },
];

export function TieOutReport({
  offer,
}: {
  offer: OfferFile;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [asOf, setAsOf] = useState(() => today());
  const report = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "tie-out", bookId, asOf],
    staleTime: stale.reports,
    enabled: bookId !== null,
    queryFn: ({ signal }) => getTieOut(bookId!, asOf, { signal }),
  });
  const rows = report.data?.rows ?? [];
  useReportFile(
    offer,
    rows.length > 0 ? { report: "control_tie_out", as_of: asOf } : null,
  );
  return (
    <View style={{ gap: 14 }}>
      <FormField label="As of">
        <DateField label="As of" value={asOf} onChange={setAsOf} />
      </FormField>
      <DataCard
        icon="link"
        title="Control accounts"
        loading={report.isLoading}
        error={report.error ? { message: queryError(report.error) } : null}
        onRetry={() => void report.refetch()}
        empty={{ title: "Nothing to compare" }}
      >
        {rows.length > 0
          ? [
              <RecordTable
                key="rows"
                accessibilityLabel="Control accounts"
                columns={COLUMNS}
                rows={rows}
                rowId={(row) => `${row.side}:${row.account_id}:${row.currency}`}
              />,
            ]
          : []}
      </DataCard>
      {[...new Set((report.data?.gaps ?? []).map(gapWords))].map((words) => (
        <Notice key={words} tone="warning">
          {words}
        </Notice>
      ))}
    </View>
  );
}
