import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  FormField,
  ListRow,
  MetricCard,
  NText,
  Segmented,
  Surface,
  TextField,
  useTheme,
  type ThemeMode,
} from "@finops/ui-native";

import {
  accountingApi,
  type Account,
  type TaxPack,
  type TaxResolveSuggestion,
} from "../../lib/api";
import { activeTenantId } from "../../lib/workspace";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { invalidateTaxWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";

function EnableTaxPackSheet({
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
  const { colors } = useTheme();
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
  const submit = async () => {
    setError("");
    try {
      await enable.mutateAsync();
      onClose();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Tax pack could not be enabled.");
    }
  };
  const mappable = accounts.filter(
    (a) => a.account_type === "LIABILITY" || a.account_type === "EXPENSE",
  );

  return (
    <Sheet
      open={open}
      title={`Enable ${pack.display_name}`}
      subtitle={pack.registration_label}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          <Button onPress={() => void submit()} loading={enable.isPending}>
            Enable pack
          </Button>
        </>
      }
    >
      <FormField label={pack.registration_label || "Registration number"}>
        <TextField
          value={registrationNumber}
          onChangeText={setRegistrationNumber}
          placeholder={pack.registration_hint ?? "Registration / permit number"}
          autoFocus
        />
      </FormField>
      {pack.jurisdictions.length > 1 ? (
        <FormField label="Jurisdiction">
          <View style={{ gap: 4 }}>
            {pack.jurisdictions.map((j) => (
              <ListRow
                key={j.id}
                title={j.name}
                subtitle={`${j.code_count} codes`}
                status={
                  j.id === jurisdiction ? { label: "Selected", tone: "accent" } : undefined
                }
                onPress={() => setJurisdiction(j.id)}
              />
            ))}
          </View>
        </FormField>
      ) : null}
      {pack.account_roles.map((role) => (
        <FormField
          key={role.role}
          label={role.suggested_name}
          hint={`Auto-creates account ${role.suggested_number} (${role.account_type}) unless you map an existing one.`}
        >
          <View style={{ gap: 4 }}>
            <ListRow
              title={`Auto-create ${role.suggested_number}`}
              status={
                !(role.role in accountMap)
                  ? { label: "Selected", tone: "accent" }
                  : undefined
              }
              onPress={() =>
                setAccountMap((m) => {
                  const next = { ...m };
                  delete next[role.role];
                  return next;
                })
              }
            />
            {mappable.map((a) => (
              <ListRow
                key={a.id}
                title={`${a.account_number} · ${a.account_name}`}
                status={
                  accountMap[role.role] === a.account_number
                    ? { label: "Selected", tone: "accent" }
                    : undefined
                }
                onPress={() => setAccountMap((m) => ({ ...m, [role.role]: a.account_number }))}
              />
            ))}
          </View>
        </FormField>
      ))}
      {pack.notes ? (
        <NText variant="caption" color={colors.textTertiary}>
          {pack.notes}
        </NText>
      ) : null}
      {error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {error}
        </NText>
      ) : null}
    </Sheet>
  );
}

function TaxSettingsCard(): React.JSX.Element | null {
  const { colors } = useTheme();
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
  if (error) return null;
  const regs = (registrations.data?.registrations ?? []).filter((r) => r.is_active);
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
            radius={12}
            style={{ padding: 12, marginBottom: 8 }}
          >
            <View style={{ flex: 1 }}>
              <NText variant="smallMedium" color={colors.textPrimary}>
                {pack?.display_name ?? reg.pack_id} · {reg.jurisdiction}
              </NText>
              <NText variant="caption" color={colors.textTertiary} style={{ marginTop: 2 }}>
                {reg.registration_number || "Registration recorded"}
                {reg.update_available ? " · Update available" : ""}
              </NText>
            </View>
            <View style={{ flexDirection: "row", gap: 8, marginTop: 8 }}>
              {reg.update_available ? (
                <Button size="sm" variant="secondary" onPress={() => upgrade.mutate(reg.id)}>
                  Upgrade
                </Button>
              ) : null}
              <Button size="sm" variant="ghost" onPress={() => disable.mutate(reg.id)}>
                Disable
              </Button>
            </View>
          </Surface>
        );
      })}
      {available.length > 0 ? (
        <View style={{ flexDirection: "row", gap: 8, flexWrap: "wrap", marginTop: 4 }}>
          {available.map((pack) => (
            <Button key={pack.pack_id} variant="secondary" size="sm" onPress={() => setEnablePack(pack)}>
              Enable {pack.display_name}
            </Button>
          ))}
        </View>
      ) : null}
      {regs.length === 0 && available.length === 0 && !packs.isLoading ? (
        <NText variant="small" color={colors.textTertiary}>
          No tax packs available for this workspace.
        </NText>
      ) : null}
      {enablePack ? (
        <EnableTaxPackSheet
          pack={enablePack}
          accounts={accounts.data ?? []}
          open
          onClose={() => setEnablePack(null)}
        />
      ) : null}
    </CardShell>
  );
}

