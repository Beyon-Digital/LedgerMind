import { useEffect, useId, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  taxV2Api,
  type TaxEntityKind,
  type TaxProfile,
  type TaxRuleDefinition,
  formatMoney,
} from "@finops/api-client";
import { Badge, Button, FormField, Select, TextField } from "@finops/ui";
import { ChoiceTiles, SectionTitle, Skeleton } from "@finops/ui/primitives";
import type { IconName } from "@finops/icons";
import { useBackStep } from "../../app/back-step";
import { useAttempt } from "../../lib/attempt";
import { getPreferences } from "../../lib/preferences";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { listExtensionPacks } from "../../lib/workbench";
import { CustomRuleEditor } from "./CustomRuleEditor";
import { IndiaSetup } from "./IndiaSetup";
import { SetupGroup } from "./SetupGroup";
import { TaxPackInspector } from "./TaxPackInspector";
import { TaxRegistrations } from "./TaxRegistrations";
import {
  COMMON_COUNTRIES,
  ENTITY_KINDS,
  blankRule,
  countryName,
  customRuleProblem,
  engineKey,
  entityLabel,
  jurisdictionProblem,
  previewDateRange,
  profileProblem,
  rulesInput,
  safeSourceUrl,
  sourcesFromText,
  validDate,
} from "./tax-model";

const ENTITY_ICONS: Record<TaxEntityKind, IconName> = {
  PERSONAL: "home",
  SOLE_PROPRIETOR: "tools",
  COMPANY: "workspace",
  PARTNERSHIP: "users",
  NONPROFIT: "star",
};

function SourceList({ sources }: { sources: string[] }): React.JSX.Element {
  if (!sources.length) return <p className="lm-tax-muted">No sources attached</p>;
  return (
    <ul className="lm-tax-sources">
      {sources.map((source) => {
        const url = safeSourceUrl(source);
        return (
          <li key={source}>
            {url ? (
              <a href={url} target="_blank" rel="noreferrer">
                {source}
              </a>
            ) : (
              source
            )}
          </li>
        );
      })}
    </ul>
  );
}

export function TaxSetupPanel({ tenant }: { tenant: string }): React.JSX.Element {
  return (
    <div className="lm-tax-layout">
      <ProfileGroups tenant={tenant} />
      <RulePacksGroup tenant={tenant} />
    </div>
  );
}

/** The installed rule packs and their history, closed until someone asks. */
function RulePacksGroup({ tenant }: { tenant: string }): React.JSX.Element {
  const [open, setOpen] = useState(false);
  // Same key as the inspector, so this read is shared, not repeated.
  const packs = useQuery({
    queryKey: workspaceKeys.tax(tenant),
    queryFn: ({ signal }) => listExtensionPacks({ signal }),
    staleTime: stale.taxPacks,
  });
  const count = packs.data?.items.length ?? 0;
  return (
    <SetupGroup
      icon="package"
      title="Rule packs"
      summary={
        packs.isPending
          ? "Loading…"
          : packs.error
            ? "Could not load"
            : count
              ? `${count} installed`
              : "None installed"
      }
      open={open}
      onToggle={() => setOpen((value) => !value)}
    >
      <TaxPackInspector />
    </SetupGroup>
  );
}

type GroupKey = "profile" | "registrations" | "preview";

