import React, { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  DataCard,
  Kv,
  ListRow,
  useTheme,
  NText,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  fmtDateTime,
  getConsolidationGroup,
  listConsolidationGroups,
  listConsolidationRuns,
  listRunSources,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";

/** `screen.group` — "Group reporting": consolidation groups discovered
 * through `consolidation/list_groups`; tapping one renders its members,
 * mappings, elimination rules, runs and member coverage. */
export function GroupScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [groupId, setGroupId] = useState<string | null>(null);
  const [runId, setRunId] = useState<string | null>(null);

  const groups = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cons-groups"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listConsolidationGroups({ signal }),
  });
  const group = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cons-group", groupId],
    staleTime: stale.accounts,
    enabled: groupId != null,
    queryFn: ({ signal }) =>
      getConsolidationGroup(groupId as string, { signal }),
  });
  const runs = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cons-runs", groupId],
    staleTime: stale.reports,
    enabled: groupId != null,
    queryFn: ({ signal }) =>
      listConsolidationRuns(groupId as string, { signal }),
  });
  const sources = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cons-run-sources", runId],
    staleTime: stale.reports,
    enabled: runId != null,
    queryFn: ({ signal }) => listRunSources(runId as string, { signal }),
  });
  const g = group.data;

  return (
    <ScreenShell route="/group" title="Group reporting">
      <DataCard
        icon="group"
        title="Consolidation groups"
        subtitle="Pick a group to inspect its members and runs."
        loading={groups.isLoading}
        error={groups.error ? { message: queryError(groups.error) } : null}
        onRetry={() => void groups.refetch()}
        empty={{
          title: "No consolidation groups",
          body: "Groups are created by admins in the group admin flow.",
        }}
      >
        {(groups.data?.items ?? []).map((row) => (
          <ListRow
            key={row.cons_group_id}
            icon="group"
            title={`${row.name} (${row.code})`}
            subtitle={`${row.reporting_currency} · ${shortId(row.cons_group_id)}`}
            status={{
              label: titleCase(row.status),
              tone: statusTone(row.status),
            }}
            onPress={() => {
              setGroupId(row.cons_group_id);
              setRunId(null);
            }}
          />
        ))}
      </DataCard>
      {group.error ? (
        <CardShell
          icon="warning"
          title="Lookup failed"
          subtitle={queryError(group.error)}
        >
          <NText variant="small" color={colors.textTertiary}>
            Check the group id or retry.
          </NText>
        </CardShell>
      ) : null}
      {g ? (
        <>
          <CardShell
            icon="group"
            title={`${g.name} (${g.code})`}
            subtitle={`Reporting currency ${g.reporting_currency} · ${titleCase(g.status)}`}
          >
            <Kv label="Group" value={g.cons_group_id} />
            <Kv label="Rate version" value={shortId(g.rate_version_id)} />
            <Kv label="Rounding account" value={pick(g.rounding_account)} />
            <Kv label="Members" value={String(g.members?.length ?? 0)} />
          </CardShell>
          <DataCard
            icon="users"
            title="Members"
            empty={{
              title: "No members",
              body: "This group has no member entities.",
            }}
          >
            {(g.members ?? []).map((m) => (
              <ListRow
                key={m.member_id}
                icon="group"
                title={shortId(m.source_entity_id)}
                subtitle={`book ${shortId(m.source_book_id)} · ${m.ownership_pct}%`}
                status={{
                  label: m.included ? "Included" : "Excluded",
                  tone: m.included ? "success" : "neutral",
                }}
              />
            ))}
          </DataCard>
          <DataCard
            icon="shield"
            title="Elimination rules"
            empty={{
              title: "No rules",
              body: "No elimination rules are configured.",
            }}
          >
            {(g.elimination_rules ?? []).map((r) => (
              <ListRow
                key={r.rule_id}
                icon="shield"
                title={titleCase(r.kind)}
                subtitle={`${r.due_to_group_account} ↔ ${r.due_from_group_account}`}
                status={{
                  label: titleCase(r.status),
                  tone: statusTone(r.status),
                }}
              />
            ))}
          </DataCard>
          <DataCard
            icon="reports"
            title="Runs"
            subtitle="Tap a run for member coverage."
            loading={runs.isLoading}
            error={runs.error ? { message: queryError(runs.error) } : null}
            onRetry={() => void runs.refetch()}
            empty={{
              title: "No runs",
              body: "No consolidation runs recorded for this group.",
            }}
          >
            {(runs.data ?? []).map((r) => (
              <ListRow
                key={r.run_id}
                icon="reports"
                title={fmtDate(r.cutoff_date)}
                subtitle={`${r.journal_count} journals · ${r.elimination_count} elims`}
                status={{
                  label: titleCase(r.state),
                  tone: statusTone(r.state),
                }}
                onPress={() => setRunId(r.run_id)}
              />
            ))}
          </DataCard>
          {runId ? (
            <DataCard
              icon="check"
              title={`Run ${shortId(runId)} — coverage`}
              loading={sources.isLoading}
              error={
                sources.error ? { message: queryError(sources.error) } : null
              }
              onRetry={() => void sources.refetch()}
              empty={{
                title: "No sources",
                body: "This run has no member coverage rows.",
              }}
            >
              {(sources.data ?? []).map((s) => (
                <ListRow
                  key={s.member_id}
                  icon="group"
                  title={shortId(s.source_entity_id)}
                  subtitle={`${s.journals_read ?? "—"} journals · ${pick(s.reason)}`}
                  status={{
                    label: titleCase(s.status),
                    tone: statusTone(s.status),
                  }}
                  trailingBottom={
                    <NText variant="small" color={colors.textTertiary}>
                      {fmtDateTime(s.observed_at)}
                    </NText>
                  }
                />
              ))}
            </DataCard>
          ) : null}
        </>
      ) : null}
    </ScreenShell>
  );
}
