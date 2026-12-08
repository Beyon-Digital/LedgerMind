//! UX v2.0.1 lifecycle lane — `screen.settings` ("Settings and access") on
//! native: company profile (entity read), editable workspace preferences
//! (GET/PUT /api/v1/preferences, version-gated), and the read-only access
//! summary (role + granted capabilities — no membership-write API exists).

import React, { useState } from "react";
import { View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  Choice,
  Kv,
  Notice,
  NText,
  Segmented,
  Skeleton,
  useTheme,
  type ThemeMode,
} from "@finops/ui-native";
import { ApiError } from "@finops/api-client";

import {
  getCapabilityScope,
  getEntityProfile,
  getPreferences,
  putPreferences,
  type WorkspacePreferences,
} from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
] as const;

const CURRENCIES = ["INR", "USD", "EUR", "GBP", "AED", "SGD"] as const;
const COUNTRIES: ReadonlyArray<[string, string]> = [
  ["IN", "India"],
  ["US", "United States"],
  ["GB", "United Kingdom"],
  ["AU", "Australia"],
  ["AE", "United Arab Emirates"],
  ["SG", "Singapore"],
];

function CompanyProfileCard(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  return (
    <CardShell
      icon="workspace"
      title="Company profile"
      subtitle="The legal entity and book behind this workspace."
    >
      {profile.isPending ? (
        <Skeleton height={110} radius={12} />
      ) : profile.isError ? (
        <Notice tone="warning" title="Profile unavailable">
          {queryError(profile.error)}
        </Notice>
      ) : profile.data ? (
        <View>
          <Kv label="Entity" value={profile.data.display_name} />
          {profile.data.legal_name ? (
            <Kv label="Legal name" value={profile.data.legal_name} />
          ) : null}
          <Kv
            label="Functional currency"
            value={profile.data.functional_currency || "—"}
          />
          <Kv
            label="Accounting timezone"
            value={profile.data.accounting_timezone || "—"}
          />
          <Kv
            label="Country pack"
            value={profile.data.country_pack_version || "—"}
          />
        </View>
      ) : (
        <NText variant="small" color={colors.textTertiary}>
          No entity profile is bound to this workspace.
        </NText>
      )}
    </CardShell>
  );
}

