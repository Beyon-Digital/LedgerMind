import React, { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  DataCard,
  Kv,
  ListRow,
  NText,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  getAssetProfile,
  getAssetScheduleCurrentVersion,
  listAssetSchedules,
  listLeaseProfiles,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";

/** `screen.assets` — "Assets and schedules": depreciation schedules and
 * adapter profiles discovered through `assets/list_schedules` +
 * `assets/list_profiles`; tapping a row inspects its live version. */
export function AssetsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [lookup, setLookup] = useState<{
    kind: "schedule" | "profile";
    id: string;
  } | null>(null);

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
    queryFn: ({ signal }) =>
      getAssetScheduleCurrentVersion(lookup!.id, { signal }),
  });
  const profile = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-profile", lookup?.id],
    staleTime: stale.accounts,
    enabled: lookup?.kind === "profile",
    queryFn: ({ signal }) => getAssetProfile(lookup!.id, { signal }),
  });
  const activeError =
    lookup?.kind === "schedule" ? schedule.error : profile.error;
  const s = schedule.data;
  const pr = profile.data;

  return (
    <ScreenShell route="/assets" title="Fixed assets">
      <DataCard
        icon="calendar"
        title="Schedules"
        subtitle="Depreciation schedules — tap one for its live version."
        loading={schedules.isLoading}
        error={
          schedules.error ? { message: queryError(schedules.error) } : null
        }
        onRetry={() => void schedules.refetch()}
        empty={{
          title: "No schedules",
          body: "Setup commands create depreciation schedules.",
        }}
      >
        {(schedules.data?.items ?? []).map((r) => (
          <ListRow
            key={r.schedule_id}
            icon="calendar"
            title={`Schedule ${shortId(r.schedule_id)}`}
            subtitle={`${titleCase(r.subject_kind)} ${shortId(r.subject_id)} · v${r.current_version}`}
            status={{
              label: titleCase(r.status),
              tone: statusTone(r.status),
            }}
            onPress={() => setLookup({ kind: "schedule", id: r.schedule_id })}
          />
        ))}
      </DataCard>
      <DataCard
        icon="settings"
        title="Depreciation methods"
        subtitle="Lease/valuation adapters — tap one to inspect."
        loading={profiles.isLoading}
        error={profiles.error ? { message: queryError(profiles.error) } : null}
        onRetry={() => void profiles.refetch()}
        empty={{
          title: "No depreciation methods",
          body: "No depreciation methods are set up for this business.",
        }}
      >
        {(profiles.data?.items ?? []).map((r) => (
          <ListRow
            key={r.profile_id}
            icon="settings"
            title={`${r.code} — ${titleCase(r.adapter)}`}
            subtitle={shortId(r.profile_id)}
            status={{
              label: titleCase(r.status),
              tone: statusTone(r.status),
            }}
            onPress={() => setLookup({ kind: "profile", id: r.profile_id })}
          />
        ))}
      </DataCard>
      {activeError ? (
        <CardShell
          icon="warning"
          title="Lookup failed"
          subtitle={queryError(activeError)}
        >
          <NText variant="small" color={colors.textTertiary}>
            Check the selection — `{lookup?.id}` — or retry.
          </NText>
        </CardShell>
      ) : null}
      {lookup?.kind === "schedule" && s ? (
        <CardShell
          icon="calendar"
          title={`Schedule ${shortId(s.schedule_id)}`}
          subtitle={`Version ${s.version} · effective ${fmtDate(s.effective_from)}`}
        >
          <Kv label="Schedule" value={s.schedule_id} />
          <Kv label="Version" value={String(s.version)} />
          <Kv label="Method" value={titleCase(s.method)} />
          <Kv label="Effective" value={fmtDate(s.effective_from)} />
          <Kv label="Spec digest" value={shortId(s.spec_digest)} />
          <Kv label="Approval" value={shortId(s.approval_id)} />
        </CardShell>
      ) : null}
      {lookup?.kind === "profile" && pr ? (
        <CardShell
          icon="settings"
          title={`${pr.code} — ${titleCase(pr.adapter)}`}
          subtitle={titleCase(pr.status)}
        >
          <Kv label="Profile" value={pr.profile_id} />
          <Kv label="Adapter" value={pr.adapter} />
          <Kv label="Status" value={titleCase(pr.status)} />
          <Kv
            label="Capabilities"
            value={
              pr.capabilities != null
                ? JSON.stringify(pr.capabilities).slice(0, 120)
                : "—"
            }
          />
        </CardShell>
      ) : null}
    </ScreenShell>
  );
}
