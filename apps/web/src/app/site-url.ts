//! The public site this deployment links to: `siteUrl` in `/runtime-config.json`,
//! or `VITE_SITE_URL` at build time. A deployment that sets neither shows no link.

export function siteUrl(): string | null {
  const injected = window.__LEDGERMIND_CONFIG__ as { siteUrl?: unknown } | undefined;
  const env = import.meta.env as Record<string, unknown>;
  const value = injected?.siteUrl ?? env.VITE_SITE_URL;
  if (typeof value !== "string" || !value) return null;
  try {
    const url = new URL(value);
    return url.protocol === "https:" || url.protocol === "http:" ? url.href : null;
  } catch {
    return null;
  }
}
