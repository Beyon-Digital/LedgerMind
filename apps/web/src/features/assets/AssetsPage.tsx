//! `screen.assets` (expert-workbench) — "Assets and schedules": depreciation
//! schedules and lease-adapter profiles discovered through
//! `assets/list_schedules` + `assets/list_profiles`; picking a row opens the
//! inspector (`current_version?schedule_id` / `get_profile?profile_id`).

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import type { IconName } from "@finops/icons";
import { Badge, CardShell } from "@finops/ui";
import { Disclosure, EmptyState, IconChip } from "@finops/ui/primitives";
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
  listAssetSchedules,
  listLeaseProfiles,
  type AssetProfileRow,
  type AssetScheduleRow,
  type AssetScheduleVersionRow,
} from "../../lib/workbench";
import type { JsonRecord } from "@finops/api-client";

/** What each schedule is for. */
const SUBJECT_ICON: Record<string, IconName> = {
  ASSET: "assets",
  PREPAID: "calendar",
  ACCRUAL: "clock",
  LEASE: "workspace",
};

function specLines(spec: AssetScheduleVersionRow["spec"]): Array<[string, string]> {
  if (spec == null || typeof spec !== "object" || Array.isArray(spec)) return [];
  return Object.entries(spec as JsonRecord).map(([k, v]) => [
    titleCase(k.replace(/_/g, " ")),
    v == null ? "—" : typeof v === "object" ? JSON.stringify(v) : String(v),
  ]);
}

