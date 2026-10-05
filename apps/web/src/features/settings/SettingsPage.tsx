import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  CardShell,
  FormField,
  KPIGrid,
  MetricCard,
  Modal,
  PageHeader,
  Select,
  Segmented,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import {
  accountingApi,
  type Account,
  type TaxPack,
  type TaxRegistration,
  type TaxResolveSuggestion,
} from "../../lib/accounting-api";
import { activeTenantId } from "../../lib/active-workspace";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import {
  authConfigured,
  beginCloudConnect,
  disconnectCloud,
  localStatus,
} from "../../lib/auth";
import {
  invalidateTaxWrites,
  stale,
  workspaceKeys,
} from "../../lib/query";
import { isLocalRuntime } from "../../lib/runtime-config";
import { useTheme, type ThemeMode } from "../../design-system/theme";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";

function EnableTaxPackModal({
  pack,
  accounts,
  open,
  onClose,
}: {
  pack: TaxPack;
  accounts: Account[];
  open: boolean;
  onClose: () => void;
}): React.JSX.Element {
  const liabilityAccounts = accounts.filter((a) => a.account_type === "LIABILITY");
  const [registrationNumber, setRegistrationNumber] = useState("");
  const [jurisdiction, setJurisdiction] = useState(pack.jurisdictions[0]?.id ?? "");
  const [accountMap, setAccountMap] = useState<Record<string, string>>({});
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const enable = useMutation({
    mutationFn: () =>
      accountingApi.enableTaxPack({
        pack_id: pack.pack_id,
        jurisdiction: jurisdiction || pack.jurisdictions[0]?.id || pack.pack_id,
        registration_number: registrationNumber.trim() || undefined,
        account_map: Object.keys(accountMap).length ? accountMap : undefined,
      }),
    onSuccess: () => invalidateTaxWrites(queryClient, activeTenantId() ?? "default"),
  });
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError("");
    try {
      await enable.mutateAsync();
      onClose();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Tax pack could not be enabled.");
    }
  };
  return (
    <Modal
      open={open}
      title={`Enable ${pack.display_name}`}
      description={pack.registration_label}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form="enable-pack-form" loading={enable.isPending}>
            Enable pack
          </Button>
        </>
      }
    >
      <form id="enable-pack-form" className="lm-form" onSubmit={submit}>
        <FormField label={pack.registration_label || "Registration number"}>
          <TextField
            value={registrationNumber}
            onChange={(e) => setRegistrationNumber(e.currentTarget.value)}
            placeholder={pack.registration_hint ?? "Registration / permit number"}
            autoFocus
          />
        </FormField>
        {pack.jurisdictions.length > 0 ? (
          <FormField label="Jurisdiction">
            <Select
              value={jurisdiction}
              onChange={(e) => setJurisdiction(e.currentTarget.value)}
            >
              {pack.jurisdictions.map((j) => (
                <option key={j.id} value={j.id}>
                  {j.name} · {j.code_count} codes
                </option>
              ))}
            </Select>
          </FormField>
        ) : (
          <FormField label="Jurisdiction" required>
            <TextField
              required
              value={jurisdiction}
              onChange={(e) => setJurisdiction(e.currentTarget.value)}
              placeholder="e.g. MH, CA"
            />
          </FormField>
        )}
        {pack.account_roles.map((role) => (
          <FormField
            key={role.role}
            label={role.suggested_name}
            hint={`Suggested account ${role.suggested_number} (${role.account_type})`}
          >
            <Select
              value={accountMap[role.role] ?? ""}
              onChange={(e) =>
                setAccountMap((m) => {
                  const next = { ...m };
                  if (e.currentTarget.value) next[role.role] = e.currentTarget.value;
                  else delete next[role.role];
                  return next;
                })
              }
            >
              <option value="">Auto-create {role.suggested_number}</option>
              {liabilityAccounts.concat(accounts.filter((a) => a.account_type === "EXPENSE")).map((a) => (
                <option key={a.id} value={a.account_number}>
                  {a.account_number} · {a.account_name}
                </option>
              ))}
            </Select>
          </FormField>
        ))}
        {pack.notes ? (
          <Text variant="caption" color="tertiary">
            {pack.notes}
          </Text>
        ) : null}
        {error ? (
          <Surface tone="secondary" radius="md" style={{ padding: 10 }} role="alert">
            <Text variant="small" style={{ color: "var(--lm-danger-default)" }}>
              {error}
            </Text>
          </Surface>
        ) : null}
      </form>
    </Modal>
  );
}

