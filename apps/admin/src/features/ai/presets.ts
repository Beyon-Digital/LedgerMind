import { toMicro, trimDecimal } from "@/lib/credits";
import type { Preset, PresetKeyMode, Provider, ProviderKind, WireApi } from "@/lib/types";

export const WIRE_API_LABEL: Record<WireApi, string> = {
  responses: "Responses",
  chat_completions: "Chat Completions",
  anthropic_messages: "Anthropic Messages",
};

export const KIND_LABEL: Record<ProviderKind, string> = {
  azure_openai: "Azure OpenAI",
  openai: "OpenAI-compatible",
  anthropic: "Anthropic",
  mock: "Mock",
};

/** The API style a stored provider uses. Rows written before the field existed use Chat Completions. */
export function wireApiOf(provider: Pick<Provider, "wire_api" | "kind">): WireApi {
  return provider.kind === "mock" ? "chat_completions" : (provider.wire_api ?? "chat_completions");
}

/** "in 1.2 · out 3.6 · ×2" for a priced provider, "Unpriced" when it has no rates. */
export function pricingSummary(
  provider: Pick<Provider, "input_credits_per_1k" | "output_credits_per_1k" | "credit_multiplier">,
): string {
  const input = provider.input_credits_per_1k;
  const output = provider.output_credits_per_1k;
  if (!input && !output) return "Unpriced";
  const rate = (value: string | null | undefined) => (value ? trimDecimal(value) : "none");
  const parts = [`in ${rate(input)}`, `out ${rate(output)}`];
  const multiplier = provider.credit_multiplier;
  if (multiplier && toMicro(multiplier) !== 1_000_000n) parts.push(`×${trimDecimal(multiplier)}`);
  return parts.join(" · ");
}

/** Kinds that cannot work without at least one model ID (Azure takes the deployment instead). */
export function modelsRequired(kind: ProviderKind): boolean {
  return kind === "openai" || kind === "anthropic";
}

/** API styles the form may offer when no preset says (an edited provider without a known preset). */
export function wireChoicesForKind(kind: ProviderKind): WireApi[] {
  if (kind === "openai") return ["responses", "chat_completions", "anthropic_messages"];
  return kind === "azure_openai" ? ["responses", "chat_completions"] : ["chat_completions"];
}

/** Two letters from the label, for the neutral tile. "Azure OpenAI" gives AO, "OpenRouter" gives OR, "Groq" gives GR. */
export function monogram(label: string): string {
  const words = label
    .replace(/(\p{Ll})(\p{Lu})/gu, "$1 $2")
    .split(/[^\p{L}\p{N}]+/u)
    .map((word) => word.trim())
    .filter(Boolean);
  if (words.length === 0) return "?";
  const letters =
    words.length > 1 ? `${words[0]?.[0] ?? ""}${words[1]?.[0] ?? ""}` : words[0]!.slice(0, 2);
  return letters.toUpperCase();
}

/** `suggested` when free, else `suggested-2`, `suggested-3`... Never collides with an existing code. */
export function uniqueCode(suggested: string, existing: Iterable<string>): string {
  const taken = new Set(existing);
  const base = suggested.trim() || "provider";
  if (!taken.has(base)) return base;
  for (let n = 2; ; n += 1) {
    const candidate = `${base}-${n}`;
    if (!taken.has(candidate)) return candidate;
  }
}

const LOCAL_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]", "host.docker.internal"]);

export function isLocalEndpoint(endpoint: string | null): boolean {
  if (!endpoint) return false;
  try {
    return LOCAL_HOSTS.has(new URL(endpoint).hostname);
  } catch {
    return false;
  }
}

/** Short facts shown on a preset row. Text only, never colour alone. */
export function presetBadges(preset: Preset): string[] {
  const badges: string[] = [];
  if (preset.wire_api_choices.includes("responses")) badges.push("Responses API");
  if (preset.kind === "mock") badges.push("No network");
  else if (preset.api_key === "none") badges.push("No key needed");
  if (isLocalEndpoint(preset.endpoint)) badges.push("Local");
  return badges;
}

export function matchesPreset(preset: Preset, query: string): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  return [preset.label, preset.description, preset.id, preset.kind, ...presetBadges(preset)].some(
    (text) => text.toLowerCase().includes(needle),
  );
}

/**
 * What the form knows about a provider's shape. Comes from the preset when there is one;
 * otherwise (an edited provider whose preset is unknown) it is derived from the kind.
 */
export interface ProviderShape {
  kind: ProviderKind;
  /** Suggested endpoint, empty when the admin must enter one. */
  endpoint: string;
  endpointHint: string | null;
  endpointRequired: boolean;
  wireApi: WireApi;
  wireChoices: WireApi[];
  keyMode: PresetKeyMode;
  supportsDiscovery: boolean;
}

export function shapeFromPreset(preset: Preset): ProviderShape {
  return {
    kind: preset.kind,
    endpoint: preset.endpoint ?? "",
    endpointHint: preset.endpoint_hint,
    endpointRequired: preset.kind === "azure_openai" || preset.endpoint === null,
    wireApi: preset.wire_api,
    wireChoices: preset.wire_api_choices.length > 0 ? preset.wire_api_choices : [preset.wire_api],
    keyMode: preset.api_key,
    supportsDiscovery: preset.supports_discovery,
  };
}

export function shapeFromProvider(provider: Provider, preset: Preset | undefined): ProviderShape {
  if (preset && preset.kind === provider.kind) {
    return { ...shapeFromPreset(preset), wireApi: wireApiOf(provider) };
  }
  return {
    kind: provider.kind,
    endpoint: provider.endpoint ?? "",
    endpointHint: null,
    endpointRequired: provider.kind === "azure_openai",
    wireApi: wireApiOf(provider),
    wireChoices: wireChoicesForKind(provider.kind),
    keyMode: provider.kind === "mock" ? "none" : "optional",
    // Azure lists base models, not deployments, so its ids would mislead.
    supportsDiscovery: provider.kind === "openai" || provider.kind === "anthropic",
  };
}
