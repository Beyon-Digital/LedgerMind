//! `screen.group` (expert-workbench) — "Group reporting": the
//! consolidation group (members, account mappings, elimination rules) and
//! its runs + run sources. Groups are discovered through
//! `consolidation/list_groups`; picking a row renders the whole group.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, CardShell, Text } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  fmtDate,
  fmtDateTime,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import {
  getConsolidationGroup,
  listConsolidationGroups,
  listConsolidationRuns,
  listRunSources,
  type ConsolidationGroupSummary,
  type ConsolidationMappingRow,
  type ConsolidationMemberRow,
  type ConsolidationRuleRow,
  type ConsolidationRunRow,
  type ConsolidationRunSourceRow,
} from "../../lib/workbench";

export function GroupPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [groupInput, setGroupInput] = useState("");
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
    queryFn: ({ signal }) => getConsolidationGroup(groupId as string, { signal }),
  });
  const runs = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cons-runs", groupId],
    staleTime: stale.reports,
    enabled: groupId != null,
    queryFn: ({ signal }) => listConsolidationRuns(groupId as string, { signal }),
  });
  const sources = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cons-run-sources", runId],
    staleTime: stale.reports,
    enabled: runId != null,
    queryFn: ({ signal }) => listRunSources(runId as string, { signal }),
  });
  const g = group.data;
  const needle = groupInput.trim().toLowerCase();
  const groupRows = (groups.data?.items ?? []).filter(
    (row) =>
      needle === "" ||
      row.code.toLowerCase().includes(needle) ||
      row.name.toLowerCase().includes(needle) ||
      row.cons_group_id.toLowerCase().includes(needle),
  );

  return (
    <Workbench
      title="Group reporting"
      subtitle="Consolidation groups, runs and member coverage — pick a group to inspect it."
    >
      <TableCard<ConsolidationGroupSummary>
        title="Consolidation groups"
        subtitle="Groups registered for this entity — pick one to inspect members, mappings, rules and runs."
        columns={[
          { label: "Code", width: "110px", render: (r) => r.code },
          { label: "Name", width: "1.6fr", render: (r) => r.name },
          { label: "Currency", width: "90px", render: (r) => r.reporting_currency },
          {
            label: "Status",
            width: "90px",
            render: (r) => <Badge tone={statusTone(r.status)}>{titleCase(r.status)}</Badge>,
          },
          { label: "Group id", width: "110px", render: (r) => shortId(r.cons_group_id) },
        ]}
        rows={groupRows}
        getKey={(r) => r.cons_group_id}
        onRowClick={(r) => {
          setGroupId(r.cons_group_id);
          setRunId(null);
        }}
        loading={groups.isLoading}
        error={groups.error ? queryError(groups.error) : null}
        onRetry={() => void groups.refetch()}
        emptyTitle="No consolidation groups"
        emptyBody="No consolidation groups are registered for this entity — they are created by admins in the group admin flow."
        filter={{
          search: groupInput,
          onSearchChange: setGroupInput,
          searchPlaceholder: "Filter by code, name or id…",
        }}
      />
      {g ? (
        <>
          <CardShell
            title={`${g.name} (${g.code})`}
            subtitle={`Reporting currency ${g.reporting_currency}`}
            aside={<Badge tone={statusTone(g.status)}>{titleCase(g.status)}</Badge>}
          >
            <FactGrid
              facts={[
                { label: "Group", value: g.cons_group_id },
                { label: "Status", value: titleCase(g.status) },
                { label: "Currency", value: g.reporting_currency },
                { label: "Rate version", value: shortId(g.rate_version_id) },
                { label: "Rounding account", value: pick(g.rounding_account) },
                { label: "Version", value: String(g.version) },
              ]}
            />
          </CardShell>
          <TableCard<ConsolidationMemberRow>
            title="Members"
            subtitle="Entities consolidated into this group."
            columns={[
              { label: "Entity", width: "1.4fr", render: (m) => shortId(m.source_entity_id) },
              { label: "Book", width: "110px", render: (m) => shortId(m.source_book_id) },
              {
                label: "Ownership",
                width: "90px",
                align: "right",
                render: (m) => `${m.ownership_pct}%`,
              },
              { label: "From", width: "110px", render: (m) => fmtDate(m.effective_from) },
              {
                label: "Included",
                width: "90px",
                render: (m) =>
                  m.included ? <Badge tone="success">Included</Badge> : <Badge>Excluded</Badge>,
              },
              {
                label: "Status",
                width: "90px",
                render: (m) => <Badge tone={statusTone(m.status)}>{titleCase(m.status)}</Badge>,
              },
            ]}
            rows={g.members ?? []}
            getKey={(m) => m.member_id}
            emptyTitle="No members"
            emptyBody="This group has no member entities."
          />
          <TableCard<ConsolidationMappingRow>
            title="Account mappings"
            subtitle="Source account → group account."
            columns={[
              {
                label: "Source entity",
                width: "1.4fr",
                render: (m) => shortId(m.source_entity_id),
              },
              { label: "Source acct", width: "130px", render: (m) => m.source_account_number },
              { label: "Group acct", width: "130px", render: (m) => m.group_account_number },
              { label: "Status", width: "90px", render: (m) => pick(m.status) },
            ]}
            rows={g.mappings ?? []}
            getKey={(m, i) => `${m.source_entity_id}-${m.source_account_number}-${i}`}
            emptyTitle="No mappings"
            emptyBody="No account mappings are active for this group."
          />
          <TableCard<ConsolidationRuleRow>
            title="Elimination rules"
            columns={[
              { label: "Kind", width: "140px", render: (r) => titleCase(r.kind) },
              { label: "Due-to acct", width: "130px", render: (r) => r.due_to_group_account },
              { label: "Due-from acct", width: "130px", render: (r) => r.due_from_group_account },
              {
                label: "Status",
                width: "90px",
                render: (r) => <Badge tone={statusTone(r.status)}>{titleCase(r.status)}</Badge>,
              },
              { label: "Reviewed", width: "120px", render: (r) => pick(r.reviewed_by) },
            ]}
            rows={g.elimination_rules ?? []}
            getKey={(r) => r.rule_id}
            emptyTitle="No rules"
            emptyBody="No elimination rules are configured."
          />
          <TableCard<ConsolidationRunRow>
            title="Runs"
            subtitle="Consolidation runs — pick one for member coverage."
            columns={[
              { label: "Cutoff", width: "110px", render: (r) => fmtDate(r.cutoff_date) },
              {
                label: "State",
                width: "100px",
                render: (r) => <Badge tone={statusTone(r.state)}>{titleCase(r.state)}</Badge>,
              },
              {
                label: "Journals",
                width: "80px",
                align: "right",
                render: (r) => String(r.journal_count),
              },
              {
                label: "Lines",
                width: "70px",
                align: "right",
                render: (r) => String(r.line_count),
              },
              {
                label: "Elims",
                width: "70px",
                align: "right",
                render: (r) => String(r.elimination_count),
              },
              {
                label: "Blockers",
                width: "80px",
                align: "right",
                render: (r) => String(Array.isArray(r.blockers) ? r.blockers.length : 0),
              },
              { label: "Run", width: "90px", render: (r) => shortId(r.run_id) },
            ]}
            rows={runs.data ?? []}
            getKey={(r) => r.run_id}
            onRowClick={(r) => setRunId(r.run_id)}
            loading={runs.isLoading}
            error={runs.error ? queryError(runs.error) : null}
            onRetry={() => void runs.refetch()}
            emptyTitle="No runs"
            emptyBody="No consolidation runs recorded for this group."
          />
          {runId ? (
            <TableCard<ConsolidationRunSourceRow>
              title={`Run ${shortId(runId)} — member coverage`}
              columns={[
                { label: "Entity", width: "1.4fr", render: (s) => shortId(s.source_entity_id) },
                { label: "Book", width: "110px", render: (s) => shortId(s.source_book_id) },
                {
                  label: "Status",
                  width: "110px",
                  render: (s) => <Badge tone={statusTone(s.status)}>{titleCase(s.status)}</Badge>,
                },
                {
                  label: "Journals",
                  width: "80px",
                  align: "right",
                  render: (s) => String(s.journals_read ?? "—"),
                },
                {
                  label: "Lines",
                  width: "70px",
                  align: "right",
                  render: (s) => String(s.lines_read ?? "—"),
                },
                { label: "Observed", width: "140px", render: (s) => fmtDateTime(s.observed_at) },
                { label: "Reason", width: "1fr", render: (s) => pick(s.reason) },
              ]}
              rows={sources.data ?? []}
              getKey={(s, i) => `${s.member_id}-${i}`}
              loading={sources.isLoading}
              error={sources.error ? queryError(sources.error) : null}
              onRetry={() => void sources.refetch()}
              emptyTitle="No sources"
              emptyBody="This run has no member coverage rows."
            />
          ) : null}
        </>
      ) : groupId ? (
        <TableCard
          title="Loading group"
          columns={[{ label: "", render: () => "" }]}
          rows={[]}
          getKey={(_, i) => i}
          loading={group.isLoading}
          error={group.error ? queryError(group.error) : null}
          onRetry={() => void group.refetch()}
          emptyTitle={group.isLoading ? "Loading" : "Group not found"}
          emptyBody="The id may be wrong or the group may not be registered."
        />
      ) : (
        <CardShell title="About group reporting">
          <div style={{ padding: "4px 16px 14px" }}>
            <Text variant="body" color="secondary">
              Consolidation groups are created by admins in the group admin flow. Pick a group
              above — approvals and intercompany surfaces link here.
            </Text>
          </div>
        </CardShell>
      )}
    </Workbench>
  );
}