function TaxResolvePreview({ hasRegistrations }: { hasRegistrations: boolean }): React.JSX.Element | null {
  const { colors } = useTheme();
  const [jurisdiction, setJurisdiction] = useState("");
  const [documentDate, setDocumentDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [direction, setDirection] = useState<"debit" | "credit">("debit");
  const [suggestions, setSuggestions] = useState<TaxResolveSuggestion[] | null>(null);
  const [error, setError] = useState("");
  const resolve = useMutation({
    mutationFn: () =>
      accountingApi.resolveTax({
        jurisdiction: jurisdiction || undefined,
        document_date: documentDate || undefined,
        direction: direction || undefined,
      }),
  });
  if (!hasRegistrations) return null;
  const submit = async () => {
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
      <FormField label="Jurisdiction">
        <TextField value={jurisdiction} onChangeText={setJurisdiction} placeholder="Optional" />
      </FormField>
      <FormField label="Document date">
        <TextField value={documentDate} onChangeText={setDocumentDate} />
      </FormField>
      <FormField label="Direction">
        <Segmented<"debit" | "credit">
          value={direction}
          onChange={setDirection}
          options={[
            { value: "debit", label: "Debit" },
            { value: "credit", label: "Credit" },
          ]}
        />
      </FormField>
      <Button variant="secondary" onPress={() => void submit()} loading={resolve.isPending}>
        Preview
      </Button>
      {error ? (
        <NText variant="small" color={colors.dangerDefault} style={{ marginTop: 8 }}>
          {error}
        </NText>
      ) : null}
      {suggestions ? (
        <View style={{ marginTop: 12, gap: 6 }}>
          {suggestions.length === 0 ? (
            <NText variant="small" color={colors.textTertiary}>
              No matching tax codes for this input.
            </NText>
          ) : (
            suggestions.map((s, i) => (
              <Surface key={`${s.code}-${i}`} tone="secondary" radius={12} style={{ padding: 10 }}>
                <NText variant="smallMedium" color={colors.textPrimary}>
                  {s.code}
                  {s.name ? ` · ${s.name}` : ""}
                </NText>
                <NText variant="caption" color={colors.textTertiary} style={{ marginTop: 2 }}>
                  {s.reason}
                  {s.available ? "" : " · unavailable"}
                </NText>
              </Surface>
            ))
          )}
        </View>
      ) : null}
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
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) => accountingApi.taxRegistrations({ signal }),
  });
  const workspace =
    tenants.data?.tenant_mappings.find((m) => m.tenant_id === tenant) ??
    tenants.data?.tenant_mappings[0];

  return (
    <ScreenShell title="Settings">
      <CardShell title="Workspace" subtitle="This workspace's profile.">
        <FormField label="Workspace name">
          <TextField value={workspace?.label ?? workspace?.name ?? ""} editable={false} />
        </FormField>
        <FormField label="Tenant">
          <TextField value={tenant} editable={false} />
        </FormField>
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
        <NText variant="caption" color={colors.textTertiary} style={{ marginTop: 10 }}>
          Stored on this device.
        </NText>
      </CardShell>
      <View style={styles.metricGrid}>
        <MetricCard label="Money in" value={overview.data?.money_in ?? "—"} footer="This month" style={styles.metric} />
        <MetricCard label="Money out" value={overview.data?.money_out ?? "—"} footer="This month" style={styles.metric} />
      </View>
      <TaxSettingsCard />
      <TaxResolvePreview
        hasRegistrations={
          (registrations.data?.registrations ?? []).some((r) => r.is_active)
        }
      />
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  metricGrid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  metric: { flexBasis: "47%", flexGrow: 1 },
});
