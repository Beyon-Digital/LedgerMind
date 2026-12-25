//! What the client-migration screens share: addresses, cache keys and the
//! sentence for each refusal. The server's problems with files and figures come
//! in words already; only the refusals of a request are put into them here.

import { ApiError } from "@finops/api-client";

import { workspaceKeys } from "../../lib/query";

export const IMPORTS_HREF = "/app/setup/import";
export const importHref = (id: string): string => `${IMPORTS_HREF}/${encodeURIComponent(id)}`;

export const importKeys = {
  all: (tenant: string) => [...workspaceKeys.tenant(tenant), "imports"] as const,
  list: (tenant: string) => [...importKeys.all(tenant), "list"] as const,
  formats: (tenant: string) => [...importKeys.all(tenant), "formats"] as const,
  one: (tenant: string, id: string) => [...importKeys.all(tenant), "one", id] as const,
  review: (tenant: string, id: string) => [...importKeys.one(tenant, id), "review"] as const,
};

const sentence = (text: string): string =>
  text.charAt(0).toUpperCase() + text.slice(1) + (/[.!?]$/.test(text) ? "" : ".");

/** The review a person approved is no longer what posting would do. */
export const reviewMoved = (error: unknown): boolean =>
  error instanceof ApiError && /changed since this review/.test(error.message);

export function importMessage(error: unknown): string {
  if (!(error instanceof ApiError)) return "Something went wrong. Try again.";
  const reason = error.message
    .replace(/^\[[A-Z_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)\s*$/, "")
    .trim();
  if (/capability:|not_allowed/.test(reason)) return "Your role here can’t import books.";
  if (/file_storage_not_configured/.test(reason))
    return "This server has nowhere to keep files yet. Ask whoever runs it to set up file storage.";
  if (/import_storage/.test(reason) || error.status === 0 || error.status >= 500)
    return "The server did not answer. Try again.";
  if (error.status === 404) return "That is no longer here. Reload the page.";
  if (error.status === 413 || /too_large|TOO_LARGE/.test(`${error.code} ${reason}`))
    return "That file is too large. Export it in smaller parts.";
  // The rest are the server's own words; a bare code is not.
  return /\s/.test(reason) ? sentence(reason) : "That could not be done. Try again.";
}
