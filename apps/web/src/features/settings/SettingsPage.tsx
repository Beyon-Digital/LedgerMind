//! `screen.settings`: one page with a tab for each area. Business (the entity
//! read, the workspace preferences with optimistic-concurrency versioning and, on
//! a local run, Connections), Team, Tax, AI, Email-in, Appearance and the audit
//! log. Tabs that are screens of their own elsewhere are mounted as they are.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { LogOut } from "@finops/ui/icons";

import {
  Badge,
  Button,
  FormField,
  Icon,
  Kv,
  Notice,
  PageHeader,
  Select,
  Skeleton,
} from "@finops/ui";
import {
  ChoiceTiles,
  Disclosure,
  IconChip,
  SectionTitle,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@finops/ui/primitives";
import { ApiError } from "@finops/api-client";
import {
  getCapabilityScope,
  getEntityProfile,
  getPreferences,
  putPreferences,
  type WorkspacePreferences,
} from "../../lib/preferences";
import {
  authConfigured,
  beginCloudConnect,
  disconnectCloud,
  localStatus,
  signOut,
} from "../../lib/auth";
import { stale, workspaceKeys } from "../../lib/query";
import { replace, useSearch } from "../../lib/router";
import { isLocalRuntime } from "../../lib/runtime-config";
import { useTheme, type ThemeMode } from "../../design-system/theme";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";
import { HeaderAction } from "../../app/HeaderAction";
import { SETTINGS_TABS, settingsHref, type AiView, type SettingsTab } from "../../app/nav";
import { AiActivityPage } from "../ask/AiActivityPage";
import { AiSettingsPage } from "../ask/AiSettingsPage";
import { AuditLog } from "../audit/AuditPage";
import { AutomationsPage } from "../automations/AutomationsPage";
import { TaxSetupPanel } from "../tax/TaxSetupPanel";
import "../tax/tax.css";
import { EmbeddedPage } from "./EmbeddedPage";
import { InboundEmailPanel, useEmailInAvailable } from "./InboundEmailPanel";
import { TeamPanel } from "./TeamPanel";
import { initialsOf, roleLabel } from "./team-roles";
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
    <div className="flex flex-col gap-3">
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
          <div className="flex items-center gap-3">
            <IconChip
              icon={connected ? "sparkles" : "link"}
              tone={connected ? "success" : "muted"}
            />
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-base font-medium text-text">
                {connected ? "Cloud connection active" : "No cloud connection"}
              </span>
              {connected ? (
                <span className="break-words text-sm text-text-2">
                  {status.data?.cloud?.model || "Connected provider"}
                </span>
              ) : null}
            </div>
          </div>
          {connected || configured ? (
            <div>
              <Button
                variant="secondary"
                size="sm"
                icon={connected ? "close" : "link"}
                loading={busy}
                disabled={busy}
                onClick={() => void changeConnection()}
              >
                {connected ? "Disconnect cloud AI" : "Connect cloud AI"}
              </Button>
            </div>
          ) : null}
        </>
      )}
      {error ? (
        <Notice tone="danger" title="Connection could not change" role="alert">
          {error}
        </Notice>
      ) : null}
    </div>
  );
}

/** Company profile — the legal entity this workspace's books belong to: its
 * name up front, the rest of what is on file one tap away. */
function CompanyProfile(): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  if (profile.isPending) return <Skeleton height={48} radius={12} />;
  if (profile.isError) {
    return (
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
    );
  }
  const data = profile.data;
  if (!data) return null;
  const legal = data.legal_name && data.legal_name !== data.display_name ? data.legal_name : null;
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        <IconChip initials={initialsOf(data.display_name)} />
        <div className="flex min-w-0 flex-col gap-1">
          <span className="text-base font-medium text-text">{data.display_name}</span>
          {legal ? <span className="text-sm text-text-2">{legal}</span> : null}
        </div>
      </div>
      <Disclosure summary="Company details">
        <div>
          <Kv label="Functional currency" value={data.functional_currency || "—"} />
          <Kv label="Accounting timezone" value={data.accounting_timezone || "—"} />
          <Kv label="Country pack" value={data.country_pack_version || "—"} />
        </div>
      </Disclosure>
    </div>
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
    <>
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
                <Select
                  value={current.business_type}
                  onChange={(e) => field({ business_type: e.currentTarget.value })}
                  aria-label="Business type"
                >
                  <option value="service">Services</option>
                  <option value="retail">Products</option>
                </Select>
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
                ? "Reload before editing again."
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
    </>
  );
}

/** The caller's resolved role, read-only, with the permissions behind it one
 * tap away. Owners change roles and invite people in the list below. */
