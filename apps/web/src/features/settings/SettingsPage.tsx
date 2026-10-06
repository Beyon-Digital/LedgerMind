//! UX v2.0.1 lifecycle lane — `screen.settings` ("Settings and access"):
//! company profile (entity read), workspace preferences (GET/PUT
//! /api/v1/preferences with optimistic-concurrency versioning), and the
//! access/role summary (membership + granted capabilities — read-only; there
//! is no membership-write API, see the lane's contract gaps).

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Badge,
  Button,
  CardShell,
  FormField,
  Kv,
  Notice,
  PageHeader,
  Segmented,
  Select,
  Skeleton,
  Text,
} from "@finops/ui";
import { ApiError } from "@finops/api-client";
import {
  getCapabilityScope,
  getEntityProfile,
  getPreferences,
  putPreferences,
  type WorkspacePreferences,
} from "../../lib/preferences";
import { authConfigured, beginCloudConnect, disconnectCloud, localStatus } from "../../lib/auth";
import { stale, workspaceKeys } from "../../lib/query";
import { isLocalRuntime } from "../../lib/runtime-config";
import { useTheme, type ThemeMode } from "../../design-system/theme";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";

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

/** Company profile — the legal entity this workspace's books belong to. */
function CompanyProfileCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  return (
    <CardShell title="Company profile" subtitle="The legal entity and book behind this workspace.">
      {profile.isPending ? (
        <Skeleton height={120} radius={12} />
      ) : profile.isError ? (
        <Notice tone="warning" title="Profile unavailable">
          {queryError(profile.error)}
        </Notice>
      ) : profile.data ? (
        <div>
          <Kv label="Entity" value={profile.data.display_name} />
          {profile.data.legal_name ? (
            <Kv label="Legal name" value={profile.data.legal_name} />
          ) : null}
          <Kv label="Functional currency" value={profile.data.functional_currency || "—"} />
          <Kv label="Accounting timezone" value={profile.data.accounting_timezone || "—"} />
          <Kv label="Country pack" value={profile.data.country_pack_version || "—"} />
        </div>
      ) : (
        <Text variant="small" color="tertiary">
          No entity profile is bound to this workspace.
        </Text>
      )}
    </CardShell>
  );
}

/** Preferences — editable GET/PUT surface; PUT is version-gated so a stale
 * form can't clobber a newer save (409 → reload, don't pretend it saved). */
function PreferencesCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const [draft, setDraft] = useState<WorkspacePreferences | null>(null);
  const save = useMutation({
    mutationFn: (input: WorkspacePreferences) => putPreferences(input, prefs.data?.version ?? 0),
    onSuccess: () => {
      setDraft(null);
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.preferences(tenant) });
    },
  });

  const current = draft ?? prefs.data?.preferences ?? null;
  const field = (patch: Partial<WorkspacePreferences>) => {
    if (!prefs.data) return;
    setDraft({ ...(draft ?? prefs.data.preferences), ...patch });
  };

  return (
    <CardShell
      title="Preferences"
      subtitle="Currency, country, and how the financial year starts — used by defaults and reports."
    >
      {prefs.isPending ? (
        <Skeleton height={180} radius={12} />
      ) : prefs.isError ? (
        <Notice tone="warning" title="Preferences unavailable">
          {queryError(prefs.error)}
        </Notice>
      ) : current ? (
        <div className="lm-form">
          <div className="lm-form-grid">
            <FormField label="Base currency">
              <Select
                value={current.base_currency}
                onChange={(e) => field({ base_currency: e.currentTarget.value })}
                aria-label="Base currency"
              >
                <option value="INR">INR · Indian rupee</option>
                <option value="USD">USD · US dollar</option>
                <option value="EUR">EUR · Euro</option>
                <option value="GBP">GBP · Pound sterling</option>
                <option value="AED">AED · UAE dirham</option>
                <option value="SGD">SGD · Singapore dollar</option>
              </Select>
            </FormField>
            <FormField label="Country">
              <Select
                value={current.country}
                onChange={(e) => field({ country: e.currentTarget.value })}
                aria-label="Country"
              >
                <option value="IN">India</option>
                <option value="US">United States</option>
                <option value="GB">United Kingdom</option>
                <option value="AU">Australia</option>
                <option value="AE">United Arab Emirates</option>
                <option value="SG">Singapore</option>
              </Select>
            </FormField>
          </div>
          <div className="lm-form-grid">
            <FormField label="Financial year starts">
              <Select
                value={String(current.fiscal_year_start_month)}
                onChange={(e) => field({ fiscal_year_start_month: Number(e.currentTarget.value) })}
                aria-label="Financial year start month"
              >
                {MONTHS.map((label, index) => (
                  <option key={label} value={index + 1}>
                    {label}
                  </option>
                ))}
              </Select>
            </FormField>
            <FormField label="Business type">
              <Segmented
                value={current.business_type}
                onChange={(v) => field({ business_type: v })}
                options={[
                  { value: "service", label: "Services" },
                  { value: "retail", label: "Products" },
                ]}
              />
            </FormField>
          </div>
          {save.isError ? (
            <Notice
              tone={
                save.error instanceof ApiError && save.error.status === 409 ? "warning" : "danger"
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
          {draft ? (
            <div style={{ display: "flex", gap: 10 }}>
              <Button
                variant="primary"
                size="sm"
                loading={save.isPending}
                onClick={() => save.mutate(draft)}
              >
                Save preferences
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setDraft(null);
                  save.reset();
                }}
              >
                Discard
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
    </CardShell>
  );
}

/** Access — the caller's resolved role + granted capabilities. Read-only:
 * there is no membership-write endpoint in the v2 surface (contract gap —
 * changes happen in the identity provider). */
function AccessCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
  });
  return (
    <CardShell title="Access" subtitle="Your membership and what this workspace lets you do.">
      {scope.isPending ? (
        <Skeleton height={100} radius={12} />
      ) : scope.isError ? (
        <Notice tone="warning" title="Access summary unavailable">
          {queryError(scope.error)}
        </Notice>
      ) : scope.data ? (
        <div>
          <Kv label="Your role" value={scope.data.role || "Member"} />
          <div style={{ marginTop: 10 }}>
            <Text variant="small" color="tertiary" style={{ display: "block", marginBottom: 6 }}>
              Granted capabilities
            </Text>
            <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
              {scope.data.granted_capabilities.length > 0 ? (
                scope.data.granted_capabilities.map((cap) => (
                  <Badge key={cap} tone="neutral">
                    {cap}
                  </Badge>
                ))
              ) : (
                <Text variant="small" color="tertiary">
                  No explicit capabilities granted.
                </Text>
              )}
            </div>
          </div>
          <Text variant="caption" color="tertiary" style={{ display: "block", marginTop: 14 }}>
            Roles and memberships are managed in the identity provider — this view is read-only.
          </Text>
        </div>
      ) : null}
    </CardShell>
  );
}

export function SettingsPage(): React.JSX.Element {
  const { mode, setMode } = useTheme();
  return (
    <div className="lm-page">
      <PageHeader
        title="Settings"
        subtitle="Settings and access — company profile, preferences, and your role."
      />
      <div className="lm-grid-2">
        <CompanyProfileCard />
        <AccessCard />
      </div>
      <PreferencesCard />
      <div className="lm-grid-2">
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
        <CloudAiCard />
      </div>
    </div>
  );
}
