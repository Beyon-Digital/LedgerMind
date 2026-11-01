//! Journal detail — one committed journal's lines plus its command
//! provenance (audit trail + effects for `command_id`, the same reads the
//! auditor workbench surfaces).

import { useQuery } from "@tanstack/react-query";

import { Badge, Button, CardShell, MoneyText, Text } from "@finops/ui";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  fmtDate,
  fmtDateTime,
  refLabel,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import {
  getJournal,
  getCommandReceipt,
  listCommandAudit,
  listCommandEffects,
  listJournalLines,
  type JournalLineRow,
} from "../../lib/workbench";

export function JournalDetailPage({ id }: { id: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const journal = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journal", id],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getJournal(id, { signal }),
  });
  const lines = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journal-lines", id],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listJournalLines(id, { signal }),
  });
  const commandId = journal.data?.command_id ?? null;
  const receipt = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journal-receipt", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) => getCommandReceipt(commandId as string, { signal }),
  });
  const audit = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journal-audit", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) => listCommandAudit(commandId as string, { signal }),
  });
  const effects = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journal-effects", commandId],
    staleTime: stale.accounts,
    enabled: commandId != null,
    queryFn: ({ signal }) => listCommandEffects(commandId as string, { signal }),
  });
  const j = journal.data;
  const recorded = !commandId ? (
    <Text variant="small" color="secondary">
      Unavailable — no posting command receipt.
    </Text>
  ) : receipt.isPending ? (
    <Text variant="small" color="secondary" role="status">
      Loading posting receipt…
    </Text>
  ) : receipt.isError ? (
    <div>
      <Text as="div" variant="small" color="secondary">
        {queryError(receipt.error)}
      </Text>
      <Button variant="ghost" size="sm" onClick={() => void receipt.refetch()}>
        Retry posting receipt
      </Button>
    </div>
  ) : receipt.data?.completed_at ? (
    <div>
      <Text as="div" variant="smallMedium">
        <time dateTime={receipt.data.completed_at}>{fmtDateTime(receipt.data.completed_at)}</time>
      </Text>
      <Text as="div" variant="caption" color="tertiary">
        Posting command completed
      </Text>
    </div>
  ) : (
    <div>
      <Text as="div" variant="small" color="secondary">
        Completion time unavailable in the posting receipt.
      </Text>
      <Button variant="ghost" size="sm" onClick={() => void receipt.refetch()}>
        Refresh posting receipt
      </Button>
    </div>
  );
  return (
    <Workbench
      title={j ? `Journal #${j.head_seq}` : "Journal"}
      subtitle={
        j
          ? `${j.description || "Committed posting"} · ${fmtDate(j.accounting_date)}`
          : "Loading journal…"
      }
      actions={
        <Button variant="ghost" onClick={() => navigate("/app/tools/journal")}>
          ← Journal
        </Button>
      }
    >
      {j ? (
        <CardShell
          title="Posting"
          subtitle={j.reversal_of ? `Reverses ${shortId(j.reversal_of)}` : undefined}
        >
          <FactGrid
            facts={[
              { label: "Journal ID", value: j.id },
              { label: "Head seq", value: `#${j.head_seq}` },
              { label: "Accounting date", value: fmtDate(j.accounting_date) },
              { label: "Recorded", value: recorded },
              { label: "Book", value: shortId(j.book_id) },
              { label: "Period", value: shortId(j.fiscal_period_id) },
              { label: "Command", value: j.command_id ?? "—" },
              { label: "Source event", value: shortId(j.source_event_id) },
            ]}
          />
        </CardShell>
      ) : null}
      <TableCard<JournalLineRow>
        title="Lines"
        loading={journal.isLoading || lines.isLoading}
        error={journal.error || lines.error ? queryError(journal.error ?? lines.error) : null}
        onRetry={() => {
          void journal.refetch();
          void lines.refetch();
        }}
        emptyTitle="No lines"
        emptyBody="This journal has no posted lines."
        columns={[
          { label: "#", width: "40px", align: "right", render: (l) => String(l.ordinal) },
          { label: "Account", width: "100px", render: (l) => l.account_number },
          {
            label: "Debit",
            width: "140px",
            align: "right",
            render: (l) => <MoneyText amount={l.debit_amount ?? "0.0000"} variant="small" />,
          },
          {
            label: "Credit",
            width: "140px",
            align: "right",
            render: (l) => <MoneyText amount={l.credit_amount ?? "0.0000"} variant="small" />,
          },
          { label: "Currency", width: "90px", render: (l) => l.currency },
        ]}
        rows={lines.data?.items ?? []}
        getKey={(l) => l.id}
      />
      {commandId ? (
        <TableCard
          title="Command audit"
          subtitle={`Recorded events for ${shortId(commandId)}`}
          columns={[
            { label: "Phase", width: "110px", render: (a) => titleCase(a.phase) },
            {
              label: "Outcome",
              width: "110px",
              render: (a) => <Badge tone={statusTone(a.outcome)}>{titleCase(a.outcome)}</Badge>,
            },
            { label: "Operation", width: "1.4fr", render: (a) => a.operation },
            { label: "Recorded", width: "150px", render: (a) => fmtDateTime(a.recorded_at) },
            { label: "Principal", width: "1fr", render: (a) => a.principal_kind },
          ]}
          rows={audit.data?.items ?? []}
          getKey={(a) => a.audit_id}
          loading={audit.isLoading}
          error={audit.error ? queryError(audit.error) : null}
          onRetry={() => void audit.refetch()}
          emptyTitle="No audit events"
          emptyBody="The kernel recorded no audit events for this command."
        />
      ) : null}
      {commandId ? (
        <TableCard
          title="Command effects"
          columns={[
            { label: "#", width: "40px", align: "right", render: (e) => String(e.ordinal) },
            { label: "Kind", width: "1fr", render: (e) => titleCase(e.effect_kind) },
            { label: "Key", width: "1.2fr", render: (e) => e.effect_key },
            { label: "Target", width: "1.2fr", render: (e) => refLabel(e.target) },
            {
              label: "Outcome",
              width: "100px",
              render: (e) => <Badge tone={statusTone(e.outcome)}>{titleCase(e.outcome)}</Badge>,
            },
          ]}
          rows={effects.data?.items ?? []}
          getKey={(e) => e.effect_id}
          loading={effects.isLoading}
          error={effects.error ? queryError(effects.error) : null}
          onRetry={() => void effects.refetch()}
          emptyTitle="No effects"
          emptyBody="This command produced no recorded external effects."
        />
      ) : null}
    </Workbench>
  );
}
