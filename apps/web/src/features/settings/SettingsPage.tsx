//! UX v2.0.1 lifecycle lane — `screen.settings` ("Settings and access"): three
//! sections. Company (the entity read and the workspace preferences, GET/PUT
//! /api/v1/preferences with optimistic-concurrency versioning), Team (the
//! caller's role, the people, their invite links and Email-in, one disclosure)
//! and, only on a local run, Connections. Appearance is one quiet row.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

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
import { Disclosure } from "@finops/ui/primitives";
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
import { EmailInSection } from "./InboundEmailPanel";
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
          <div className="flex flex-col gap-1">
            <span className="text-base font-medium text-text">
              {connected ? "Cloud connection active" : "No cloud connection"}
            </span>
            {connected ? (
              <span className="break-words text-sm text-text-2">
                {status.data?.cloud?.model || "Connected provider"}
              </span>
            ) : null}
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
      <div className="flex flex-col gap-1">
        <span className="text-base font-medium text-text">{data.display_name}</span>
        {legal ? <span className="text-sm text-text-2">{legal}</span> : null}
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
      <p className="m-0 text-sm text-text-2">
        Your role: <span className="font-medium text-text">{roleLabel(data.role)}</span>
      </p>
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

function SectionHeading({ id, children }: { id: string; children: string }): React.JSX.Element {
  return (
    <h2 id={id} className="m-0 text-xl font-semibold text-text">
      {children}
    </h2>
  );
}

const THEME_CHOICES: Array<{ value: ThemeMode; label: string }> = [
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
  { value: "system", label: "System" },
];

export function SettingsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const { mode, setMode } = useTheme();
  return (
    <div className="lm-page">
      <PageHeader title="Workspace settings" />
      <div className="mt-4 flex max-w-reading flex-col gap-12">
        <section aria-labelledby="settings-company" className="flex flex-col gap-4">
          <SectionHeading id="settings-company">Company</SectionHeading>
          <CompanyProfile />
          <PreferencesCard key={tenant} />
        </section>
        <section aria-labelledby="settings-team" className="flex flex-col gap-4">
          <SectionHeading id="settings-team">Team</SectionHeading>
          <YourRole />
          <TeamPanel key={tenant} />
          <EmailInSection key={tenant} />
        </section>
        {isLocalRuntime() ? (
          <section aria-labelledby="settings-connections" className="flex flex-col gap-4">
            <SectionHeading id="settings-connections">Connections</SectionHeading>
            <CloudAiCard />
          </section>
        ) : null}
        <div className="flex items-center justify-between gap-4">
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
      </div>
    </div>
  );
}
