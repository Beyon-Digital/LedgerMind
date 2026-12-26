//! What the firm screens share: cache keys, the firm a person is working in,
//! link addresses and the sentence for each refusal.
//!
//! Firm data belongs to the signed-in person, not to a workspace, so its keys
//! are session-scoped: they survive a workspace switch and are removed on
//! sign-out. The one exception is the list of firms attached to a workspace,
//! which is the workspace owner's and is keyed under the workspace.

import { useSyncExternalStore } from "react";
import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import { ApiError, FIRM_REFUSALS, firmApi, type Firm } from "@finops/api-client";

import { onWorkspaceChange } from "../../lib/active-workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { isLocalRuntime } from "../../lib/runtime-config";

export const firmKeys = {
  all: () => [...workspaceKeys.sessionAll(), "firm"] as const,
  firms: () => [...firmKeys.all(), "firms"] as const,
  firm: (firm: string) => [...firmKeys.all(), firm] as const,
  clients: (firm: string) => [...firmKeys.firm(firm), "clients"] as const,
  assignments: (firm: string, tenant: string) =>
    [...firmKeys.clients(firm), tenant, "assignments"] as const,
  members: (firm: string) => [...firmKeys.firm(firm), "members"] as const,
  links: (firm: string) => [...firmKeys.firm(firm), "links"] as const,
  inbox: (firm: string) => [...firmKeys.firm(firm), "inbox"] as const,
  ofWorkspace: (tenant: string) => [...workspaceKeys.tenant(tenant), "firms"] as const,
};

/** The firms the signed-in person is in. Firms group cloud workspaces: the
 * local runtime has none, so it is never asked. */
export function useFirms(): UseQueryResult<Firm[]> {
  return useQuery({
    queryKey: firmKeys.firms(),
    queryFn: ({ signal }) => firmApi.firms({ signal }),
    staleTime: stale.tenants,
    enabled: !isLocalRuntime(),
  });
}

/** Whether the menu shows Clients: only for someone in at least one firm. */
export function useIsFirmMember(): boolean {
  const firms = useFirms();
  return (firms.data?.length ?? 0) > 0;
}

const CHOICE_KEY = "ledgermind.firm.active";
const listeners = new Set<() => void>();

function stored(): string | null {
  try {
    return localStorage.getItem(CHOICE_KEY);
  } catch {
    return null;
  }
}

let chosen: string | null = stored();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function choose(firmId: string | null): void {
  chosen = firmId;
  try {
    if (firmId === null) localStorage.removeItem(CHOICE_KEY);
    else localStorage.setItem(CHOICE_KEY, firmId);
  } catch {
    /* storage is unavailable: the choice lasts until the page reloads */
  }
  for (const listener of listeners) listener();
}

/** Work in another of the person's firms. Remembered on this device until they
 * sign out; an id that is no longer one of their firms is ignored. */
export function chooseFirm(firmId: string): void {
  choose(firmId);
}

onWorkspaceChange(({ sessionEnded }) => {
  if (sessionEnded) choose(null);
});

export interface FirmContext {
  query: UseQueryResult<Firm[]>;
  firms: Firm[];
  /** The firm the screens show: the stored choice, else the first. */
  firm: Firm | null;
}

export function useFirmContext(): FirmContext {
  const query = useFirms();
  const choice = useSyncExternalStore(subscribe, () => chosen);
  const firms = query.data ?? [];
  return { query, firms, firm: firms.find((firm) => firm.id === choice) ?? firms[0] ?? null };
}

const origin = (): string => globalThis.location?.origin ?? "";

/** The address a person opens to join the firm. */
export function memberLinkUrl(token: string): string {
  return `${origin()}/app/firm/join?token=${encodeURIComponent(token)}`;
}

/** The address a workspace's owner opens to attach the firm. */
export function clientLinkUrl(token: string): string {
  return `${origin()}/app/firm/attach?token=${encodeURIComponent(token)}`;
}

export const EXPIRY_OPTIONS = [
  { value: "24", label: "1 day" },
  { value: "72", label: "3 days" },
  { value: "168", label: "7 days" },
] as const;

/** "reason (409)" becomes "reason". */
function plainReason(message: string): string {
  return message.replace(/\s*\(\d{3}\)\s*$/, "").trim();
}

function sentence(reason: string): string {
  return reason.charAt(0).toUpperCase() + reason.slice(1) + (/[.!?]$/.test(reason) ? "" : ".");
}

export const GENERIC_ERROR = "Something went wrong. Try again.";
export const DEAD_LINK =
  "This link has already been used, has expired or was withdrawn. Ask for a new one.";

/** Which thing went wrong with a link. */
export type LinkFailure = "dead" | "wrong_kind" | "not_owner" | null;

/** The reason the server gave, when it gave one. */
export function namedLinkFailure(error: unknown): LinkFailure {
  if (!(error instanceof ApiError)) return null;
  switch (error.code) {
    case FIRM_REFUSALS.linkNotUsable:
      return "dead";
    case FIRM_REFUSALS.linkWrongKind:
      return "wrong_kind";
    case FIRM_REFUSALS.notWorkspaceOwner:
      return "not_owner";
    default:
      return null;
  }
}

/** Why opening a link failed. A refusal with no reason still means the link
 * opens nothing; anything else may be tried again. */
export function linkFailure(error: unknown): LinkFailure {
  return namedLinkFailure(error) ?? (isForbidden(error) || isNotFound(error) ? "dead" : null);
}

/** What a firm call was doing when it was refused: the same status means a
 * different thing on each. */
export type FirmAction =
  | "create"
  | "link"
  | "attach"
  | "ceiling"
  | "end"
  | "assign"
  | "unassign"
  | "member";

/** What to tell a person when a firm call fails. Never a code or a stack. */
export function firmErrorMessage(error: unknown, action: FirmAction): string {
  if (!(error instanceof ApiError)) return GENERIC_ERROR;
  const reason = plainReason(error.message);
  if (error.status === 409) {
    if (/at least one partner/i.test(reason)) {
      return "A firm needs at least one partner. Make someone else a partner first.";
    }
    if (/already a member/i.test(reason)) {
      return "That person is already in this workspace another way.";
    }
    if (/already attached/i.test(reason)) return "This firm is already attached to that workspace.";
    if (/too many open links/i.test(reason)) {
      return "This firm has too many open links. Withdraw one first.";
    }
    if (/not ready/i.test(reason)) return "That workspace is not ready yet.";
    return sentence(reason);
  }
  if (error.status === 403) {
    switch (action) {
      case "assign":
        return "That role is above what this client allows.";
      case "attach":
        return "Only the owner of that workspace can attach a firm to it.";
      case "ceiling":
      case "end":
        return "Only the workspace owner can do that.";
      case "member":
        return "Only a partner can do that.";
      case "link":
        return "Only a partner or manager can do that.";
      default:
        return "You can’t do that in this firm.";
    }
  }
  if (error.status === 404) {
    return action === "unassign"
      ? "That person is no longer on this client."
      : "We couldn’t find that. It may have been removed.";
  }
  if (error.status === 400 && reason) return sentence(reason);
  return GENERIC_ERROR;
}

export const isForbidden = (error: unknown): boolean =>
  error instanceof ApiError && error.status === 403;
export const isNotFound = (error: unknown): boolean =>
  error instanceof ApiError && error.status === 404;
