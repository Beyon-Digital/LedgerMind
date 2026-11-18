import type { ProviderKind } from "@/lib/types";

const LOOPBACK_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]", "host.docker.internal"]);

/**
 * The server's endpoint rules, checked before sending: Azure needs one, others may omit it
 * (the default is used) unless the preset says the admin must enter one (`required`), and
 * any given value must be an absolute https URL without embedded credentials (http only
 * for localhost).
 */
export function endpointProblem(
  kind: ProviderKind,
  value: string,
  required: boolean = kind === "azure_openai",
): string | null {
  const text = value.trim();
  if (kind === "mock") return null;
  if (!text) return required ? "Enter the endpoint URL." : null;
  if (text.length > 500 || /\s/.test(text)) {
    return "Enter an absolute URL of at most 500 characters, without spaces.";
  }
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return "Enter an absolute URL, for example https://my-resource.openai.azure.com/openai/v1.";
  }
  if (url.username || url.password) return "The endpoint must not contain credentials.";
  if (url.protocol === "https:") return null;
  if (url.protocol === "http:" && LOOPBACK_HOSTS.has(url.hostname)) return null;
  return "The endpoint must use https (http is allowed only for localhost).";
}

export function deploymentProblem(value: string): string | null {
  const text = value.trim();
  if (!text) return "Enter the deployment name.";
  if (/\s/.test(text)) return "The deployment name cannot contain spaces.";
  if (text.length > 127) return "The deployment name is at most 127 characters.";
  return null;
}
