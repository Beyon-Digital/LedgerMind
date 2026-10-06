//! `screen.projects` (expert-workbench) — "Project profitability": the v2
//! `projects.*` reads are get-by-id only (no list read), so the surface
//! inspects a project / cost center / budget / WIP evaluation by id and
//! renders every row the wire carries. Honest empty states explain the
//! id-lookup pattern instead of fabricating a list.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, CardShell, Text } from "@finops/ui";
import { MoneyText } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  Workbench,
  displayMoney,
  fmtDate,
  fmtDateTime,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import { SearchField } from "@finops/ui";
import {
  getCostCenterByCode,
  getProject,
  getProjectBudget,
  getWipEvaluation,
} from "../../lib/workbench";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(v.trim());

type LookupKind = "project" | "cost-center" | "budget" | "wip";

export function ProjectsPage(): React.JSX.Element {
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

  const submit = (v: string) => {
    const value = v.trim();
    if (kind === "cost-center" ? value.length > 0 : isUuid(value)) setLookup(value);
  };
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
    <Workbench
      title="Project profitability"
      subtitle="Projects, budgets and WIP — lookup by id (there is no list read yet)."
    >
      <CardShell
        title="Look up"
        subtitle="Paste an id — project, budget or WIP evaluation UUIDs, or a cost-center code."
        aside={
          <div style={{ display: "flex", gap: 8 }}>
            {(["project", "cost-center", "budget", "wip"] as const).map((k) => (
              <button
                key={k}
                type="button"
                className={`fu-link${kind === k ? " is-active" : ""}`}
                onClick={() => {
                  setKind(k);
                  setLookup(null);
                  setInput("");
                }}
                style={{ fontWeight: kind === k ? 600 : 400 }}
              >
                {k === "project"
                  ? "Project"
                  : k === "cost-center"
                    ? "Cost center"
                    : k === "budget"
                      ? "Budget"
                      : "WIP eval"}
              </button>
            ))}
          </div>
        }
      >
        <div style={{ padding: "4px 16px 14px", maxWidth: 560 }}>
          <SearchField
            placeholder={
              kind === "cost-center" ? "Cost-center code…" : `${titleCase(kind)} id (UUID)…`
            }
            value={input}
            onChange={(e) => {
              setInput(e.currentTarget.value);
              submit(e.currentTarget.value);
            }}
          />
        </div>
      </CardShell>

      {active.error ? (
        <CardShell title="Lookup failed" subtitle={queryError(active.error)}>
          <div style={{ padding: "4px 16px 14px" }}>
            <Text variant="small" color="tertiary">
              Check the id — `{lookup}` — or retry.
            </Text>
          </div>
        </CardShell>
      ) : null}

      {kind === "project" && p ? (
        <CardShell
          title={`${p.code} — ${p.name}`}
          subtitle={`Lifecycle ${titleCase(p.lifecycle)}`}
          aside={<Badge tone={statusTone(p.lifecycle)}>{titleCase(p.lifecycle)}</Badge>}
        >
          <FactGrid
            facts={[
              { label: "Project", value: p.project_id },
              { label: "Currency", value: p.currency },
              { label: "Start", value: fmtDate(p.start_date) },
              { label: "End", value: fmtDate(p.end_date) },
              { label: "Cost center", value: shortId(p.cost_center_id) },
              { label: "Customer", value: shortId(p.customer_party_id) },
              { label: "Rate profile", value: shortId(p.default_rate_profile_id) },
              { label: "Privacy", value: pick(p.privacy) },
              { label: "Created", value: fmtDateTime(p.created_at) },
            ]}
          />
        </CardShell>
      ) : null}

      {kind === "cost-center" && cc ? (
        <CardShell
          title={`${cc.code} — ${cc.name}`}
          aside={<Badge tone={statusTone(cc.lifecycle)}>{titleCase(cc.lifecycle)}</Badge>}
        >
          <FactGrid
            facts={[
              { label: "Cost center", value: cc.cost_center_id },
              { label: "Manager", value: shortId(cc.manager_id) },
              { label: "Created", value: fmtDateTime(cc.created_at) },
            ]}
          />
        </CardShell>
      ) : null}

      {kind === "budget" && b ? (
        <CardShell
          title={b.name}
          subtitle={`Lifecycle ${titleCase(b.lifecycle)} · enforcement ${titleCase(b.enforcement)}`}
          aside={<Badge tone={statusTone(b.lifecycle)}>{titleCase(b.lifecycle)}</Badge>}
        >
          <FactGrid
            facts={[
              { label: "Budget", value: b.budget_id },
              { label: "Project", value: shortId(b.project_id) },
              {
                label: "Limit",
                value: <MoneyText amount={displayMoney(b.limit_amount)} currency={b.currency} />,
              },
              {
                label: "Committed",
                value: <MoneyText amount={displayMoney(b.committed)} currency={b.currency} />,
              },
              {
                label: "Accrued",
                value: <MoneyText amount={displayMoney(b.accrued)} currency={b.currency} />,
              },
              {
                label: "Invoiced",
                value: <MoneyText amount={displayMoney(b.invoiced)} currency={b.currency} />,
              },
              {
                label: "Paid",
                value: <MoneyText amount={displayMoney(b.paid)} currency={b.currency} />,
              },
              {
                label: "Released",
                value: <MoneyText amount={displayMoney(b.released)} currency={b.currency} />,
              },
              { label: "Period", value: `${fmtDate(b.period_start)} → ${fmtDate(b.period_end)}` },
            ]}
          />
        </CardShell>
      ) : null}

      {kind === "wip" && w ? (
        <CardShell title={`WIP ${titleCase(w.kind)}`} subtitle={`As of ${fmtDate(w.as_of)}`}>
          <FactGrid
            facts={[
              { label: "Evaluation", value: w.evaluation_id },
              { label: "Project", value: shortId(w.project_id) },
              { label: "Policy", value: shortId(w.policy_id) },
              {
                label: "Cost",
                value: <MoneyText amount={displayMoney(w.cost_total)} currency={w.currency} />,
              },
              {
                label: "Billed",
                value: <MoneyText amount={displayMoney(w.billed_total)} currency={w.currency} />,
              },
              {
                label: "WIP",
                value: <MoneyText amount={displayMoney(w.wip_amount)} currency={w.currency} />,
              },
              { label: "Approval", value: shortId(w.approval_id) },
              { label: "Created", value: fmtDateTime(w.created_at) },
            ]}
          />
        </CardShell>
      ) : null}

      {lookup == null && !active.isLoading ? (
        <CardShell title="Nothing to show">
          <div style={{ padding: "4px 16px 14px" }}>
            <Text variant="body" color="secondary">
              There is no project list read in the v2 API yet — open a project, budget or WIP
              evaluation by id above. Requisitions and bills that carry a project land here.
            </Text>
          </div>
        </CardShell>
      ) : null}
    </Workbench>
  );
}
