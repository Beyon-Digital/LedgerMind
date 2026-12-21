import type { SettingKey } from "@/lib/types";

export interface Field {
  name: string;
  label: string;
  hint?: string;
  kind: "text" | "number" | "list";
}

export const SETTINGS: Record<
  SettingKey,
  { title: string; noun: string; about: string; fields: Field[]; secret?: string }
> = {
  relay: {
    title: "Relay limits",
    noun: "relay limits",
    about: "Caps on the Copilot calls the hosted service forwards to the model.",
    fields: [
      { name: "rate_per_min", label: "Requests a minute per account", kind: "number" },
      { name: "concurrency", label: "Requests at once per account", kind: "number" },
      { name: "max_tokens", label: "Most tokens in one answer", kind: "number" },
      { name: "provider_code", label: "AI provider code", kind: "text" },
      {
        name: "model_allowlist",
        label: "Allowed models",
        hint: "Separate with commas.",
        kind: "list",
      },
    ],
  },
  billing_service: {
    title: "Billing service",
    noun: "billing service",
    about: "Where people are sent to buy credits and plans.",
    fields: [{ name: "url", label: "Address", hint: "An https address.", kind: "text" }],
    secret: "Access token",
  },
  mail_gateway: {
    title: "Mail gateway",
    noun: "mail gateway",
    about: "The service that receives emailed bills and sends documents.",
    fields: [{ name: "url", label: "Address", hint: "An https address.", kind: "text" }],
    secret: "Access token",
  },
  web_search: {
    title: "Web search",
    noun: "web search",
    about: "Which search engine Copilot uses.",
    fields: [{ name: "provider", label: "Engine", hint: "brave or duckduckgo.", kind: "text" }],
    secret: "Brave API key",
  },
};

/** The fields as typed, turned into the value the server checks. Empty fields are left out. */
export function settingValue(fields: Field[], typed: Record<string, string>) {
  const value: Record<string, unknown> = {};
  for (const field of fields) {
    const text = (typed[field.name] ?? "").trim();
    if (!text) continue;
    if (field.kind === "number") value[field.name] = Number(text);
    else if (field.kind === "list") {
      value[field.name] = text
        .split(",")
        .map((item) => item.trim())
        .filter(Boolean);
    } else value[field.name] = text;
  }
  return value;
}

export function typedValue(value: unknown): string {
  return Array.isArray(value) ? value.join(", ") : value == null ? "" : String(value);
}
