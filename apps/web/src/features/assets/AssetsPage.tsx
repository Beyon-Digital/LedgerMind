//! `screen.assets` (expert-workbench) — "Assets and schedules": the v2
//! `assets.*` reads are id-lookups only (`current_version?schedule_id`,
//! `get_version?schedule_version_id`, `get_profile?profile_id`), so the
//! surface inspects a depreciation schedule's live version and adapter
//! profiles by id with honest empty states.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, CardShell, SearchField, Text } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  fmtDate,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import {
  getAssetProfile,
  getAssetScheduleCurrentVersion,
  type AssetScheduleVersionRow,
} from "../../lib/workbench";
import type { JsonRecord } from "@finops/api-client";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(v.trim());

type LookupKind = "schedule" | "profile";

function specLines(spec: AssetScheduleVersionRow["spec"]): Array<[string, string]> {
  if (spec == null || typeof spec !== "object" || Array.isArray(spec)) return [];
  return Object.entries(spec as JsonRecord).map(([k, v]) => [
    titleCase(k.replace(/_/g, " ")),
    v == null ? "—" : typeof v === "object" ? JSON.stringify(v) : String(v),
  ]);
}

export function AssetsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [kind, setKind] = useState<LookupKind>("schedule");
  const [input, setInput] = useState("");
  const [lookup, setLookup] = useState<string | null>(null);

  const schedule = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-schedule", lookup],
    staleTime: stale.accounts,
    enabled: kind === "schedule" && lookup != null,
    queryFn: ({ signal }) => getAssetScheduleCurrentVersion(lookup as string, { signal }),
  });
  const profile = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-profile", lookup],
    staleTime: stale.accounts,
    enabled: kind === "profile" && lookup != null,
    queryFn: ({ signal }) => getAssetProfile(lookup as string, { signal }),
  });

  const submit = (v: string) => {
    const value = v.trim();
    if (isUuid(value)) setLookup(value);
  };
  const active = kind === "schedule" ? schedule : profile;
  const s = schedule.data;
  const pr = profile.data;

  return (
    <Workbench
      title="Assets & schedules"
      subtitle="Depreciation schedules and adapter profiles — lookup by id (there is no list read yet)."
    >
      <CardShell
        title="Look up"
        subtitle="Paste a schedule id to see its live version, or an adapter profile id."
        aside={
          <div style={{ display: "flex", gap: 8 }}>
            {(["schedule", "profile"] as const).map((k) => (
              <button
                key={k}
                type="button"
                className="fu-link"
                onClick={() => {
                  setKind(k);
                  setLookup(null);
                  setInput("");
                }}
                style={{ fontWeight: kind === k ? 600 : 400 }}
              >
                {k === "schedule" ? "Schedule" : "Profile"}
              </button>
            ))}
          </div>
        }
      >
        <div style={{ padding: "4px 16px 14px", maxWidth: 560 }}>
          <SearchField
            placeholder={kind === "schedule" ? "Schedule id (UUID)…" : "Profile id (UUID)…"}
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

      {kind === "schedule" && s ? (
        <>
          <CardShell
            title={`Schedule ${shortId(s.schedule_id)}`}
            subtitle={`Version ${s.version} · effective ${fmtDate(s.effective_from)}`}
            aside={<Badge tone="neutral">v{s.version}</Badge>}
          >
            <FactGrid
              facts={[
                { label: "Schedule", value: s.schedule_id },
                { label: "Version", value: String(s.version) },
                { label: "Method", value: titleCase(s.method) },
                { label: "Effective", value: fmtDate(s.effective_from) },
                { label: "Spec digest", value: shortId(s.spec_digest) },
                { label: "Approval", value: shortId(s.approval_id) },
              ]}
            />
          </CardShell>
          <TableCard
            title="Schedule spec"
            subtitle="Depreciation parameters carried by this version."
            columns={[
              { label: "Field", width: "180px", render: (r: [string, string]) => r[0] },
              { label: "Value", width: "2fr", render: (r: [string, string]) => r[1] },
            ]}
            rows={specLines(s.spec)}
            getKey={(r) => r[0]}
            emptyTitle="No spec"
            emptyBody="This schedule version carries no spec payload."
          />
        </>
      ) : null}

      {kind === "profile" && pr ? (
        <CardShell
          title={`${pr.code} — ${titleCase(pr.adapter)}`}
          aside={<Badge tone={statusTone(pr.status)}>{titleCase(pr.status)}</Badge>}
        >
          <FactGrid
            facts={[
              { label: "Profile", value: pr.profile_id },
              { label: "Adapter", value: pr.adapter },
              { label: "Code", value: pr.code },
              { label: "Status", value: titleCase(pr.status) },
              {
                label: "Capabilities",
                value:
                  pr.capabilities != null ? JSON.stringify(pr.capabilities).slice(0, 120) : "—",
              },
              { label: "Version", value: String(pr.row_version) },
            ]}
          />
        </CardShell>
      ) : null}

      {lookup == null && !active.isLoading ? (
        <CardShell title="Nothing to show">
          <div style={{ padding: "4px 16px 14px" }}>
            <Text variant="body" color="secondary">
              The v2 asset surface is id-lookup only for now — schedules and adapter profiles are
              created by setup commands and linked from here.
            </Text>
          </div>
        </CardShell>
      ) : null}
    </Workbench>
  );
}
