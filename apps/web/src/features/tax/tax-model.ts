import type {
  SaveTaxProfileInput,
  TaxEngine,
  TaxEntityKind,
  TaxProfile,
  TaxProfileCode,
  TaxRuleDefinition,
} from "@finops/api-client";

export const ENTITY_KINDS: Array<{ value: TaxEntityKind; label: string }> = [
  { value: "PERSONAL", label: "Personal" },
  { value: "SOLE_PROPRIETOR", label: "Sole proprietor / freelancer" },
  { value: "COMPANY", label: "Company" },
  { value: "PARTNERSHIP", label: "Partnership" },
  { value: "NONPROFIT", label: "Nonprofit" },
];

export const COMMON_COUNTRIES = [
  ["AU", "Australia"],
  ["BR", "Brazil"],
  ["CA", "Canada"],
  ["CN", "China"],
  ["FR", "France"],
  ["DE", "Germany"],
  ["IN", "India"],
  ["ID", "Indonesia"],
  ["IE", "Ireland"],
  ["IT", "Italy"],
  ["JP", "Japan"],
  ["KE", "Kenya"],
  ["MY", "Malaysia"],
  ["MX", "Mexico"],
  ["NL", "Netherlands"],
  ["NZ", "New Zealand"],
  ["NG", "Nigeria"],
  ["PK", "Pakistan"],
  ["PH", "Philippines"],
  ["SA", "Saudi Arabia"],
  ["SG", "Singapore"],
  ["ZA", "South Africa"],
  ["KR", "South Korea"],
  ["ES", "Spain"],
  ["SE", "Sweden"],
  ["CH", "Switzerland"],
  ["AE", "United Arab Emirates"],
  ["GB", "United Kingdom"],
  ["US", "United States"],
] as const;

export function countryName(code: string): string {
  try {
    return new Intl.DisplayNames(["en"], { type: "region" }).of(code) ?? code;
  } catch {
    return code;
  }
}

export function entityLabel(kind: TaxEntityKind): string {
  return ENTITY_KINDS.find((entry) => entry.value === kind)?.label ?? kind;
}

export function engineKey(
  engine: Pick<TaxEngine, "plugin_id" | "plugin_version" | "jurisdiction">,
): string {
  return [engine.plugin_id, engine.plugin_version, engine.jurisdiction].join(":");
}

export function validDate(value: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const timestamp = Date.parse(value + "T00:00:00Z");
  return Number.isFinite(timestamp) && new Date(timestamp).toISOString().slice(0, 10) === value;
}

export function previewDateRange(
  profile: Pick<TaxProfile, "period_start" | "period_end">,
  rule?: TaxProfileCode,
): { start: string; end: string; available: boolean } {
  const start =
    rule?.effective_from && rule.effective_from > profile.period_start
      ? rule.effective_from
      : profile.period_start;
  const end =
    rule?.effective_to && rule.effective_to < profile.period_end
      ? rule.effective_to
      : profile.period_end;
  return { start, end, available: Boolean(rule?.is_active) && start <= end };
}

export function jurisdictionProblem(country: string, jurisdiction: string): string | null {
  if (
    jurisdiction.length > 16 ||
    !/^[A-Z0-9-]+$/.test(jurisdiction) ||
    (jurisdiction !== country &&
      (!jurisdiction.startsWith(country + "-") || jurisdiction.length < 4))
  ) {
    return "Use your country code or a subdivision of it, such as US-CA.";
  }
  return null;
}

export function profileProblem(input: {
  country: string;
  entity_kind: string;
  period_start: string;
  period_end: string;
}): string | null {
  if (!/^[A-Z]{2}$/.test(input.country)) return "Choose a country or enter its two-letter code.";
  if (!ENTITY_KINDS.some((kind) => kind.value === input.entity_kind))
    return "Choose a personal or business profile.";
  if (!validDate(input.period_start) || !validDate(input.period_end))
    return "Choose valid start and end dates.";
  if (input.period_end < input.period_start)
    return "The end date must be on or after the start date.";
  return null;
}