function PreferencesCard(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const [draft, setDraft] = useState<WorkspacePreferences | null>(null);
  const save = useMutation({
    mutationFn: (input: WorkspacePreferences) =>
      putPreferences(input, prefs.data?.version ?? 0),
    onSuccess: () => {
      setDraft(null);
      void queryClient.invalidateQueries({
        queryKey: workspaceKeys.preferences(tenant),
      });
    },
  });
  const current = draft ?? prefs.data ?? null;
  const field = (patch: Partial<WorkspacePreferences>) => {
    if (!prefs.data) return;
    setDraft({ ...(draft ?? prefs.data), ...patch });
  };
  const countryName = (code: string) =>
    COUNTRIES.find(([c]) => c === code)?.[1] ?? code;

  return (
    <CardShell
      icon="settings"
      title="Preferences"
      subtitle="Currency, country, and how the financial year starts."
      aside={
        current && !draft ? (
          <Button
            variant="ghost"
            size="sm"
            onPress={() => setDraft({ ...current })}
          >
            Edit
          </Button>
        ) : undefined
      }
    >
      {prefs.isPending ? (
        <Skeleton height={150} radius={12} />
      ) : prefs.isError ? (
        <Notice tone="warning" title="Preferences unavailable">
          {queryError(prefs.error)}
        </Notice>
      ) : current ? (
        draft ? (
          <View style={{ gap: 14 }}>
            <View>
              <NText
                variant="small"
                color={colors.textTertiary}
                style={{ marginBottom: 6 }}
              >
                Base currency
              </NText>
              <View style={{ gap: 6 }}>
                {CURRENCIES.map((c) => (
                  <Choice
                    key={c}
                    title={c}
                    selected={draft.base_currency === c}
                    onPress={() => field({ base_currency: c })}
                  />
                ))}
              </View>
            </View>
            <View>
              <NText
                variant="small"
                color={colors.textTertiary}
                style={{ marginBottom: 6 }}
              >
                Country
              </NText>
              <View style={{ gap: 6 }}>
                {COUNTRIES.map(([code, name]) => (
                  <Choice
                    key={code}
                    title={name}
                    selected={draft.country === code}
                    onPress={() => field({ country: code })}
                  />
                ))}
              </View>
            </View>
            <View>
              <NText
                variant="small"
                color={colors.textTertiary}
                style={{ marginBottom: 6 }}
              >
                Financial year starts
              </NText>
              <View style={{ gap: 6 }}>
                {MONTHS.map((label, index) => (
                  <Choice
                    key={label}
                    title={label}
                    selected={draft.fiscal_year_start_month === index + 1}
                    onPress={() =>
                      field({ fiscal_year_start_month: index + 1 })
                    }
                  />
                ))}
              </View>
            </View>
            <View>
              <NText
                variant="small"
                color={colors.textTertiary}
                style={{ marginBottom: 6 }}
              >
                Business type
              </NText>
              <Segmented
                value={draft.business_type}
                onChange={(v) => field({ business_type: v })}
                options={[
                  { value: "service", label: "Services", icon: "tool" },
                  { value: "retail", label: "Products", icon: "package" },
                ]}
              />
            </View>
            {save.isError ? (
              <Notice
                tone={
                  save.error instanceof ApiError && save.error.status === 409
                    ? "warning"
                    : "danger"
                }
                title={
                  save.error instanceof ApiError && save.error.status === 409
                    ? "Preferences changed elsewhere"
                    : "Couldn't save preferences"
                }
              >
                {save.error instanceof ApiError && save.error.status === 409
                  ? "Someone updated these settings since you opened them — reload before editing again."
                  : queryError(save.error)}
              </Notice>
            ) : null}
            <View style={{ flexDirection: "row", gap: 10 }}>
              <Button
                variant="primary"
                style={{ flex: 1 }}
                loading={save.isPending}
                onPress={() => save.mutate(draft)}
              >
                Save preferences
              </Button>
              <Button
                variant="ghost"
                onPress={() => {
                  setDraft(null);
                  save.reset();
                }}
              >
                Cancel
              </Button>
            </View>
          </View>
        ) : (
          <View>
            <Kv label="Base currency" value={current.base_currency} />
            <Kv label="Country" value={countryName(current.country)} />
            <Kv
              label="Financial year starts"
              value={
                MONTHS[current.fiscal_year_start_month - 1] ??
                String(current.fiscal_year_start_month)
              }
            />
            <Kv
              label="Business type"
              value={
                current.business_type === "retail" ? "Products" : "Services"
              }
            />
          </View>
        )
      ) : null}
    </CardShell>
  );
}

function AccessCard(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
  });
  return (
    <CardShell
      icon="shield"
      title="Access"
      subtitle="Your membership and what this workspace lets you do."
    >
      {scope.isPending ? (
        <Skeleton height={90} radius={12} />
      ) : scope.isError ? (
        <Notice tone="warning" title="Access summary unavailable">
          {queryError(scope.error)}
        </Notice>
      ) : scope.data ? (
        <View>
          <Kv label="Your role" value={scope.data.role || "Member"} />
          <NText
            variant="small"
            color={colors.textTertiary}
            style={{ marginTop: 10, marginBottom: 6 }}
          >
            Granted capabilities
          </NText>
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
            {scope.data.granted_capabilities.length > 0 ? (
              scope.data.granted_capabilities.map((cap) => (
                <Badge key={cap} tone="neutral">
                  {cap}
                </Badge>
              ))
            ) : (
              <NText variant="small" color={colors.textTertiary}>
                No explicit capabilities granted.
              </NText>
            )}
          </View>
          <NText
            variant="caption"
            color={colors.textTertiary}
            style={{ marginTop: 14 }}
          >
            Roles and memberships are managed in the identity provider — this
            view is read-only.
          </NText>
        </View>
      ) : null}
    </CardShell>
  );
}

export function SettingsScreen(): React.JSX.Element {
  const { colors, mode, setMode } = useTheme();
  return (
    <ScreenShell route="/settings" title="Settings">
      <View style={{ gap: 14 }}>
        <CompanyProfileCard />
        <AccessCard />
        <PreferencesCard />
        <CardShell
          icon="image"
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
      </View>
    </ScreenShell>
  );
}