function TaxResolvePreview({ registrations }: { registrations: TaxRegistration[] }): React.JSX.Element | null {
  const [registrationId, setRegistrationId] = useState("");
  const [jurisdiction, setJurisdiction] = useState("");
  const [documentDate, setDocumentDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [direction, setDirection] = useState("debit");
  const [suggestions, setSuggestions] = useState<TaxResolveSuggestion[] | null>(null);
  const [error, setError] = useState("");
  const resolve = useMutation({
    mutationFn: () =>
      accountingApi.resolveTax({
        registration_id: registrationId || undefined,
        jurisdiction: jurisdiction || undefined,
        document_date: documentDate || undefined,
        direction: direction || undefined,
      }),
  });
  if (registrations.length === 0) return null;
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError("");
    setSuggestions(null);
    try {
      const result = await resolve.mutateAsync();
      setSuggestions(result.suggestions);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Could not resolve tax.");
    }
  };
  return (
    <CardShell title="Preview tax resolution" subtitle="See which codes and rates apply before you post.">
      <form className="lm-form" onSubmit={submit}>
        <div className="lm-form-grid" style={{ gridTemplateColumns: "1fr 1fr" }}>
          <FormField label="Registration">
            <Select
              value={registrationId}
              onChange={(e) => setRegistrationId(e.currentTarget.value)}
            >
              <option value="">Any</option>
              {registrations.map((reg) => (
                <option key={reg.id} value={reg.id}>
                  {reg.pack_id} · {reg.registration_number || reg.jurisdiction}
                </option>
              ))}
            </Select>
          </FormField>
          <FormField label="Jurisdiction">
            <TextField
              value={jurisdiction}
              onChange={(e) => setJurisdiction(e.currentTarget.value)}
              placeholder="Optional"
            />
          </FormField>
        </div>
        <div className="lm-form-grid" style={{ gridTemplateColumns: "1fr 1fr" }}>
          <FormField label="Document date">
            <TextField
              type="date"
              value={documentDate}
              onChange={(e) => setDocumentDate(e.currentTarget.value)}
            />
          </FormField>
          <FormField label="Direction">
            <Select value={direction} onChange={(e) => setDirection(e.currentTarget.value)}>
              <option value="debit">Debit</option>
              <option value="credit">Credit</option>
            </Select>
          </FormField>
        </div>
        <div>
          <Button type="submit" variant="secondary" loading={resolve.isPending}>
            Preview
          </Button>
        </div>
      </form>
      {error ? (
        <Surface tone="secondary" radius="md" style={{ padding: 10, marginTop: 10 }} role="alert">
          <Text variant="small" style={{ color: "var(--lm-danger-default)" }}>
            {error}
          </Text>
        </Surface>
      ) : null}
      {suggestions ? (
        <div style={{ marginTop: 12, display: "flex", flexDirection: "column", gap: 6 }}>
          {suggestions.length === 0 ? (
            <Text variant="small" color="tertiary">
              No matching tax codes for this input.
            </Text>
          ) : (
            suggestions.map((s, i) => (
              <Surface key={`${s.code}-${i}`} tone="secondary" radius="md" style={{ padding: "10px 12px" }}>
                <Text variant="smallMedium" color="primary">
                  {s.code}
                  {s.name ? ` · ${s.name}` : ""}
                </Text>
                <Text variant="caption" color="tertiary" style={{ display: "block", marginTop: 2 }}>
                  {s.reason}
                  {s.available ? "" : " · unavailable"}
                </Text>
              </Surface>
            ))
          )}
        </div>
      ) : null}
    </CardShell>
  );
}

