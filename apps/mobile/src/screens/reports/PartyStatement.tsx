//! One customer's or vendor's statement for a period: where it opened, every
//! movement, and where it closed, for each currency on its own.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import {
  CardShell,
  EmptyState,
  FormField,
  Kv,
  NText,
  Notice,
  RecordTable,
  RowSkeleton,
  Segmented,
  useTheme,
} from "@finops/ui-native";

import { today } from "../../components/command-sheet";
import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { getStatement, type ReportSide } from "../../lib/open-reports";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { titleCase } from "../../lib/workbench";
import { listCommercialContacts } from "../money/api";
import { useReportFile, type OfferFile } from "./ShareReport";

/** The first day of the month three months back. */
function threeMonthsAgo(): string {
  const [year = 0, month = 1] = today().split("-").map(Number);
  return new Date(Date.UTC(year, month - 4, 1)).toISOString().slice(0, 10);
}

export function PartyStatement({
  offer,
}: {
  offer: OfferFile;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [side, setSide] = useState<ReportSide>("AR");
  const [party, setParty] = useState("");
  const [from, setFrom] = useState(threeMonthsAgo);
  const [to, setTo] = useState(() => today());
  const contacts = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "report", side],
    staleTime: stale.accounts,
    queryFn: ({ signal }) =>
      listCommercialContacts(side === "AR" ? "CUSTOMER" : "VENDOR", { signal }),
  });
  const statement = useQuery({
    queryKey: [
      ...workspaceKeys.reports(tenant),
      "statement",
      side,
      party,
      from,
      to,
    ],
    staleTime: stale.reports,
    enabled: party !== "" && from <= to,
    queryFn: ({ signal }) =>
      getStatement(side, { partyId: party, from, to }, { signal }),
  });
  useReportFile(
    offer,
    statement.data && statement.data.groups.length > 0
      ? {
          report: side === "AR" ? "customer_statement" : "vendor_statement",
          party_id: party,
          start: from,
          end: to,
        }
      : null,
  );
  return (
    <View style={{ gap: 14 }}>
      <Segmented<ReportSide>
        value={side}
        onChange={(next) => {
          setSide(next);
          setParty("");
        }}
        options={[
          { value: "AR", label: "Customer" },
          { value: "AP", label: "Vendor" },
        ]}
      />
      <SearchPicker
        label={side === "AR" ? "Customer" : "Vendor"}
        placeholder={side === "AR" ? "Choose a customer" : "Choose a vendor"}
        value={party}
        options={(contacts.data ?? []).flatMap((contact) =>
          contact.party_id
            ? [{ value: contact.party_id, label: contact.name }]
            : [],
        )}
        onChange={setParty}
      />
      <View style={{ flexDirection: "row", gap: 10 }}>
        <View style={{ flex: 1 }}>
          <FormField label="From">
            <DateField label="From" value={from} max={to} onChange={setFrom} />
          </FormField>
        </View>
        <View style={{ flex: 1 }}>
          <FormField label="To">
            <DateField label="To" value={to} min={from} onChange={setTo} />
          </FormField>
        </View>
      </View>
      {contacts.error || statement.error ? (
        <Notice tone="danger">
          {queryError(contacts.error ?? statement.error)}
        </Notice>
      ) : null}
      {statement.isFetching && !statement.data ? <RowSkeleton /> : null}
      {statement.data?.groups.length === 0 ? (
        <EmptyState icon="document" title="Nothing in this period" />
      ) : null}
      {statement.data?.groups.map((group) => (
        <CardShell
          key={`${group.book_id}-${group.currency}`}
          icon="document"
          title={group.currency}
        >
          <Kv
            label="Opening balance"
            value={formatMoney(group.opening_balance, group.currency)}
          />
          <RecordTable
            accessibilityLabel={`Statement in ${group.currency}`}
            rows={group.lines.map((line, index) => ({ ...line, index }))}
            rowId={(line) => String(line.index)}
            columns={[
              {
                id: "what",
                label: "Movement",
                cell: (line) => line.reference || titleCase(line.kind),
                flex: 2,
              },
              {
                id: "date",
                label: "Date",
                cell: (line) => shortDate(line.accounting_date),
              },
              {
                id: "amount",
                label: "Amount",
                numeric: true,
                cell: (line) => formatMoney(line.amount, line.currency),
              },
            ]}
          />
          <Kv
            label="Closing balance"
            value={formatMoney(group.closing_balance, group.currency)}
          />
        </CardShell>
      ))}
      {statement.data?.more ? (
        <NText variant="small" color={colors.textSecondary}>
          Only the first lines are shown. Choose a shorter period for the rest.
        </NText>
      ) : null}
    </View>
  );
}