function ProfileGroups({ tenant }: { tenant: string }): React.JSX.Element {
  const client = useQueryClient();
  const [editing, setEditing] = useState(false);
  const [saved, setSaved] = useState(false);
  const [toggled, setToggled] = useState<Partial<Record<GroupKey, boolean>>>({});
  const profileKey = [...workspaceKeys.tax(tenant), "profile"];
  const profile = useQuery({
    queryKey: profileKey,
    queryFn: ({ signal }) => taxV2Api.profile({ signal }),
    staleTime: stale.tax,
  });
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.tenants,
  });
  // Same key as the registrations list, so this read is shared, not repeated.
  const registrations = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "registrations"],
    queryFn: ({ signal }) => taxV2Api.registrations({ include_inactive: true }, { signal }),
    enabled: Boolean(profile.data),
    staleTime: stale.tax,
  });
  if (profile.isPending)
    return (
      <div className="lm-tax-card" role="status" aria-label="Loading tax profile">
        <Skeleton className="h-6 w-48" />
        <Skeleton className="h-4 w-full" />
        <Skeleton className="h-4 w-48" />
      </div>
    );
  if (profile.error)
    return (
      <div className="lm-tax-card" role="alert">
        <h2>Tax setup could not load</h2>
        <p>{queryError(profile.error)}</p>
        <Button variant="secondary" onClick={() => void profile.refetch()}>
          Try again
        </Button>
      </div>
    );
  const current = profile.data ?? null;
  if (!current || editing)
    return (
      <TaxProfileEditor
        key={tenant + ":" + (current?.version ?? 0)}
        tenant={tenant}
        profile={current}
        defaultCountry={preferences.data?.country ?? ""}
        onCancel={current ? () => setEditing(false) : undefined}
        onReload={() => void profile.refetch()}
        onSaved={(value) => {
          client.setQueryData(profileKey, value);
          setEditing(false);
          setSaved(true);
          void client.invalidateQueries({ queryKey: [...workspaceKeys.tax(tenant), "catalog"] });
          void client.invalidateQueries({
            queryKey: [...workspaceKeys.tax(tenant), "registrations"],
          });
        }}
      />
    );
  const needsRules = current.readiness === "NEEDS_RULES";
  const active = (registrations.data?.registrations ?? []).filter((r) => r.is_active);
  const updates = active.some((r) => r.update_available);
  // The one group that needs something done starts open.
  const needsAction: GroupKey | null = needsRules
    ? "profile"
    : registrations.data &&
        (updates || (active.length === 0 && current.plugin_id !== "custom-rules"))
      ? "registrations"
      : null;
  const group = (key: GroupKey) => {
    const open = toggled[key] ?? needsAction === key;
    return { open, onToggle: () => setToggled((value) => ({ ...value, [key]: !open })) };
  };
  return (
    <>
      {saved && (
        <div role="status" className="lm-tax-notice">
          {needsRules || current.plugin_id === "custom-rules"
            ? "Tax profile saved."
            : "Tax profile saved and its registration is on."}
        </div>
      )}
      <SetupGroup
        icon="tax"
        title="Your tax profile"
        summary={
          needsRules
            ? "Rules not chosen"
            : entityLabel(current.entity_kind) + " · " + countryName(current.country)
        }
        aside={<Badge tone="neutral">Draft · revision {current.version}</Badge>}
        {...group("profile")}
      >
        <dl className="lm-tax-facts">
          <div>
            <dt>Country</dt>
            <dd>{countryName(current.country)}</dd>
          </div>
          <div>
            <dt>Accounting profile</dt>
            <dd>{entityLabel(current.entity_kind)}</dd>
          </div>
          <div>
            <dt>Reporting period</dt>
            <dd>
              {current.period_start} → {current.period_end}
            </dd>
          </div>
          <div>
            <dt>Rule engine</dt>
            <dd>
              {current.plugin_id
                ? current.plugin_id + " · " + current.plugin_version
                : "Choose rules"}
            </dd>
          </div>
        </dl>
        <div className="lm-tax-actions">
          <Button
            variant={needsRules ? "primary" : "secondary"}
            icon="settings"
            onClick={() => {
              setSaved(false);
              setEditing(true);
            }}
          >
            {needsRules ? "Choose rules" : "Edit profile"}
          </Button>
          <Button
            variant="ghost"
            icon="ask"
            onClick={() =>
              navigate(
                "/app/ask?prompt=" +
                  encodeURIComponent(
                    "Review my saved tax profile revision " +
                      current.version +
                      ". Explain the configured rules, their sources, and what still needs review.",
                  ),
              )
            }
          >
            Ask Copilot
          </Button>
        </div>
        <details className="lm-tax-rule-options">
          <summary>Rule sources and saved version</summary>
          <SourceList sources={current.source_refs} />
          <p className="lm-tax-muted">
            Calculator: {current.calculator_version}. Saved {current.created_at}.
          </p>
          <code className="lm-tax-digest">{current.snapshot_digest}</code>
        </details>
      </SetupGroup>
      <SetupGroup
        icon="shield"
        title="Tax registrations"
        summary={
          registrations.isPending
            ? "Loading…"
            : registrations.error
              ? "Could not load"
              : (active.length ? `${active.length} on` : "None on") +
                (updates ? " · Update available" : "")
        }
        {...group("registrations")}
      >
        <TaxRegistrations
          key={tenant + ":registrations:" + current.version}
          tenant={tenant}
          country={current.country}
          embedded
        />
      </SetupGroup>
      <IndiaSetup
        key={tenant + ":india"}
        tenant={tenant}
        canConfigure={registrations.data?.can_configure ?? false}
      />
      {current.codes.length > 0 && (
        <SetupGroup
          icon="chart"
          title="Preview a calculation"
          summary={`${current.codes.length} tax ${current.codes.length === 1 ? "rule" : "rules"}`}
          {...group("preview")}
        >
          <TaxPreviewCard
            key={tenant + ":" + current.version}
            tenant={tenant}
            profile={current}
            currency={preferences.data?.base_currency}
          />
        </SetupGroup>
      )}
    </>
  );
}

