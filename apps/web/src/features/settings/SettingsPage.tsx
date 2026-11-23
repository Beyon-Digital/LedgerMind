//! UX v2.0.1 lifecycle lane — `screen.settings` ("Settings and access"):
//! company profile (entity read), workspace preferences (GET/PUT
//! /api/v1/preferences with optimistic-concurrency versioning), and the
//! access/role summary (membership + granted capabilities, read-only) and the
//! Team panel where owners manage people and single-use invite links.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Badge,
  Button,
  CardShell,
  FormField,
  Icon,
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
import { InboundEmailPanel } from "./InboundEmailPanel";
import { TeamPanel } from "./TeamPanel";
import { roleLabel } from "./team-roles";
import "./settings-studio.css";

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
  const local = isLocalRuntime();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const status = useQuery({
    queryKey: ["session", "local-status"],
    staleTime: stale.feed,
    queryFn: async () => {
      const result = await localStatus();
      if (!result) throw new Error("The device’s cloud connection could not be confirmed.");
      return result;
    },
    enabled: local,
  });
  if (!local) return null;
  const connected = !!status.data?.cloud?.connected;
  const configured = authConfigured();
  const changeConnection = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      if (connected) {
        await disconnectCloud();
        const refreshed = await status.refetch();
        if (refreshed.isError || !refreshed.data || refreshed.data.cloud?.connected)
          throw new Error(
            "Cloud AI could not be disconnected. Check the connection and try again.",
          );
      } else {
        await beginCloudConnect();
      }
    } catch (cause) {
      setError(queryError(cause));
    } finally {
      setBusy(false);
    }
  };
  return (
    <CardShell
      className="lm-settings-card"
      title="Cloud AI"
      subtitle="Choose when this device connects to cloud assistance."
    >
      {status.isPending ? (
        <Skeleton height={64} />
      ) : status.isError ? (
        <Notice
          tone="warning"
          title="Connection status unavailable"
          action={
            <Button variant="ghost" size="sm" onClick={() => void status.refetch()}>
              Retry connection status
            </Button>
          }
        >
          {queryError(status.error)}
        </Notice>
      ) : (
        <>
          <div className="lm-settings-connection">
            <span className="lm-settings-connection-icon">
              <Icon name="ask" size={22} />
            </span>
            <div>
              <strong>{connected ? "Cloud connection active" : "No cloud connection"}</strong>
              <p>
                {connected
                  ? status.data?.cloud?.model || "Connected provider"
                  : "Your books remain available on this device."}
              </p>
            </div>
            <Badge tone={connected ? "success" : "neutral"}>
              {connected ? "Connected" : "Disconnected"}
            </Badge>
          </div>
          {!connected && !configured ? (
            <Text variant="small" color="secondary">
              Cloud sign-in hasn’t been configured for this installation.
            </Text>
          ) : null}
          <Button
            variant="secondary"
            size="sm"
            loading={busy}
            disabled={busy || (!connected && !configured)}
            onClick={() => void changeConnection()}
          >
            {connected ? "Disconnect cloud AI" : "Connect cloud AI"}
          </Button>
        </>
      )}
      {error ? (
        <Notice tone="danger" title="Connection could not change" role="alert">
          {error}
        </Notice>
      ) : null}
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
    <CardShell
      className="lm-settings-card"
      title="Company profile"
      subtitle="The legal entity and book behind this workspace."
    >
      {profile.isPending ? (
        <Skeleton height={120} radius={12} />
      ) : profile.isError ? (
        <Notice
          tone="warning"
          title="Profile unavailable"
          action={
            <Button variant="ghost" size="sm" onClick={() => void profile.refetch()}>
              Retry profile
            </Button>
          }
        >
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
  const [draft, setDraft] = useState<{
    preferences: WorkspacePreferences;
    sourceVersion: number;
  } | null>(null);
  const [reloading, setReloading] = useState(false);
  const [reloadError, setReloadError] = useState<string | null>(null);
  const save = useMutation({
    mutationFn: (input: NonNullable<typeof draft>) =>
      putPreferences(input.preferences, input.sourceVersion),
    onSuccess: (saved) => {
      queryClient.setQueryData(workspaceKeys.preferences(tenant), saved);
      setDraft(null);
    },
  });

  const conflict = save.error instanceof ApiError && save.error.status === 409;
  const current = draft?.preferences ?? prefs.data ?? null;
  const field = (patch: Partial<WorkspacePreferences>) => {
    if (!prefs.data || conflict || reloading || save.isPending) return;
    setDraft((previous) => ({
      preferences: { ...(previous?.preferences ?? prefs.data), ...patch },
      sourceVersion: previous?.sourceVersion ?? prefs.data.version,
    }));
  };
  const reloadLatest = async () => {
    if (reloading) return;
    setReloading(true);
    setReloadError(null);
    try {
      await prefs.refetch({ throwOnError: true });
      setDraft(null);
      save.reset();
    } catch (cause) {
      setReloadError(queryError(cause));
    } finally {
      setReloading(false);
    }
  };

  return (
    <CardShell
      className="lm-settings-card"
      title="Preferences"
      subtitle="Currency, country, and how the financial year starts — used by defaults and reports."
    >
      {prefs.isPending ? (
        <Skeleton height={180} radius={12} />
      ) : prefs.isError && !prefs.data ? (
        <Notice
          tone="warning"
          title="Preferences unavailable"
          action={
            <Button variant="ghost" size="sm" onClick={() => void prefs.refetch()}>
              Retry preferences
            </Button>
          }
        >
          {queryError(prefs.error)}
        </Notice>
      ) : current ? (
        <form
          className="lm-form"
          onSubmit={(event) => {
            event.preventDefault();
            if (draft && !save.isPending && !conflict && !reloading) save.mutate(draft);
          }}
        >
          <fieldset
            className="lm-settings-fields"
            disabled={save.isPending || conflict || reloading}
          >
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
                  onChange={(e) =>
                    field({ fiscal_year_start_month: Number(e.currentTarget.value) })
                  }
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
          </fieldset>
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
          {conflict ? (
            <Button
              variant="secondary"
              size="sm"
              loading={reloading}
              onClick={() => void reloadLatest()}
            >
              Reload latest preferences
            </Button>
          ) : null}
          {reloadError ? (
            <Notice tone="danger" role="alert" title="Couldn't reload preferences">
              {reloadError}
            </Notice>
          ) : null}
          {save.isSuccess && !draft ? (
            <p className="lm-settings-saved" role="status">
              <Icon name="check" size={16} /> Preferences saved
            </p>
          ) : null}
          {draft ? (
            <div className="lm-settings-savebar">
              <span>Unsaved changes</span>
              <Button
                variant="primary"
                size="sm"
                loading={save.isPending}
                type="submit"
                disabled={save.isPending || conflict || reloading}
              >
                Save preferences
              </Button>
              <Button
                variant="ghost"
                size="sm"
                disabled={save.isPending || conflict || reloading}
                onClick={() => {
                  setDraft(null);
                  save.reset();
                }}
              >
                Discard
              </Button>
            </div>
          ) : null}
        </form>
      ) : null}
    </CardShell>
  );
}

/** Access — the caller's resolved role + granted capabilities. Read-only;
 * owners change roles and invite people in the Team section below. */
function AccessCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
  });
  return (
    <CardShell
      className="lm-settings-card"
      title="Access"
      subtitle="Your membership and what this workspace lets you do."
    >
      {scope.isPending ? (
        <Skeleton height={100} radius={12} />
      ) : scope.isError ? (
        <Notice
          tone="warning"
          title="Access summary unavailable"
          action={
            <Button variant="ghost" size="sm" onClick={() => void scope.refetch()}>
              Retry access summary
            </Button>
          }
        >
          {queryError(scope.error)}
        </Notice>
      ) : scope.data ? (
        <div>
          <Kv label="Your role" value={roleLabel(scope.data.role)} />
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
            Workspace owners change roles and invite people in Team below.
          </Text>
        </div>
      ) : null}
    </CardShell>
  );
}

