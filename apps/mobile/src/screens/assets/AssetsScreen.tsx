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
  getAssetProfile,
  getAssetScheduleCurrentVersion,
  shortId,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(
    v.trim(),
  );

type LookupKind = "schedule" | "profile";

/** `screen.assets` — "Assets and schedules": v2 `assets.*` is id-lookup
 * only — a schedule's live version or an adapter profile by id. */
export function AssetsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [kind, setKind] = useState<LookupKind>("schedule");
  const [input, setInput] = useState("");
  const [lookup, setLookup] = useState<string | null>(null);

  const schedule = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-schedule", lookup],
    staleTime: stale.accounts,
    enabled: kind === "schedule" && lookup != null,
    queryFn: ({ signal }) =>
      getAssetScheduleCurrentVersion(lookup as string, { signal }),
  });
  const profile = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "asset-profile", lookup],
    staleTime: stale.accounts,
    enabled: kind === "profile" && lookup != null,
    queryFn: ({ signal }) => getAssetProfile(lookup as string, { signal }),
  });
  const active = kind === "schedule" ? schedule : profile;
  const s = schedule.data;
  const pr = profile.data;

  return (
    <ScreenShell title="Assets">
      <Segmented<LookupKind>
        value={kind}
        onChange={(k) => {
          setKind(k);
          setLookup(null);
          setInput("");
        }}
        options={[
          { value: "schedule", label: "Schedule" },
          { value: "profile", label: "Profile" },
        ]}
      />
      <CardShell
        title="Look up"
        subtitle="Paste a schedule or adapter profile id — there is no list read yet."
      >
        <View style={{ paddingHorizontal: 12, paddingBottom: 10 }}>
          <TextField
            value={input}
            onChangeText={(v) => {
              setInput(v);
              if (isUuid(v)) setLookup(v.trim());
            }}
            placeholder={
              kind === "schedule" ? "Schedule id (UUID)…" : "Profile id (UUID)…"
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
      {kind === "schedule" && s ? (
        <CardShell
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
      {kind === "profile" && pr ? (
        <CardShell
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
      {lookup == null && !active.isLoading ? (
        <CardShell title="Nothing to show">
          <NText
            variant="small"
            color={colors.textSecondary}
            style={{ paddingHorizontal: 12 }}
          >
            Asset schedules and adapter profiles are created by setup commands —
            open one by id above.
          </NText>
        </CardShell>
      ) : null}
    </ScreenShell>
  );
}