function TaxProfileEditor({
  tenant,
  profile,
  defaultCountry,
  onSaved,
  onCancel,
  onReload,
}: {
  tenant: string;
  profile: TaxProfile | null;
  defaultCountry: string;
  onSaved: (profile: TaxProfile) => void;
  onCancel?: () => void;
  onReload: () => void;
}): React.JSX.Element {
  const id = useId();
  const [step, setStep] = useState(0);
  const [country, setCountry] = useState(profile?.country ?? defaultCountry.toUpperCase());
  const [otherCountry, setOtherCountry] = useState(
    Boolean(country && !COMMON_COUNTRIES.some(([value]) => value === country)),
  );
  const [kind, setKind] = useState<TaxEntityKind | "">(profile?.entity_kind ?? "");
  const [start, setStart] = useState(profile?.period_start ?? "");
  const [end, setEnd] = useState(profile?.period_end ?? "");
  const [selected, setSelected] = useState(
    profile?.plugin_id
      ? engineKey({
          plugin_id: profile.plugin_id,
          plugin_version: profile.plugin_version!,
          jurisdiction:
            profile.plugin_id === "custom-rules" ? profile.country : profile.jurisdiction,
        })
      : "",
  );
  const [rules, setRules] = useState<TaxRuleDefinition[]>(
    profile?.plugin_id === "custom-rules" ? profile.codes : [blankRule()],
  );
  const [sources, setSources] = useState(profile?.source_refs.join("\n") ?? "");
  const [customJurisdiction, setCustomJurisdiction] = useState(
    profile?.plugin_id === "custom-rules" ? profile.jurisdiction : "",
  );
  const [registrationNumber, setRegistrationNumber] = useState("");
  const [error, setError] = useState("");
  useBackStep(
    step > 0
      ? () => {
          setError("");
          setStep((value) => value - 1);
        }
      : null,
  );
  const [saving, setSaving] = useState(false);
  const alive = useRef(true);
  const inFlight = useRef(false);
  const controller = useRef<AbortController | null>(null);
  const attempt = useAttempt("tax.profile.save");
  const countryTouched = useRef(false);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      controller.current?.abort();
    };
  }, []);
  useEffect(() => {
    // A preference read may settle after the initial profile read.
    if (!countryTouched.current && !country && !otherCountry && defaultCountry && !profile)
      setCountry(defaultCountry.toUpperCase());
  }, [country, defaultCountry, otherCountry, profile]);
  const basics = { country, entity_kind: kind, period_start: start, period_end: end };
  const basicsError = profileProblem(basics);
  const catalog = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "catalog", country, kind, start],
    enabled: basicsError == null,
    queryFn: ({ signal }) =>
      taxV2Api.catalog({ country, entity_kind: kind as TaxEntityKind, as_of: start }, { signal }),
    staleTime: stale.taxPacks,
    retry: false,
  });
  const selectedEngine = catalog.data?.engines.find((entry) => engineKey(entry) === selected);
  const engine =
    selectedEngine?.plugin_id === "custom-rules"
      ? { ...selectedEngine, jurisdiction: customJurisdiction.trim() || country }
      : selectedEngine;
  const custom = engine?.plugin_id === "custom-rules";
  const sourcesList = sourcesFromText(sources);
  const selectionError =
    selected && (!engine || engine.readiness === "UNSUPPORTED")
      ? "Choose an available rule engine, or save your profile without rules."
      : custom
        ? (jurisdictionProblem(country, engine.jurisdiction) ??
          customRuleProblem(rules, sourcesList))
        : null;
  const resetRules = () => {
    setSelected("");
    setRules([blankRule()]);
    setSources("");
    setCustomJurisdiction("");
    setError("");
  };
  const next = () => {
    const problem = step === 0 ? basicsError : selectionError;
    if (problem) {
      setError(problem);
      return;
    }
    if (step === 1 && (!catalog.data || catalog.error)) {
      setError("Load the rule catalog before continuing.");
      return;
    }
    setError("");
    setStep((value) => Math.min(2, value + 1));
  };
  const submit = async () => {
    if (inFlight.current) return;
    const problem = basicsError ?? selectionError;
    if (problem) {
      setError(problem);
      return;
    }
    if (!catalog.data?.can_configure) {
      setError("Your workspace role cannot change tax setup. Ask a workspace owner.");
      return;
    }
    const input = rulesInput(
      {
        ...basics,
        entity_kind: kind as TaxEntityKind,
        expected_version: profile?.version ?? 0,
        source_refs: sourcesList,
        ...(engine && !custom && registrationNumber.trim()
          ? { registration_number: registrationNumber.trim() }
          : {}),
      },
      engine,
      rules,
    );
    inFlight.current = true;
    setSaving(true);
    setError("");
    controller.current = new AbortController();
    try {
      const { signal } = controller.current;
      const result = await attempt.hold(input, (key) =>
        taxV2Api.saveProfile(input, key, { signal }),
      );
      if (result.receipt.state !== "SUCCEEDED")
        throw new Error(
          result.receipt.error_reason ||
            "The profile was not confirmed. Retry to recover this same request.",
        );
      const savedProfile = await taxV2Api.profileRevision(input.expected_version + 1, {
        signal: controller.current.signal,
      });
      if (!savedProfile)
        throw new Error("The profile was saved but could not be read. Retry to recover it.");
      if (alive.current) onSaved(savedProfile);
    } catch (reason) {
      if (alive.current) setError(queryError(reason));
    } finally {
      inFlight.current = false;
      if (alive.current) setSaving(false);
    }
  };
  const stepLabels = ["Your profile", "Tax rules", "Review"];
  return (
    <div className="lm-tax-card lm-tax-editor">
      <div className="lm-tax-row">
        <SectionTitle icon="tax" className="flex-1">
          {profile ? "Edit tax setup" : "Let's set up your taxes"}
        </SectionTitle>
        {onCancel && (
          <Button variant="ghost" disabled={saving} onClick={onCancel}>
            Cancel
          </Button>
        )}
      </div>
      <p className="lm-tax-muted">
        Step {step + 1} of {stepLabels.length} · {stepLabels[step]}
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (step < 2) next();
          else void submit();
        }}
      >
        <fieldset disabled={saving} className="lm-tax-fieldset">
          {step === 0 && (
            <div className="lm-tax-fields">
              <FormField label="Country" htmlFor={id + "-country"} required>
                <Select
                  id={id + "-country"}
                  size="md"
                  value={otherCountry ? "OTHER" : country}
                  onChange={(event) => {
                    const value = event.target.value;
                    countryTouched.current = true;
                    setOtherCountry(value === "OTHER");
                    setCountry(value === "OTHER" ? "" : value);
                    resetRules();
                  }}
                >
                  <option value="">Choose country</option>
                  {COMMON_COUNTRIES.map(([value, label]) => (
                    <option key={value} value={value}>
                      {label}
                    </option>
                  ))}
                  <option value="OTHER">Another country</option>
                </Select>
              </FormField>
              {otherCountry && (
                <FormField label="Country code" htmlFor={id + "-country-code"} required>
                  <TextField
                    id={id + "-country-code"}
                    size="md"
                    maxLength={2}
                    placeholder="e.g. TH"
                    value={country}
                    onChange={(event) => {
                      countryTouched.current = true;
                      setCountry(event.target.value.toUpperCase());
                      resetRules();
                    }}
                  />
                </FormField>
              )}
              <div className="col-span-full flex flex-col gap-2">
                <span className="text-sm font-medium text-text">Accounting profile</span>
                <ChoiceTiles<TaxEntityKind | "">
                  label="Accounting profile"
                  value={kind}
                  disabled={saving}
                  options={ENTITY_KINDS.map((entry) => ({
                    ...entry,
                    icon: ENTITY_ICONS[entry.value],
                  }))}
                  onChange={(value) => {
                    setKind(value as TaxEntityKind);
                    resetRules();
                  }}
                  className="grid-cols-2 md:grid-cols-3 lg:grid-cols-5"
                />
              </div>
              <FormField label="Period starts" htmlFor={id + "-start"} required>
                <TextField
                  id={id + "-start"}
                  size="md"
                  type="date"
                  value={start}
                  onChange={(event) => setStart(event.target.value)}
                />
              </FormField>
              <FormField label="Period ends" htmlFor={id + "-end"} required>
                <TextField
                  id={id + "-end"}
                  size="md"
                  type="date"
                  value={end}
                  min={start}
                  onChange={(event) => setEnd(event.target.value)}
                />
              </FormField>
            </div>
          )}
          {step === 1 && (
            <div className="lm-tax-rule-selection">
              {catalog.isFetching && (
                <div
                  role="status"
                  aria-label="Loading rule engines"
                  className="flex flex-col gap-2"
                >
                  <Skeleton className="h-11 w-full" />
                  <Skeleton className="h-11 w-full" />
                  <Skeleton className="h-11 w-full" />
                </div>
              )}
              {catalog.error && (
                <div role="alert">
                  <p>{queryError(catalog.error)}</p>
                  <Button variant="secondary" onClick={() => void catalog.refetch()}>
                    Try again
                  </Button>
                </div>
              )}
              {catalog.data && (
                <>
                  {!catalog.data.can_configure && (
                    <p className="lm-tax-notice">A workspace owner must save changes.</p>
                  )}
                  <fieldset className="lm-tax-engine-list">
                    <legend>Choose a rule engine</legend>
                    <label className="lm-tax-engine">
                      <input
                        type="radio"
                        name={id + "-engine"}
                        checked={!selected}
                        onChange={() => setSelected("")}
                      />
                      <span>
                        <strong>Set up rules later</strong>
                      </span>
                    </label>
                    {catalog.data.engines.map((entry) => (
                      <label className="lm-tax-engine" key={engineKey(entry)}>
                        <input
                          type="radio"
                          name={id + "-engine"}
                          checked={selected === engineKey(entry)}
                          disabled={entry.readiness === "UNSUPPORTED"}
                          onChange={() => {
                            setSelected(engineKey(entry));
                            setError("");
                          }}
                        />
                        <span>
                          <strong>
                            {entry.name}{" "}
                            <small>
                              {entry.jurisdiction} · v{entry.plugin_version}
                            </small>
                          </strong>
                          <small>
                            {entry.readiness === "UNSUPPORTED"
                              ? "Unavailable for this profile"
                              : entry.approximate
                                ? "Template · review required"
                                : "Review required"}
                          </small>
                        </span>
                      </label>
                    ))}
                  </fieldset>
                  {custom && (
                    <>
                      <FormField label="Tax jurisdiction" htmlFor={id + "-jurisdiction"}>
                        <TextField
                          id={id + "-jurisdiction"}
                          size="md"
                          maxLength={16}
                          value={customJurisdiction}
                          placeholder={country + " or " + country + "-XX"}
                          onChange={(event) =>
                            setCustomJurisdiction(event.target.value.toUpperCase())
                          }
                        />
                      </FormField>
                      <CustomRuleEditor rules={rules} onChange={setRules} tenant={tenant} />
                    </>
                  )}
                  {selected && (
                    <FormField label="Rule sources" htmlFor={id + "-sources"} required={custom}>
                      <textarea
                        id={id + "-sources"}
                        className="lm-tax-textarea"
                        rows={3}
                        placeholder="One source per line"
                        value={sources}
                        onChange={(event) => setSources(event.target.value)}
                      />
                    </FormField>
                  )}
                </>
              )}
            </div>
          )}
          {step === 2 && (
            <div className="lm-tax-review">
              <dl className="lm-tax-facts">
                <div>
                  <dt>Country</dt>
                  <dd>{countryName(country)}</dd>
                </div>
                <div>
                  <dt>Profile</dt>
                  <dd>{kind ? entityLabel(kind) : ""}</dd>
                </div>
                <div>
                  <dt>Reporting period</dt>
                  <dd>
                    {start} → {end}
                  </dd>
                </div>
                <div>
                  <dt>Rules</dt>
                  <dd>
                    {engine
                      ? engine.name + " · v" + engine.plugin_version + " · " + engine.jurisdiction
                      : "Choose later"}
                  </dd>
                </div>
              </dl>
              {custom && (
                <p>
                  {rules.length} custom {rules.length === 1 ? "rule" : "rules"} ·{" "}
                  {sourcesList.length} {sourcesList.length === 1 ? "source" : "sources"}
                </p>
              )}
              {engine && !custom && (
                <FormField
                  label={engine.registration_label || "Registration number"}
                  htmlFor={id + "-registration"}
                  hint="Saving turns on this registration."
                >
                  <TextField
                    id={id + "-registration"}
                    size="md"
                    maxLength={63}
                    value={registrationNumber}
                    onChange={(event) => setRegistrationNumber(event.target.value)}
                  />
                </FormField>
              )}
              {sourcesList.length > 0 && <SourceList sources={sourcesList} />}
            </div>
          )}
          {error && (
            <div className="lm-tax-error" role="alert">
              <p>{error}</p>
              {profile && (
                <Button variant="ghost" onClick={onReload}>
                  Reload saved profile
                </Button>
              )}
            </div>
          )}
          <div className="lm-tax-footer">
            {step > 0 ? (
              <Button
                variant="secondary"
                onClick={() => {
                  setError("");
                  setStep((value) => value - 1);
                }}
              >
                Back
              </Button>
            ) : (
              <span />
            )}
            <Button
              type="submit"
              loading={saving}
              disabled={step === 2 && !catalog.data?.can_configure}
            >
              {step === 0 ? "Find my rules" : step === 1 ? "Review setup" : "Save draft"}
            </Button>
          </div>
        </fieldset>
      </form>
    </div>
  );
}

