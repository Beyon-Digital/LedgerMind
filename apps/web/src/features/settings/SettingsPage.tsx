import { useQuery } from "@tanstack/react-query";

import {
  Button,
  CardShell,
  FormField,
  KPIGrid,
  MetricCard,
  PageHeader,
  Segmented,
  Text,
  TextField,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { authConfigured, beginCloudConnect, disconnectCloud, localStatus } from "../../lib/auth";
import { stale, workspaceKeys } from "../../lib/query";
import { isLocalRuntime } from "../../lib/runtime-config";
import { useTheme, type ThemeMode } from "../../design-system/theme";
import { useActiveTenant } from "../../lib/ui-hooks";

/** Tax packs + registrations were retired with the v1 financial surface —
 * no canonical tax domain exists (hc10-domain-coverage §129). The section
 * says so instead of rendering a failed-request error. */
function TaxUnavailableCard(): React.JSX.Element {
  return (
    <CardShell title="Tax packs" subtitle="Jurisdiction packs, registrations, and tax resolution.">
      <Text variant="small" color="tertiary">
        Tax packs are not available in this build.
      </Text>
    </CardShell>
  );
}

function CloudAiCard(): React.JSX.Element | null {
  const status = useQuery({
    queryKey: ["session", "local-status"],
    staleTime: stale.feed,
    queryFn: localStatus,
  });
  if (!isLocalRuntime() || !authConfigured()) return null;
  const connected = !!status.data?.cloud?.connected;
  return (
    <CardShell
      title="Cloud AI"
      subtitle={
        connected
          ? `Connected${status.data?.cloud?.model ? ` — ${status.data.cloud.model}` : ""}`
          : "Disconnected — Copilot uses the local provider."
      }
      aside={
        <Button
          variant={connected ? "ghost" : "secondary"}
          size="sm"
          onClick={() => {
            if (connected) {
              void disconnectCloud().then(() => status.refetch());
            } else {
              void beginCloudConnect();
            }
          }}
        >
          {connected ? "Disconnect" : "Connect"}
        </Button>
      }
    >
      <Text variant="small" color="tertiary">
        OCR and ledger assistance stay under your tenant isolation either way.
      </Text>
    </CardShell>
  );
}

/** SettingsPage — workspace profile, appearance, tax packs + resolve preview. */
export function SettingsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const { mode, setMode } = useTheme();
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
    <div className="lm-page">
      <PageHeader title="Settings" subtitle="Workspace preferences, appearance, and tax." />
      <div className="lm-grid-2">
        <CardShell
          title="Workspace"
          subtitle="Local profile pulled from this workspace's settings."
        >
          <div className="lm-form">
            <FormField label="Workspace name">
              <TextField
                value={
                  workspace?.label ?? workspace?.name ?? (isLocalRuntime() ? "Local workspace" : "")
                }
                readOnly
                aria-label="Workspace name"
              />
            </FormField>
            <FormField label="Tenant">
              <TextField value={tenant} readOnly aria-label="Tenant" />
            </FormField>
          </div>
        </CardShell>
        <CardShell title="Appearance" subtitle="Light, dark, or match the system.">
          <Segmented<ThemeMode>
            value={mode}
            onChange={setMode}
            options={[
              { value: "light", label: "Light" },
              { value: "dark", label: "Dark" },
              { value: "system", label: "System" },
            ]}
          />
          <Text variant="caption" color="tertiary" style={{ display: "block", marginTop: 10 }}>
            Stored per device in this browser.
          </Text>
        </CardShell>
      </div>
      <KPIGrid>
        <MetricCard label="Money in" value={overview.data?.money_in ?? "—"} footer="This month" />
        <MetricCard label="Money out" value={overview.data?.money_out ?? "—"} footer="This month" />
      </KPIGrid>
      <TaxUnavailableCard />
      <CloudAiCard />
    </div>
  );
}