export function blankRule(): TaxRuleDefinition {
  return {
    code: "",
    name: "",
    jurisdiction: "",
    inclusive: false,
    components: [{ name: "", rate: "", account_number: "", compound: false }],
  };
}

/** Preserve decimal strings. Calculation belongs to the engine. */
export function customRuleProblem(rules: TaxRuleDefinition[], sources: string[]): string | null {
  if (!rules.length || rules.length > 64) return "Add between 1 and 64 tax rules.";
  if (!sources.length) return "Add at least one source for your custom rules.";
  if (sources.length > 32 || sources.some((source) => !source.trim() || source.length > 512)) {
    return "Use up to 32 sources, each no longer than 512 characters.";
  }
  const codes = new Set<string>();
  for (const rule of rules) {
    if (!rule.code.trim() || !rule.name.trim()) return "Give each rule a code and a name.";
    if (rule.code.trim().length > 31) return "Keep each rule code to 31 characters or fewer.";
    if (codes.has(rule.code.trim())) return "Each rule needs a unique code.";
    codes.add(rule.code.trim());
    if (!rule.components.length || rule.components.length > 32)
      return "Each rule needs between 1 and 32 components.";
    for (const component of rule.components) {
      if (!component.name.trim() || !component.account_number.trim()) {
        return "Give each component a name and an accounting account.";
      }
      if (!/^\d{1,3}(?:\.\d{1,4})?$/.test(component.rate))
        return "Enter each percentage as a decimal, such as 5 or 7.5000.";
    }
    if (rule.effective_from && !validDate(rule.effective_from))
      return "Choose a valid rule start date.";
    if (rule.effective_to && !validDate(rule.effective_to)) return "Choose a valid rule end date.";
    if (rule.effective_from && rule.effective_to && rule.effective_to < rule.effective_from) {
      return "A rule's end date must be on or after its start date.";
    }
  }
  return null;
}

export function normalizeRules(
  rules: TaxRuleDefinition[],
  jurisdiction: string,
): TaxRuleDefinition[] {
  return rules.map((rule) => ({
    code: rule.code.trim(),
    name: rule.name.trim(),
    jurisdiction,
    inclusive: rule.inclusive,
    effective_from: rule.effective_from || null,
    effective_to: rule.effective_to || null,
    components: rule.components.map((component) => ({
      name: component.name.trim(),
      rate: component.rate.trim(),
      account_number: component.account_number.trim(),
      compound: component.compound ?? false,
    })),
  }));
}

export function sourcesFromText(text: string): string[] {
  return [
    ...new Set(
      text
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean),
    ),
  ];
}

export function safeSourceUrl(source: string): string | null {
  try {
    const url = new URL(source);
    return url.protocol === "https:" || url.protocol === "http:" ? url.href : null;
  } catch {
    return null;
  }
}

export function rulesInput(
  input: SaveTaxProfileInput,
  engine: TaxEngine | undefined,
  customRules: TaxRuleDefinition[],
): SaveTaxProfileInput {
  const jurisdiction = engine?.jurisdiction ?? input.country;
  return {
    ...input,
    jurisdiction,
    plugin_id: engine?.plugin_id ?? null,
    plugin_version: engine?.plugin_version ?? null,
    custom_codes:
      engine?.plugin_id === "custom-rules" ? normalizeRules(customRules, jurisdiction) : [],
  };
}

export type TaxTabKey = "returns" | "papers" | "setup";

/**
 * The areas of the tax page. Returns come from the books; working papers are a
 * month put together by hand, for records that are not in them. Both are GST,
 * which is India's, so they render only once the country is known to be India:
 * never while it is still loading, and never for any other country.
 */
export function taxTabs(
  country: string | null | undefined,
  loading: boolean,
): Array<{ key: TaxTabKey; label: string; icon: "tax" | "document" | "settings" }> {
  const tabs: ReturnType<typeof taxTabs> = [{ key: "setup", label: "Tax setup", icon: "settings" }];
  if (!loading && country?.toUpperCase() === "IN")
    tabs.unshift(
      { key: "returns", label: "Returns", icon: "tax" },
      { key: "papers", label: "Working papers", icon: "document" },
    );
  return tabs;
}