export function SettingsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const { mode, setMode } = useTheme();
  return (
    <div className="lm-page lm-settings-studio">
      <PageHeader
        title="Workspace settings"
        subtitle="Your workspace, your preferences, and the people who can access it."
      />
      <div className="lm-settings-layout">
        <nav aria-label="Settings sections" className="lm-settings-nav">
          <a href="#workspace-profile">
            <Icon name="book" size={18} /> Workspace
          </a>
          <a href="#workspace-preferences">
            <Icon name="settings" size={18} /> Preferences
          </a>
          <a href="#workspace-appearance">
            <Icon name="home" size={18} /> Appearance
          </a>
          <a href="#workspace-access">
            <Icon name="shield" size={18} /> Access
          </a>
          <a href="#workspace-team">
            <Icon name="users" size={18} /> Team
          </a>
          <a href="#workspace-email-in">
            <Icon name="mail" size={18} /> Email-in
          </a>
          {isLocalRuntime() ? (
            <a href="#workspace-connections">
              <Icon name="link" size={18} /> Connections
            </a>
          ) : null}
          <p>Changes apply to the active workspace. Appearance stays on this device.</p>
        </nav>
        <div className="lm-settings-sections">
          <section id="workspace-profile" aria-label="Workspace profile">
            <CompanyProfileCard />
          </section>
          <section id="workspace-preferences" aria-label="Workspace preferences">
            <PreferencesCard key={tenant} />
          </section>
          <section id="workspace-appearance" aria-label="Appearance">
            <CardShell
              className="lm-settings-card"
              title="Appearance"
              subtitle="Choose a comfortable view for the way you work."
            >
              <div className="lm-theme-preview" aria-hidden="true">
                <div className="lm-theme-preview-light">
                  <i />
                  <span />
                  <span />
                </div>
                <div className="lm-theme-preview-dark">
                  <i />
                  <span />
                  <span />
                </div>
              </div>
              <Segmented<ThemeMode>
                value={mode}
                onChange={setMode}
                options={[
                  { value: "light", label: "Light" },
                  { value: "dark", label: "Dark" },
                  { value: "system", label: "System" },
                ]}
              />
              <Text variant="caption" color="tertiary" style={{ display: "block", marginTop: 12 }}>
                Saved in this browser. System follows your device’s appearance.
              </Text>
            </CardShell>
          </section>
          <section id="workspace-access" aria-label="Workspace access">
            <AccessCard />
          </section>
          <section id="workspace-team" aria-label="Team">
            <CardShell
              className="lm-settings-card"
              title="Team"
              subtitle="Who can open this workspace and what they can do."
            >
              <TeamPanel key={tenant} />
            </CardShell>
          </section>
          <section id="workspace-email-in" aria-label="Email-in">
            <CardShell
              className="lm-settings-card"
              title="Email-in"
              subtitle="Receive supplier bills by email, from senders you trust."
            >
              <InboundEmailPanel key={tenant} />
            </CardShell>
          </section>
          {isLocalRuntime() ? (
            <section id="workspace-connections" aria-label="Cloud connections">
              <CloudAiCard />
            </section>
          ) : null}
        </div>
      </div>
    </div>
  );
}
