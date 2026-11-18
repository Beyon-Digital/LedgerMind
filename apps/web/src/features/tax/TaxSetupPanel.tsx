import { useEffect, useId, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  commandIdempotencyKey,
  taxV2Api,
  type TaxEntityKind,
  type TaxProfile,
  type TaxRuleDefinition,
} from "@finops/api-client";
import { Badge, Button, FormField, Select, Skeleton, TextField } from "@finops/ui";
import { getPreferences } from "../../lib/preferences";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { CustomRuleEditor } from "./CustomRuleEditor";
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

function SourceList({ sources }: { sources: string[] }): React.JSX.Element {
  if (!sources.length) return <p className="lm-tax-muted">No sources attached yet.</p>;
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
  const client = useQueryClient();
  const [editing, setEditing] = useState(false);
  const [saved, setSaved] = useState(false);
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
  if (profile.isPending)
    return (
      <div className="lm-tax-card" role="status" aria-label="Loading tax profile">
        <Skeleton width="45%" height={24} />
        <Skeleton width="90%" />
        <Skeleton width="65%" />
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
  return (
    <div className="lm-tax-layout">
      {saved && (
        <div role="status" className="lm-tax-notice">
          {current.readiness === "NEEDS_RULES"
            ? "Tax profile saved. Choose your rules when you are ready."
            : current.plugin_id === "custom-rules"
              ? "Tax profile saved. You can now review the rules and preview a calculation."
              : "Tax profile saved and its registration is on. Review the rules and preview a calculation."}
        </div>
      )}
      <div className="lm-tax-card">
        <div className="lm-tax-row">
          <h2>Your tax profile</h2>
          <Badge tone="neutral">Draft · revision {current.version}</Badge>
        </div>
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
        <div className="lm-tax-next">
          <h3>
            {current.readiness === "NEEDS_RULES"
              ? "Next: choose your tax rules"
              : "Next: review your rules"}
          </h3>
          <p>
            {current.readiness === "NEEDS_RULES"
              ? "Your profile is saved. Add a supported rule pack or the custom rules your accountant provides."
              : "Check eligibility, dates and rule sources with your accountant before relying on a calculation."}
          </p>
          <div className="lm-tax-actions">
            <Button
              onClick={() => {
                setSaved(false);
                setEditing(true);
              }}
            >
              {current.readiness === "NEEDS_RULES" ? "Choose rules" : "Edit profile"}
            </Button>
            <Button
              variant="secondary"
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
        </div>
        <details className="lm-tax-rule-options">
          <summary>Rule sources and saved version</summary>
          <SourceList sources={current.source_refs} />
          <p className="lm-tax-muted">
            Calculator: {current.calculator_version}. Saved {current.created_at}.
          </p>
          <code className="lm-tax-digest">{current.snapshot_digest}</code>
        </details>
      </div>
      <TaxPreviewCard
        key={tenant + ":" + current.version}
        tenant={tenant}
        profile={current}
        currency={preferences.data?.base_currency}
      />
      <TaxRegistrations
        key={tenant + ":registrations:" + current.version}
        tenant={tenant}
        country={current.country}
      />
      <p className="lm-tax-muted">
        This workspace prepares tax rules and draft calculations. Income-tax filing is not
        available.
      </p>
    </div>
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
  const [saving, setSaving] = useState(false);
  const alive = useRef(true);
  const inFlight = useRef(false);
  const controller = useRef<AbortController | null>(null);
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
      const result = await taxV2Api.saveProfile(
        input,
        commandIdempotencyKey("tax.profile.save:" + tenant, input),
        { signal: controller.current.signal },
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
        <div>
          <h2>{profile ? "Edit tax setup" : "Let's set up your taxes"}</h2>
          <p className="lm-tax-muted">A few details help find the rules that fit.</p>
        </div>
        {onCancel && (
          <Button variant="ghost" disabled={saving} onClick={onCancel}>
            Cancel
          </Button>
        )}
      </div>
      <ol className="lm-tax-steps" aria-label="Setup progress">
        {stepLabels.map((label, index) => (
          <li key={label} aria-current={index === step ? "step" : undefined}>
            <span>{index + 1}</span>
            {label}
          </li>
        ))}
      </ol>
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
                <FormField
                  label="Country code"
                  htmlFor={id + "-country-code"}
                  required
                  hint="Two-letter code, such as TH."
                >
                  <TextField
                    id={id + "-country-code"}
                    size="md"
                    maxLength={2}
                    value={country}
                    onChange={(event) => {
                      countryTouched.current = true;
                      setCountry(event.target.value.toUpperCase());
                      resetRules();
                    }}
                  />
                </FormField>
              )}
              <FormField
                label="Accounting profile"
                htmlFor={id + "-kind"}
                required
                hint="Choose how you account for money."
              >
                <Select
                  id={id + "-kind"}
                  size="md"
                  value={kind}
                  onChange={(event) => {
                    setKind(event.target.value as TaxEntityKind);
                    resetRules();
                  }}
                >
                  <option value="">Choose profile</option>
                  {ENTITY_KINDS.map((entry) => (
                    <option key={entry.value} value={entry.value}>
                      {entry.label}
                    </option>
                  ))}
                </Select>
              </FormField>
              <FormField
                label="Period starts"
                htmlFor={id + "-start"}
                required
                hint="Use your reporting period's actual dates."
              >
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
              <p className="lm-tax-muted">
                {countryName(country)} · {kind ? entityLabel(kind) : ""} · Rules available on{" "}
                {start}
              </p>
              {catalog.isFetching && <p role="status">Finding rule engines…</p>}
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
                    <p className="lm-tax-notice">
                      You can review this setup. A workspace owner must save changes.
                    </p>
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
                        <span>
                          Save your country and profile now. Add rules when you are ready.
                        </span>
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
                          <span>{entry.reason}</span>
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
                      <FormField
                        label="Tax jurisdiction"
                        htmlFor={id + "-jurisdiction"}
                        hint="Use the country code or a subdivision, such as US-CA."
                      >
                        <TextField
                          id={id + "-jurisdiction"}
                          size="md"
                          maxLength={16}
                          value={customJurisdiction}
                          placeholder={country}
                          onChange={(event) =>
                            setCustomJurisdiction(event.target.value.toUpperCase())
                          }
                        />
                      </FormField>
                      <CustomRuleEditor rules={rules} onChange={setRules} tenant={tenant} />
                    </>
                  )}
                  {selected && (
                    <FormField
                      label="Rule sources"
                      htmlFor={id + "-sources"}
                      required={custom}
                      hint="Add an official URL or accountant's document reference, one per line."
                    >
                      <textarea
                        id={id + "-sources"}
                        className="lm-tax-textarea"
                        rows={3}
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
              <h3>Review your setup</h3>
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
                  {rules.length} custom {rules.length === 1 ? "rule" : "rules"} with{" "}
                  {sourcesList.length} source{" "}
                  {sourcesList.length === 1 ? "reference" : "references"}.
                </p>
              )}
              {engine && !custom && (
                <FormField
                  label={engine.registration_label || "Registration number"}
                  htmlFor={id + "-registration"}
                  hint="Optional. Saving turns on this registration and creates its tax codes."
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
              <p className="lm-tax-notice">
                Save this setup as a draft. Review rules and eligibility before using a calculation.
                Filing is not enabled.
              </p>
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
}): React.JSX.Element | null {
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
  if (!profile.codes.length) return null;
  const result = preview.data;
  return (
    <section className="lm-tax-card">
      <div className="lm-tax-row">
        <div>
          <h2>Preview a calculation</h2>
          <p className="lm-tax-muted">Try the saved rules before using them.</p>
        </div>
        <Badge tone="neutral">Draft</Badge>
      </div>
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
          <p className="lm-tax-notice">
            This rule has no active dates in your reporting period. Review your setup to choose an
            applicable rule.
          </p>
        )}
        <div className="lm-tax-actions">
          <Button type="submit" variant="secondary" loading={preview.isFetching} disabled={!valid}>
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
                <dd>{result.calculation.base_amount}</dd>
              </div>
              <div>
                <dt>Tax</dt>
                <dd>{result.calculation.tax_amount}</dd>
              </div>
              <div>
                <dt>Total {currency ? "(" + currency + ")" : ""}</dt>
                <dd>{result.calculation.gross_amount}</dd>
              </div>
            </dl>
            {result.calculation.components.map((part, index) => (
              <div className="lm-tax-row" key={index}>
                <span>
                  {part.name} · {part.rate}%
                </span>
                <strong>{part.tax_amount}</strong>
              </div>
            ))}
            <p className="lm-tax-muted">
              Profile revision {result.profile_version} · {result.plugin_id} v
              {result.plugin_version} · Review required
            </p>
          </div>
        )}
      </form>
    </section>
  );
}