function TaxSettingsCard(): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const packs = useQuery({
    queryKey: workspaceKeys.taxPacks(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) => accountingApi.taxPacks({ signal }),
  });
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) => accountingApi.taxRegistrations({ signal }),
  });
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accounts = useQuery({
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  const [enablePack, setEnablePack] = useState<TaxPack | null>(null);
  const disable = useMutation({
    mutationFn: (id: string) => accountingApi.disableTaxRegistration(id),
    onSuccess: () => invalidateTaxWrites(queryClient, tenant),
  });
  const upgrade = useMutation({
    mutationFn: (id: string) => accountingApi.upgradeTaxRegistration(id),
    onSuccess: () => invalidateTaxWrites(queryClient, tenant),
  });
  const error =
    (packs.error && queryError(packs.error)) ||
    (registrations.error && queryError(registrations.error)) ||
    "";
  if (error) {
    return (
      <CardShell
        title="Tax packs"
        subtitle="Enable a jurisdiction pack and LedgerMind keeps codes and rates in sync."
      >
        <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
          <Text variant="small" color="secondary" style={{ flex: 1 }}>
            {error}
          </Text>
          <Button
            size="sm"
            variant="secondary"
            onClick={() => {
              void packs.refetch();
              void registrations.refetch();
            }}
          >
            Retry
          </Button>
        </div>
      </CardShell>
    );
  }
  const regs: TaxRegistration[] = (registrations.data?.registrations ?? []).filter(
    (r) => r.is_active,
  );
  const enabledPackIds = new Set(regs.map((r) => r.pack_id));
  const available = (packs.data?.packs ?? []).filter((p) => !enabledPackIds.has(p.pack_id));
  return (
    <CardShell
      title="Tax packs"
      subtitle="Enable a jurisdiction pack and LedgerMind keeps codes and rates in sync."
    >
      {regs.map((reg) => {
        const pack = packs.data?.packs.find((p) => p.pack_id === reg.pack_id);
        return (
          <Surface
            key={reg.id}
            tone="secondary"
            radius="md"
            style={{
              padding: "10px 12px",
              marginBottom: 8,
              display: "flex",
              gap: 10,
              alignItems: "center",
            }}
          >
            <div style={{ flex: 1, minWidth: 0 }}>
              <Text variant="smallMedium" color="primary">
                {pack?.display_name ?? reg.pack_id} · {reg.jurisdiction}
              </Text>
              <Text variant="caption" color="tertiary" style={{ display: "block", marginTop: 2 }}>
                {reg.registration_number || "Registration recorded"}
                {reg.update_available ? " · Update available" : ""}
              </Text>
            </div>
            {reg.update_available ? (
              <Button size="sm" variant="secondary" onClick={() => upgrade.mutate(reg.id)}>
                Upgrade
              </Button>
            ) : null}
            <Button size="sm" variant="ghost" onClick={() => disable.mutate(reg.id)}>
              Disable
            </Button>
          </Surface>
        );
      })}
      {available.length > 0 ? (
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 4 }}>
          {available.map((pack) => (
            <Button
              key={pack.pack_id}
              variant="secondary"
              size="sm"
              onClick={() => setEnablePack(pack)}
            >
              Enable {pack.display_name}
            </Button>
          ))}
        </div>
      ) : null}
      {regs.length === 0 && available.length === 0 && !packs.isLoading ? (
        <Text variant="small" color="tertiary">
          No tax packs available for this workspace.
        </Text>
      ) : null}
      {enablePack ? (
        <EnableTaxPackModal
          pack={enablePack}
          accounts={accounts.data ?? []}
          open
          onClose={() => setEnablePack(null)}
        />
      ) : null}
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
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) => accountingApi.taxRegistrations({ signal }),
  });
  const workspace =
    tenants.data?.tenant_mappings.find((m) => m.tenant_id === tenant) ??
    tenants.data?.tenant_mappings[0];
  return (
    <div className="lm-page">
      <PageHeader title="Settings" subtitle="Workspace preferences, appearance, and tax." />
      <div className="lm-grid-2">
        <CardShell title="Workspace" subtitle="Local profile pulled from this workspace's settings.">
          <div className="lm-form">
            <FormField label="Workspace name">
              <TextField
                value={workspace?.label ?? workspace?.name ?? (isLocalRuntime() ? "Local workspace" : "")}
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
        <MetricCard
          label="Money out"
          value={overview.data?.money_out ?? "—"}
          footer="This month"
        />
      </KPIGrid>
      <TaxSettingsCard />
      <TaxResolvePreview registrations={registrations.data?.registrations ?? []} />
      <CloudAiCard />
    </div>
  );
}
