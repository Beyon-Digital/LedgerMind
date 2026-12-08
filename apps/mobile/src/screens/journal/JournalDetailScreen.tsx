import React from "react";
import { useLocalSearchParams } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { CardShell, DataCard, Kv, ListRow } from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  fmtDateTime,
  getJournal,
  listCommandAudit,
  listCommandEffects,
  listJournalLines,
  shortId,
  titleCase,
  type JournalLineRow,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";
import { formatMoney } from "@finops/api-client";

/** Journal detail — the posted lines plus the command provenance trail
 * (audit events + effects) when the journal carries a `command_id`. */
export function JournalDetailScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const { id } = useLocalSearchParams<{ id: string }>();
  const journalId = typeof id === "string" ? id : "";

  const journal = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journal", journalId],
    staleTime: stale.accounts,
    enabled: journalId.length > 0,
    queryFn: ({ signal }) => getJournal(journalId, { signal }),
  });
  const lines = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journal-lines", journalId],
    staleTime: stale.accounts,
    enabled: journalId.length > 0,
    queryFn: ({ signal }) => listJournalLines(journalId, { signal }),
  });
  const commandId = journal.data?.command_id ?? null;
  const audit = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "command-audit", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) => listCommandAudit(commandId as string, { signal }),
  });
  const effects = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "command-effects", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) =>
      listCommandEffects(commandId as string, { signal }),
  });
  const j = journal.data;

  return (
    <ScreenShell route="/accounting/accounts" title="Journal entry">
      {j ? (
        <CardShell
          icon="accounting"
          title={j.description || `Journal ${j.head_seq}`}
          subtitle={`Seq ${j.head_seq}`}
        >
          <Kv label="Accounting date" value={fmtDate(j.accounting_date)} />
          <Kv label="Fiscal period" value={shortId(j.fiscal_period_id)} />
          <Kv label="Book" value={shortId(j.book_id)} />
          <Kv label="Command" value={shortId(j.command_id)} />
          <Kv label="Source event" value={shortId(j.source_event_id)} />
          <Kv label="Reversal of" value={shortId(j.reversal_of)} />
        </CardShell>
      ) : null}
      <DataCard
        icon="tasks"
        title="Lines"
        loading={journal.isLoading || lines.isLoading}
        error={
          journal.error || lines.error
            ? { message: queryError(journal.error ?? lines.error) }
            : null
        }
        onRetry={() => {
          void journal.refetch();
          void lines.refetch();
        }}
        empty={{ title: "No lines", body: "This journal has no posted lines." }}
      >
        {(lines.data?.items ?? []).map((l: JournalLineRow) => (
          <ListRow
            key={l.id}
            icon="accounting"
            title={l.account_number}
            subtitle={`#${l.ordinal} · ${l.currency}`}
            trailingTop={
              l.debit_amount && l.debit_amount !== "0.0000"
                ? `Dr ${formatMoney(l.debit_amount, l.currency)}`
                : `Cr ${formatMoney(l.credit_amount ?? "0.0000", l.currency)}`
            }
          />
        ))}
      </DataCard>
      {commandId ? (
        <>
          <DataCard
            icon="shield"
            title="Audit log"
            subtitle={`Audit events for ${shortId(commandId)}`}
            loading={audit.isLoading}
            error={audit.error ? { message: queryError(audit.error) } : null}
            onRetry={() => void audit.refetch()}
            empty={{
              title: "No audit events",
              body: "No audit rows recorded for this command.",
            }}
          >
            {(audit.data?.items ?? []).map((a) => (
              <ListRow
                key={a.audit_id}
                icon="shield"
                title={a.operation}
                subtitle={`${titleCase(a.phase)} · ${titleCase(a.outcome)} · ${fmtDateTime(a.recorded_at)}`}
                status={{
                  label: titleCase(a.outcome),
                  tone: a.outcome === "FAILED" ? "danger" : "neutral",
                }}
              />
            ))}
          </DataCard>
          <DataCard
            icon="arrow"
            title="Effects"
            loading={effects.isLoading}
            error={
              effects.error ? { message: queryError(effects.error) } : null
            }
            onRetry={() => void effects.refetch()}
            empty={{
              title: "No effects",
              body: "This command produced no recorded effects.",
            }}
          >
            {(effects.data?.items ?? []).map((e) => (
              <ListRow
                key={e.effect_id}
                icon="arrow"
                title={titleCase(e.effect_kind)}
                subtitle={`${e.effect_key} · ${shortId(e.target)}`}
                status={{
                  label: titleCase(e.outcome),
                  tone: e.outcome === "FAILED" ? "danger" : "neutral",
                }}
              />
            ))}
          </DataCard>
        </>
      ) : null}
    </ScreenShell>
  );
}
