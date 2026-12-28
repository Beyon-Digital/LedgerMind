//! The tax rules in use: each pack, and for the one opened its rates, its forms
//! and when it was switched on. Read only.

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

import { ScreenShell } from "../../components/shell";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  fmtDateTime,
  getExtensionPack,
  listExtensionPacks,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";

export function TaxRulesScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [packKey, setPackKey] = useState<{
    pack_id: string;
    pack_version: string;
  } | null>(null);

  const packs = useQuery({
    queryKey: workspaceKeys.tax(tenant),
    staleTime: stale.taxPacks,
    queryFn: ({ signal }) => listExtensionPacks({ signal }),
  });
  const pack = useQuery({
    queryKey: [
      ...workspaceKeys.tax(tenant),
      "pack",
      packKey?.pack_id,
      packKey?.pack_version,
    ],
    staleTime: stale.taxPacks,
    enabled: packKey != null,
    queryFn: ({ signal }) =>
      getExtensionPack(packKey!.pack_id, packKey!.pack_version, { signal }),
  });
  const detail = pack.data;

  return (
    <ScreenShell route="/tax/rules" title="Tax rules">
      <DataCard
        icon="tax"
        title="Rules in use"
        loading={packs.isLoading}
        error={packs.error ? { message: queryError(packs.error) } : null}
        onRetry={() => void packs.refetch()}
        empty={{
          title: "No tax rules yet",
        }}
      >
        {(packs.data?.items ?? []).map((p) => (
          <ListRow
            key={`${p.pack_id}-${p.pack_version}`}
            icon="tax"
            title={`${p.display_name} ${p.pack_version}`}
            subtitle={`${titleCase(p.kind)} · ${pick(p.jurisdiction)}`}
            status={{
              label: titleCase(p.state),
              tone: statusTone(p.state),
            }}
            onPress={() =>
              setPackKey({
                pack_id: p.pack_id,
                pack_version: p.pack_version,
              })
            }
          />
        ))}
      </DataCard>
      {packKey ? (
        <>
          {detail ? (
            <CardShell
              icon="tax"
              title={`${detail.display_name} ${detail.pack_version}`}
              subtitle={`${pick(detail.jurisdiction)} · compat ${detail.compat_min}–${detail.compat_max}`}
            >
              <Kv label="State" value={titleCase(detail.state)} />
              <Kv label="Manifest" value={shortId(detail.manifest_hash)} />
              <Kv label="Reviewed" value={fmtDateTime(detail.reviewed_at)} />
              <Kv
                label="Rates and forms"
                value={String((detail.config_rows ?? []).length)}
              />
            </CardShell>
          ) : null}
          <DataCard
            icon="settings"
            title="Rates and forms"
            loading={pack.isLoading}
            error={pack.error ? { message: queryError(pack.error) } : null}
            onRetry={() => void pack.refetch()}
            empty={{
              title: "No rates or forms",
            }}
          >
            {(detail?.config_rows ?? []).map((r, i) => (
              <ListRow
                key={`${r.row_key}-${i}`}
                icon="tax"
                title={r.row_key}
                subtitle={`${titleCase(r.row_kind)} · ${pick(r.jurisdiction)} · ${fmtDate(r.effective_from)}${r.effective_to ? ` → ${fmtDate(r.effective_to)}` : ""}`}
              />
            ))}
          </DataCard>
          <DataCard
            icon="clock"
            title="History"
            loading={pack.isLoading}
            empty={{
              title: "Nothing yet",
            }}
          >
            {(detail?.activations ?? []).map((a) => (
              <ListRow
                key={a.activation_id}
                icon="clock"
                title={titleCase(a.event)}
                subtitle={`${pick(a.scope)} · ${fmtDateTime(a.created_at)}`}
              />
            ))}
          </DataCard>
          <NText variant="small" color={colors.textTertiary}>
            Filing is not available.
          </NText>
        </>
      ) : null}
    </ScreenShell>
  );
}