export function AssetsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [lookup, setLookup] = useState<{ kind: "schedule" | "profile"; id: string } | null>(null);
  const [schedFilter, setSchedFilter] = useState("");
  const [profFilter, setProfFilter] = useState("");

  const schedules = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-schedules"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listAssetSchedules({ signal }),
  });
  const profiles = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-profiles"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listLeaseProfiles({ signal }),
  });
  const schedule = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-schedule", lookup?.id],
    staleTime: stale.accounts,
    enabled: lookup?.kind === "schedule",
    queryFn: ({ signal }) => getAssetScheduleCurrentVersion(lookup!.id, { signal }),
  });
  const profile = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-profile", lookup?.id],
    staleTime: stale.accounts,
    enabled: lookup?.kind === "profile",
    queryFn: ({ signal }) => getAssetProfile(lookup!.id, { signal }),
  });

  const schedNeedle = schedFilter.trim().toLowerCase();
  const schedRows = (schedules.data?.items ?? []).filter(
    (r) =>
      schedNeedle === "" ||
      r.schedule_id.toLowerCase().includes(schedNeedle) ||
      r.subject_kind.toLowerCase().includes(schedNeedle) ||
      r.status.toLowerCase().includes(schedNeedle),
  );
  const profNeedle = profFilter.trim().toLowerCase();
  const profRows = (profiles.data?.items ?? []).filter(
    (r) =>
      profNeedle === "" ||
      r.profile_id.toLowerCase().includes(profNeedle) ||
      r.code.toLowerCase().includes(profNeedle) ||
      r.adapter.toLowerCase().includes(profNeedle) ||
      r.status.toLowerCase().includes(profNeedle),
  );

  // What is empty is left out: a card with nothing in it says nothing, and a page
  // with nothing at all says so once. Adapter profiles are setup, so they wait
  // behind one disclosure.
  const hasSchedules = (schedules.data?.items ?? []).length > 0;
  const hasProfiles = (profiles.data?.items ?? []).length > 0;
  const showSchedules = schedules.isLoading || schedules.error != null || hasSchedules;
  const showProfiles = profiles.error != null || hasProfiles;
  const nothingHere = !showSchedules && !showProfiles && !profiles.isLoading;

  const s = schedule.data;
  const pr = profile.data;
  const activeError = lookup?.kind === "schedule" ? schedule.error : profile.error;

  return (
    <Workbench title="Fixed assets">
      {nothingHere ? <EmptyState icon="assets" message="No assets yet." /> : null}
      {showSchedules ? (
        <TableCard<AssetScheduleRow>
          title="Schedules"
          columns={[
            { label: "Schedule", width: "130px", render: (r) => shortId(r.schedule_id) },
            {
              label: "Subject",
              width: "150px",
              render: (r) => (
                <span className="flex items-center gap-2">
                  <IconChip icon={SUBJECT_ICON[r.subject_kind] ?? "document"} size="sm" />
                  {titleCase(r.subject_kind)}
                </span>
              ),
            },
            { label: "Subject id", width: "130px", render: (r) => shortId(r.subject_id) },
            { label: "Source", width: "110px", render: (r) => titleCase(r.source_kind) },
            {
              label: "Status",
              width: "90px",
              render: (r) => <Badge tone={statusTone(r.status)}>{titleCase(r.status)}</Badge>,
            },
            {
              label: "Version",
              width: "80px",
              align: "right",
              render: (r) => `v${r.current_version}`,
            },
          ]}
          rows={schedRows}
          getKey={(r) => r.schedule_id}
          onRowClick={(r) => setLookup({ kind: "schedule", id: r.schedule_id })}
          loading={schedules.isLoading}
          error={schedules.error ? queryError(schedules.error) : null}
          onRetry={() => void schedules.refetch()}
          emptyTitle="No schedules"
          filter={{
            search: schedFilter,
            onSearchChange: setSchedFilter,
            searchPlaceholder: "Filter schedules…",
          }}
        />
      ) : null}

      {showProfiles ? (
        <Disclosure summary="Depreciation methods">
          <TableCard<AssetProfileRow>
            icon="settings"
            title="Depreciation methods"
            columns={[
              { label: "Code", width: "130px", render: (r) => r.code },
              { label: "Method", width: "1fr", render: (r) => titleCase(r.adapter) },
              {
                label: "Status",
                width: "90px",
                render: (r) => <Badge tone={statusTone(r.status)}>{titleCase(r.status)}</Badge>,
              },
              { label: "Method id", width: "110px", render: (r) => shortId(r.profile_id) },
            ]}
            rows={profRows}
            getKey={(r) => r.profile_id}
            onRowClick={(r) => setLookup({ kind: "profile", id: r.profile_id })}
            loading={profiles.isLoading}
            error={profiles.error ? queryError(profiles.error) : null}
            onRetry={() => void profiles.refetch()}
            emptyTitle="No depreciation methods"
            filter={{
              search: profFilter,
              onSearchChange: setProfFilter,
              searchPlaceholder: "Filter methods…",
            }}
          />
        </Disclosure>
      ) : null}

      {activeError ? (
        <CardShell icon="warning" title="Lookup failed" subtitle={queryError(activeError)}>
          <div style={{ padding: "4px 16px 14px" }}>
            <Badge tone="danger">{`Couldn't load ${lookup?.id ?? ""}`}</Badge>
          </div>
        </CardShell>
      ) : null}

      {lookup?.kind === "schedule" && s ? (
        <>
          <CardShell
            icon="calendar"
            title={`Schedule ${shortId(s.schedule_id)}`}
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
            icon="file"
            title="Schedule spec"
            columns={[
              { label: "Field", width: "180px", render: (r: [string, string]) => r[0] },
              { label: "Value", width: "2fr", render: (r: [string, string]) => r[1] },
            ]}
            rows={specLines(s.spec)}
            getKey={(r) => r[0]}
            emptyTitle="No spec"
          />
        </>
      ) : null}

      {lookup?.kind === "profile" && pr ? (
        <CardShell
          icon="assets"
          title={`${pr.code} — ${titleCase(pr.adapter)}`}
          aside={<Badge tone={statusTone(pr.status)}>{titleCase(pr.status)}</Badge>}
        >
          <FactGrid
            facts={[
              { label: "Profile", value: pr.profile_id },
              { label: "Method", value: pr.adapter },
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
    </Workbench>
  );
}
