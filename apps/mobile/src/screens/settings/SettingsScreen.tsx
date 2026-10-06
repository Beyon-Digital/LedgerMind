import React from "react";
import { StyleSheet, View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  FormField,
  MetricCard,
  NText,
  Segmented,
  TextField,
  useTheme,
  type ThemeMode,
} from "@finops/ui-native";

import { accountingApi } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

/** Tax packs + registrations were retired with the v1 financial surface —
 * no canonical tax domain exists (hc10-domain-coverage §129). The card
 * says so instead of rendering a failed-request error. */
function TaxUnavailableCard(): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <CardShell
      title="Tax packs"
      subtitle="Jurisdiction packs, registrations, and tax resolution."
    >
      <NText variant="small" color={colors.textTertiary}>
        Tax packs are not available in this build.
      </NText>
    </CardShell>
  );
}

export function SettingsScreen(): React.JSX.Element {
  const { colors, mode, setMode } = useTheme();
  const tenant = useActiveTenant();
  const overview = useQuery({
    queryKey: workspaceKeys.overview(tenant),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const workspace =
    tenants.data?.tenant_mappings.find((m) => m.tenant_id === tenant) ??
    tenants.data?.tenant_mappings[0];

  return (
    <ScreenShell title="Settings">
      <CardShell title="Workspace" subtitle="This workspace's profile.">
        <FormField label="Workspace name">
          <TextField
            value={workspace?.label ?? workspace?.name ?? ""}
            editable={false}
          />
        </FormField>
        <FormField label="Tenant">
          <TextField value={tenant} editable={false} />
        </FormField>
      </CardShell>
      <CardShell
        title="Appearance"
        subtitle="Light, dark, or match the system."
      >
        <Segmented<ThemeMode>
          value={mode}
          onChange={setMode}
          options={[
            { value: "light", label: "Light" },
            { value: "dark", label: "Dark" },
            { value: "system", label: "System" },
          ]}
        />
        <NText
          variant="caption"
          color={colors.textTertiary}
          style={{ marginTop: 10 }}
        >
          Stored on this device.
        </NText>
      </CardShell>
      <View style={styles.metricGrid}>
        <MetricCard
          label="Money in"
          value={overview.data?.money_in ?? "—"}
          footer="This month"
          style={styles.metric}
        />
        <MetricCard
          label="Money out"
          value={overview.data?.money_out ?? "—"}
          footer="This month"
          style={styles.metric}
        />
      </View>
      <TaxUnavailableCard />
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  metricGrid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  metric: { flexBasis: "47%", flexGrow: 1 },
});
