//! `screen.settings`: one page with a tab for each area. Business (the entity
//! read, the workspace preferences with optimistic-concurrency versioning and, on
//! a local run, Connections), Team, Tax, AI, Email-in, Appearance and the audit
//! log. Tabs that are screens of their own elsewhere are mounted as they are.

import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronRight, LogOut } from "@finops/ui/icons";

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
import { ApiError, capabilityLabel } from "@finops/api-client";
import {
  getCapabilityScope,
  getEntityProfile,
  getPreferences,
  putPreferences,
  type WorkspacePreferences,
} from "../../lib/preferences";
import { signOut } from "../../lib/auth";
import { stale, workspaceKeys } from "../../lib/query";
import { Link, replace, useSearch } from "../../lib/router";
import { isLocalRuntime } from "../../lib/runtime-config";
import { useTheme, type ThemeMode } from "../../design-system/theme";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";
import { HeaderAction } from "../../app/HeaderAction";
import { SETTINGS_TABS, settingsHref, type AiView, type SettingsTab } from "../../app/nav";
import { AiActivityPage } from "../ask/AiActivityPage";
import { AiRecordsPage } from "../ai-records/AiRecordsPage";
import { AiSettingsPage } from "../ask/AiSettingsPage";
import { AuditLog } from "../audit/AuditPage";
import { AutomationsPage } from "../automations/AutomationsPage";
import { TaxSetupPanel } from "../tax/TaxSetupPanel";
import "../tax/tax.css";
import { AiModelCard } from "./AiModelCard";
import { BooksOnThisComputer } from "../desktop/BooksOnThisComputer";
import { EmbeddedPage } from "./EmbeddedPage";
import { InboundEmailPanel, useEmailInAvailable } from "./InboundEmailPanel";
import { DataAccessTab } from "../enterprise/DataAccessTab";
import { DutyConflicts } from "../enterprise/DutyConflicts";
import { RolesSection } from "../enterprise/RolesSection";
import { useEnterpriseAccess } from "../enterprise/api";
import { WorkspaceFirmsCard } from "../firm/WorkspaceFirmsCard";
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

type Known = ReadonlyArray<[code: string, label: string]>;

const CURRENCIES: Known = [
  ["INR", "INR · Indian rupee"],
  ["USD", "USD · US dollar"],
  ["EUR", "EUR · Euro"],
  ["GBP", "GBP · Pound sterling"],
  ["AUD", "AUD · Australian dollar"],
  ["AED", "AED · UAE dirham"],
  ["SGD", "SGD · Singapore dollar"],
];

const COUNTRIES: Known = [
  ["IN", "India"],
  ["US", "United States"],
  ["GB", "United Kingdom"],
  ["AU", "Australia"],
  ["AE", "United Arab Emirates"],
  ["SG", "Singapore"],
];

/** The options of a preference. A stored value that is not on the list shows as
 * itself: a select would otherwise show its first option, which is not true. */
function Choices({ stored, known }: { stored: string; known: Known }): React.JSX.Element {
  return (
    <>
      {known.some(([code]) => code === stored) ? null : <option value={stored}>{stored}</option>}
      {known.map(([code, label]) => (
        <option key={code} value={code}>
          {label}
        </option>
      ))}
    </>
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
                  <Choices stored={current.base_currency} known={CURRENCIES} />
                </Select>
              </FormField>
              <FormField label="Country">
                <Select
                  value={current.country}
                  onChange={(e) => field({ country: e.currentTarget.value })}
                  aria-label="Country"
                >
                  <Choices stored={current.country} known={COUNTRIES} />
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
        <Disclosure summary="Permissions">
          <div className="flex flex-wrap gap-2">
            {data.granted_capabilities.map((cap) => (
              <Badge key={cap} tone="neutral">
                {capabilityLabel(cap)}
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
        {/* What customers see on documents: name, address, logo, how to pay. */}
        <Link
          href="/app/settings/sender"
          className="flex min-h-11 items-center justify-between gap-3 border-y border-border py-2 text-text no-underline"
        >
          <span className="flex min-w-0 items-center gap-3">
            <IconChip icon="document" size="sm" />
            <span className="text-base font-medium">Sender details</span>
          </span>
          <ChevronRight aria-hidden="true" className="size-4 shrink-0 stroke-icon text-text-3" />
        </Link>
      </section>
      {isLocalRuntime() ? (
        <section aria-labelledby="settings-connections" className="flex flex-col gap-4">
          <SectionTitle id="settings-connections" icon="link">
            Connections
          </SectionTitle>
          <AiModelCard />
        </section>
      ) : null}
      <BooksOnThisComputer />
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

const AI_VIEWS: Array<{
  value: AiView;
  label: string;
  icon: "settings" | "clock" | "ask" | "automation";
}> = [
  { value: "settings", label: "Settings", icon: "settings" },
  { value: "activity", label: "Activity", icon: "clock" },
  { value: "requests", label: "Requests", icon: "ask" },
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
        ) : view === "requests" ? (
          <AiRecordsPage />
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
  const access = useEnterpriseAccess();
  const tabs = SETTINGS_TABS.filter(
    (entry) => (entry.id !== "email" || emailIn) && (entry.id !== "data" || access.owner),
  );
  const tab = tabs.find((entry) => entry.id === query.get("tab"))?.id ?? "business";
  const view = AI_VIEWS.find((entry) => entry.value === query.get("view"))?.value ?? "settings";
  const tabList = useRef<HTMLDivElement>(null);
  // On a phone the tabs scroll sideways: bring the open one into view.
  useEffect(() => {
    tabList.current
      ?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')
      ?.scrollIntoView?.({ inline: "center", block: "nearest" });
  }, [tab]);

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
        <TabsList ref={tabList} aria-label="Settings">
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
              {access.owner ? <RolesSection key={`roles-${tenant}`} /> : null}
              {access.duties ? <DutyConflicts key={`duties-${tenant}`} /> : null}
              <WorkspaceFirmsCard key={`firms-${tenant}`} />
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
          ) : tab === "data" ? (
            <DataAccessTab key={tenant} />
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