function YourRole(): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
  });
  if (scope.isPending) return <Skeleton height={20} radius={8} />;
  if (scope.isError) {
    return (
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
    );
  }
  const data = scope.data;
  if (!data) return null;
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        <IconChip icon="shield" size="sm" />
        <p className="m-0 text-sm text-text-2">
          Your role: <span className="font-medium text-text">{roleLabel(data.role)}</span>
        </p>
      </div>
      {data.granted_capabilities.length > 0 ? (
        // Permission codes are for whoever is debugging access.
        <Disclosure summary="Permissions">
          <div className="flex flex-wrap gap-2">
            {data.granted_capabilities.map((cap) => (
              <Badge key={cap} tone="neutral">
                {cap}
              </Badge>
            ))}
          </div>
        </Disclosure>
      ) : null}
    </div>
  );
}

const THEME_CHOICES: Array<{ value: ThemeMode; label: string }> = [
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
  { value: "system", label: "System" },
];

function BusinessTab({ tenant }: { tenant: string }): React.JSX.Element {
  return (
    <div className="flex max-w-reading flex-col gap-8">
      <section aria-label="Company" className="flex flex-col gap-4">
        <CompanyProfile />
        <PreferencesCard key={tenant} />
      </section>
      {isLocalRuntime() ? (
        <section aria-labelledby="settings-connections" className="flex flex-col gap-4">
          <SectionTitle id="settings-connections" icon="link">
            Connections
          </SectionTitle>
          <CloudAiCard />
        </section>
      ) : null}
    </div>
  );
}

function AppearanceTab(): React.JSX.Element {
  const { mode, setMode } = useTheme();
  return (
    <div className="flex max-w-reading items-center justify-between gap-4">
      <label htmlFor="settings-appearance" className="text-sm font-medium text-text">
        Appearance
      </label>
      <Select
        id="settings-appearance"
        value={mode}
        onChange={(e) => setMode(e.currentTarget.value as ThemeMode)}
      >
        {THEME_CHOICES.map((choice) => (
          <option key={choice.value} value={choice.value}>
            {choice.label}
          </option>
        ))}
      </Select>
    </div>
  );
}

const AI_VIEWS: Array<{ value: AiView; label: string; icon: "settings" | "clock" | "automation" }> =
  [
    { value: "settings", label: "Settings", icon: "settings" },
    { value: "activity", label: "Activity", icon: "clock" },
    { value: "automations", label: "Automations", icon: "automation" },
  ];

function AiTab({ view }: { view: AiView }): React.JSX.Element {
  return (
    <div className="flex flex-col gap-6">
      <ChoiceTiles
        layout="bar"
        label="AI"
        value={view}
        options={AI_VIEWS}
        onChange={(next) => replace(settingsHref("ai", next))}
      />
      <EmbeddedPage key={view}>
        {view === "activity" ? (
          <AiActivityPage />
        ) : view === "automations" ? (
          <AutomationsPage />
        ) : (
          <AiSettingsPage />
        )}
      </EmbeddedPage>
    </div>
  );
}

/** One Settings page. The open tab lives in the address, so old links and Back
 * land on the right one; changing tab replaces it rather than adding to Back. */
export function SettingsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const query = new URLSearchParams(useSearch());
  const emailIn = useEmailInAvailable();
  const tabs = SETTINGS_TABS.filter((entry) => entry.id !== "email" || emailIn);
  const tab = tabs.find((entry) => entry.id === query.get("tab"))?.id ?? "business";
  const view = AI_VIEWS.find((entry) => entry.value === query.get("view"))?.value ?? "settings";

  return (
    <div className="lm-page">
      <PageHeader
        title="Settings"
        actions={
          isLocalRuntime() ? null : (
            <HeaderAction
              icon={LogOut}
              label="Sign out"
              // The session lifecycle clears local state and owns provider
              // navigation; its signed-out notice exposes revocation errors.
              onClick={() => void signOut().catch(() => undefined)}
            />
          )
        }
      />
      <Tabs value={tab} onValueChange={(next) => replace(settingsHref(next as SettingsTab))}>
        <TabsList aria-label="Settings">
          {tabs.map((entry) => (
            <TabsTrigger key={entry.id} value={entry.id}>
              {entry.label}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabsContent value={tab} className="pt-6">
          {tab === "business" ? (
            <BusinessTab tenant={tenant} />
          ) : tab === "team" ? (
            <div className="flex max-w-reading flex-col gap-6">
              <YourRole />
              <TeamPanel key={tenant} />
            </div>
          ) : tab === "tax" ? (
            <div className="lm-tax-page">
              <TaxSetupPanel key={tenant} tenant={tenant} />
            </div>
          ) : tab === "ai" ? (
            <AiTab view={view} />
          ) : tab === "email" ? (
            <div className="max-w-reading">
              <InboundEmailPanel key={tenant} />
            </div>
          ) : tab === "appearance" ? (
            <AppearanceTab />
          ) : (
            <AuditLog />
          )}
        </TabsContent>
      </Tabs>
    </div>
  );
}
