import React, { useState } from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  Kv,
  NText,
  Segmented,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  fmtDateTime,
  getCostCenterByCode,
  getProject,
  getProjectBudget,
  getWipEvaluation,
  money,
  shortId,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(
    v.trim(),
  );

type LookupKind = "project" | "cost-center" | "budget" | "wip";

/** `screen.projects` — "Project profitability": the v2 projects reads
 * are get-by-id only, so the surface inspects a project / cost center /
 * budget / WIP evaluation by id. */
export function ProjectsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [kind, setKind] = useState<LookupKind>("project");
  const [input, setInput] = useState("");
  const [lookup, setLookup] = useState<string | null>(null);

  const project = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "project", lookup],
    staleTime: stale.accounts,
    enabled: kind === "project" && lookup != null,
    queryFn: ({ signal }) => getProject(lookup as string, { signal }),
  });
  const costCenter = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cost-center", lookup],
    staleTime: stale.accounts,
    enabled: kind === "cost-center" && lookup != null,
    queryFn: ({ signal }) => getCostCenterByCode(lookup as string, { signal }),
  });
  const budget = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "project-budget", lookup],
    staleTime: stale.accounts,
    enabled: kind === "budget" && lookup != null,
    queryFn: ({ signal }) => getProjectBudget(lookup as string, { signal }),
  });
  const wip = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "wip-evaluation", lookup],
    staleTime: stale.accounts,
    enabled: kind === "wip" && lookup != null,
    queryFn: ({ signal }) => getWipEvaluation(lookup as string, { signal }),
  });

  const active =
    kind === "project"
      ? project
      : kind === "cost-center"
        ? costCenter
        : kind === "budget"
          ? budget
          : wip;
  const p = project.data;
  const cc = costCenter.data;
  const b = budget.data;
  const w = wip.data;

  return (
    <ScreenShell title="Projects">
      <Segmented<LookupKind>
        value={kind}
        onChange={(k) => {
          setKind(k);
          setLookup(null);
          setInput("");
        }}
        options={[
          { value: "project", label: "Project" },
          { value: "cost-center", label: "Cost ctr" },
          { value: "budget", label: "Budget" },
          { value: "wip", label: "WIP" },
        ]}
      />
      <CardShell
        title="Look up"
        subtitle={
          kind === "cost-center"
            ? "Cost-center code"
            : `${titleCase(kind)} id (UUID)`
        }
      >
        <View style={{ paddingHorizontal: 12, paddingBottom: 10 }}>
          <TextField
            value={input}
            onChangeText={(v) => {
              setInput(v);
              const value = v.trim();
              if (kind === "cost-center" ? value.length > 0 : isUuid(value))
                setLookup(value);
            }}
            placeholder={
              kind === "cost-center"
                ? "Cost-center code…"
                : `${titleCase(kind)} id (UUID)…`
            }
            autoCapitalize="none"
          />
        </View>
      </CardShell>
      {active.error ? (
        <CardShell title="Lookup failed" subtitle={queryError(active.error)}>
          <NText variant="small" color={colors.textTertiary}>
            Check the id — `{lookup}` — or retry.
          </NText>
        </CardShell>
      ) : null}
      {kind === "project" && p ? (
        <CardShell
          title={`${p.code} — ${p.name}`}
          subtitle={titleCase(p.lifecycle)}
        >
          <Kv label="Project" value={p.project_id} />
          <Kv label="Currency" value={p.currency} />
          <Kv label="Start" value={fmtDate(p.start_date)} />
          <Kv label="End" value={fmtDate(p.end_date)} />
          <Kv label="Cost center" value={shortId(p.cost_center_id)} />
          <Kv label="Customer" value={shortId(p.customer_party_id)} />
          <Kv label="Created" value={fmtDateTime(p.created_at)} />
        </CardShell>
      ) : null}
      {kind === "cost-center" && cc ? (
        <CardShell
          title={`${cc.code} — ${cc.name}`}
          subtitle={titleCase(cc.lifecycle)}
        >
          <Kv label="Cost center" value={cc.cost_center_id} />
          <Kv label="Manager" value={shortId(cc.manager_id)} />
          <Kv label="Created" value={fmtDateTime(cc.created_at)} />
        </CardShell>
      ) : null}
      {kind === "budget" && b ? (
        <CardShell
          title={b.name}
          subtitle={`${titleCase(b.lifecycle)} · enforcement ${titleCase(b.enforcement)}`}
        >
          <Kv label="Limit" value={money(b.limit_amount)} />
          <Kv label="Committed" value={money(b.committed)} />
          <Kv label="Accrued" value={money(b.accrued)} />
          <Kv label="Invoiced" value={money(b.invoiced)} />
          <Kv label="Paid" value={money(b.paid)} />
          <Kv label="Released" value={money(b.released)} />
          <Kv
            label="Period"
            value={`${fmtDate(b.period_start)} → ${fmtDate(b.period_end)}`}
          />
        </CardShell>
      ) : null}
      {kind === "wip" && w ? (
        <CardShell
          title={`WIP ${titleCase(w.kind)}`}
          subtitle={`As of ${fmtDate(w.as_of)}`}
        >
          <Kv label="Evaluation" value={w.evaluation_id} />
          <Kv label="Project" value={shortId(w.project_id)} />
          <Kv label="Cost" value={money(w.cost_total)} />
          <Kv label="Billed" value={money(w.billed_total)} />
          <Kv label="WIP" value={money(w.wip_amount)} />
          <Kv label="Approval" value={shortId(w.approval_id)} />
        </CardShell>
      ) : null}
      {lookup == null && !active.isLoading ? (
        <CardShell title="Nothing to show">
          <NText
            variant="small"
            color={colors.textSecondary}
            style={{ paddingHorizontal: 12 }}
          >
            There is no project list read in the v2 API yet — open a project,
            budget or WIP evaluation by id above.
          </NText>
        </CardShell>
      ) : null}
    </ScreenShell>
  );
}