function TaxPreviewCard({
  tenant,
  profile,
  currency,
}: {
  tenant: string;
  profile: TaxProfile;
  currency?: string;
}): React.JSX.Element {
  const id = useId();
  const firstRule =
    profile.codes.find((rule) => previewDateRange(profile, rule).available) ?? profile.codes[0];
  const [code, setCode] = useState(firstRule?.code ?? "");
  const [amount, setAmount] = useState("");
  const [date, setDate] = useState(previewDateRange(profile, firstRule).start);
  const [mode, setMode] = useState<"EXCLUSIVE" | "INCLUSIVE">(
    firstRule?.inclusive ? "INCLUSIVE" : "EXCLUSIVE",
  );
  const dateRange = previewDateRange(
    profile,
    profile.codes.find((rule) => rule.code === code),
  );
  const valid =
    dateRange.available &&
    /^\d{1,24}(?:\.\d{1,4})?$/.test(amount) &&
    validDate(date) &&
    date >= dateRange.start &&
    date <= dateRange.end;
  const preview = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "preview", profile.version, code, amount, date, mode],
    enabled: false,
    retry: false,
    queryFn: ({ signal }) =>
      taxV2Api.preview(
        { profile_version: profile.version, code, amount, document_date: date, mode },
        { signal },
      ),
  });
  const result = preview.data;
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        if (valid) void preview.refetch();
      }}
    >
      <div className="lm-tax-fields">
        <FormField label="Tax rule" htmlFor={id + "-code"} required>
          <Select
            id={id + "-code"}
            size="md"
            value={code}
            onChange={(event) => {
              setCode(event.target.value);
              const nextRule = profile.codes.find((rule) => rule.code === event.target.value);
              const nextDates = previewDateRange(profile, nextRule);
              if (date < nextDates.start || date > nextDates.end) setDate(nextDates.start);
              setMode(nextRule?.inclusive ? "INCLUSIVE" : "EXCLUSIVE");
            }}
          >
            {profile.codes.map((rule) => (
              <option
                key={rule.code}
                value={rule.code}
                disabled={!previewDateRange(profile, rule).available}
              >
                {rule.name} · {rule.code}
              </option>
            ))}
          </Select>
        </FormField>
        <FormField
          label={currency ? "Amount (" + currency + ")" : "Amount"}
          htmlFor={id + "-amount"}
          required
        >
          <TextField
            id={id + "-amount"}
            size="md"
            inputMode="decimal"
            value={amount}
            placeholder="0.0000"
            onChange={(event) => setAmount(event.target.value)}
          />
        </FormField>
        <FormField label="Document date" htmlFor={id + "-date"} required>
          <TextField
            id={id + "-date"}
            size="md"
            type="date"
            min={dateRange.start}
            max={dateRange.end}
            value={date}
            onChange={(event) => setDate(event.target.value)}
          />
        </FormField>
        <FormField label="Price treatment" htmlFor={id + "-mode"}>
          <Select
            id={id + "-mode"}
            size="md"
            value={mode}
            onChange={(event) => setMode(event.target.value as "EXCLUSIVE" | "INCLUSIVE")}
          >
            <option value="EXCLUSIVE">Add tax to the amount</option>
            <option value="INCLUSIVE">Amount includes tax</option>
          </Select>
        </FormField>
      </div>
      {!dateRange.available && (
        <p className="lm-tax-notice">Rule inactive in this reporting period</p>
      )}
      <div className="lm-tax-actions">
        <Button
          type="submit"
          variant="secondary"
          icon="tax"
          loading={preview.isFetching}
          disabled={!valid}
        >
          Calculate preview
        </Button>
      </div>
      {preview.error && (
        <p role="alert" className="lm-tax-error">
          {queryError(preview.error)}
        </p>
      )}
      {result && (
        <div className="lm-tax-result" aria-live="polite">
          <dl className="lm-tax-facts">
            <div>
              <dt>Before tax</dt>
              <dd className="whitespace-nowrap tabular-nums">
                {formatMoney(result.calculation.base_amount, currency)}
              </dd>
            </div>
            <div>
              <dt>Tax</dt>
              <dd className="whitespace-nowrap tabular-nums">
                {formatMoney(result.calculation.tax_amount, currency)}
              </dd>
            </div>
            <div>
              <dt>Total {currency ? "(" + currency + ")" : ""}</dt>
              <dd className="whitespace-nowrap tabular-nums">
                {formatMoney(result.calculation.gross_amount, currency)}
              </dd>
            </div>
          </dl>
          {result.calculation.components.map((part, index) => (
            <div className="lm-tax-row" key={index}>
              <span>
                {part.name} · {part.rate}%
              </span>
              <strong className="whitespace-nowrap tabular-nums">
                {formatMoney(part.tax_amount, currency)}
              </strong>
            </div>
          ))}
          <p className="lm-tax-muted">
            Profile revision {result.profile_version} · {result.plugin_id} v{result.plugin_version}{" "}
            · Review required
          </p>
        </div>
      )}
    </form>
  );
}
