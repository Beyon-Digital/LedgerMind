import React, { useState } from "react";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  DataCard,
  Kv,
  ListRow,
  NText,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useTaxName } from "../../lib/standard-hooks";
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
import { GstReturnScreen } from "./GstReturnScreen";
import { RegistrationsCard } from "./RegistrationsCard";
import { ScreenShell } from "../../components/shell";

/** `screen.tax` — "Tax readiness": extension packs are the v2 tax
 * surface (config_rows carry tax_rate/return_form/numbering/…). Lists
 * packs; tapping one shows its config rows and activation events. */
export function TaxScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const [advanced, setAdvanced] = useState(false);
  const tenant = useActiveTenant();
  const taxName = useTaxName();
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
    <ScreenShell
      route="/tax"
      title={taxName}
      headerAction={
        taxName === "GST"
          ? {
              icon: "clock",
              label: "GST returns",
              onPress: () => router.push("/tax/returns" as never),
            }
          : undefined
      }
    >
      <GstReturnScreen />
      <Button variant="secondary" onPress={() => setAdvanced(!advanced)}>
        {advanced ? "Hide tax setup" : "Tax setup"}
      </Button>
      {advanced ? (
        <>
          <RegistrationsCard />
          <DataCard
            icon="tax"
            title="Packs"
            subtitle="Jurisdiction packs — tap one for rates and forms."
            loading={packs.isLoading}
            error={packs.error ? { message: queryError(packs.error) } : null}
            onRetry={() => void packs.refetch()}
            empty={{
              title: "No packs installed",
              body: "Tax packs are installed per entity — none are registered here yet.",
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
                  <Kv
                    label="Reviewed"
                    value={fmtDateTime(detail.reviewed_at)}
                  />
                  <Kv
                    label="Config rows"
                    value={String((detail.config_rows ?? []).length)}
                  />
                </CardShell>
              ) : null}
              <DataCard
                icon="settings"
                title="Config rows"
                subtitle="Rates, forms, numbering, payment files, reporting maps."
                loading={pack.isLoading}
                error={pack.error ? { message: queryError(pack.error) } : null}
                onRetry={() => void pack.refetch()}
                empty={{
                  title: "No config rows",
                  body: "This pack has no config rows.",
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
                title="Activation events"
                loading={pack.isLoading}
                empty={{
                  title: "No activations",
                  body: "This pack has no activation events.",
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
        </>
      ) : null}
    </ScreenShell>
  );
}
