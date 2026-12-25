//! Accounting firms (ADR-0018): the calls of `/api/v2/firm/*` and the words the
//! firm screens share. Every call acts as the signed-in person, not as a
//! workspace: a firm sits above workspaces. Someone who is not in a firm gets
//! 404 for everything about it.

import { apiFetch, requestJson } from "./http";
import type { CallOptions } from "./http";
import type { MoneyString } from "./finance-v2";
import type { NeedItem } from "./needs-you";

export type FirmRole = "PARTNER" | "MANAGER" | "STAFF";

export const FIRM_ROLES: readonly FirmRole[] = ["PARTNER", "MANAGER", "STAFF"];

/** The workspace roles a firm's person may hold. Never the owner's: the
 * client owns its workspace. */
export type FirmClientRole =
  | "FINANCE_MANAGER"
  | "DATA_ENTRY"
  | "EXTERNAL_AUDITOR"
  | "CA_PARTNER";

export const FIRM_CLIENT_ROLES: readonly FirmClientRole[] = [
  "FINANCE_MANAGER",
  "DATA_ENTRY",
  "EXTERNAL_AUDITOR",
  "CA_PARTNER",
];

/** A firm the caller is in. */
export interface Firm {
  id: string;
  name: string;
  firm_role: FirmRole;
  /** How many of the firm's clients the caller can see: every attached
   * workspace for a partner or manager, the assigned ones for staff. */
  clients: number;
}

/** What creating a firm, or joining one by link, answers. */
export interface FirmMembership {
  id: string;
  name: string;
  firm_role: FirmRole;
}

/** Overdue receivables and payables in one currency. Totals are exact
 * four-decimal text and are never converted to another currency. */
export interface FirmClientCurrencyTotals {
  currency: string;
  receivables_overdue_count: number;
  receivables_overdue_total: MoneyString;
  payables_overdue_count: number;
  payables_overdue_total: MoneyString;
}

/** How far a client's books are closed: `OPEN` when no period is closed, or
 * `CLOSED_TO:<YYYY-MM-DD>` with the last closed day. */
export type FirmCloseState = "OPEN" | `CLOSED_TO:${string}`;

/** What the firm sees of a client without opening its books: counts, states
 * and totals only. Totals are exact four-decimal text. */
export interface FirmClientSummary {
  /** What waits for a person in the workspace, whoever that is. */
  needs_you: number;
  bank_lines_to_review: number;
  /** Overdue receivables in every currency. */
  receivables_overdue_count: number;
  /** What is still owed on them in `currency` only; see `by_currency`. */
  receivables_overdue_total: MoneyString;
  /** Overdue payables in every currency. */
  payables_overdue_count: number;
  /** What is still to pay on them in `currency` only; see `by_currency`. */
  payables_overdue_total: MoneyString;
  /** The workspace's functional currency. */
  currency: string | null;
  /** Overdue totals per currency that has any, the functional currency first.
   * The server always sends it; optional for summaries built before it did. */
  by_currency?: FirmClientCurrencyTotals[];
  /** `OPEN` or `CLOSED_TO:<YYYY-MM-DD>` (`FirmCloseState`). */
  close_state: string | null;
  /** When the next return is due, `YYYY-MM-DD`. `null` until the workspace has
   * a filing calendar. */
  next_filing_date?: string | null;
  /** When a person last changed the books. */
  last_activity_at?: string | null;
  refreshed_at: string;
}

export interface FirmClient {
  tenant_id: string;
  name: string;
  /** The highest workspace role the client lets the firm's people hold. */
  highest_role: string;
  attached_at: string;
  /** The caller's own role in the workspace, however they hold it. */
  your_role: string | null;
  /** How many of the firm's people are on the client. */
  people: number;
  /** `null` until the worker has read the workspace once. */
  summary: FirmClientSummary | null;
}

/** A firm member on a client, with the workspace role they hold there. */
export interface FirmAssignment {
  user_id: string;
  role: string;
  /** The client's own role they hold there, in place of `role`. */
  custom_role_name?: string | null;
  /** Its id, for the role picker. */
  custom_role_id?: string | null;
  /** The note on the link they joined the firm through. */
  label: string | null;
  firm_role: FirmRole;
}

export interface FirmMember {
  user_id: string;
  firm_role: FirmRole;
  label: string | null;
  created_at: string;
  you: boolean;
  /** How many clients they are on through the firm. */
  clients: number;
}

export type FirmLinkKind = "MEMBER" | "CLIENT";

export interface FirmLink {
  id: string;
  kind: FirmLinkKind;
  /** Set on a MEMBER link only. */
  firm_role: FirmRole | null;
  note: string | null;
  created_at: string;
  expires_at: string;
}

/** A new link. `token` is returned this once and never again. */
export interface CreatedFirmLink {
  link: FirmLink;
  token: string;
}

export type NewFirmLink =
  | { kind: "MEMBER"; firm_role: FirmRole; note?: string; ttl_hours?: number }
  | { kind: "CLIENT"; note?: string; ttl_hours?: number };

export interface FirmAttachment {
  firm_id: string;
  tenant_id: string;
  highest_role: string;
}

/** A firm attached to a workspace, as its owner sees it. */
export interface WorkspaceFirm {
  firm_id: string;
  name: string;
  highest_role: string;
  attached_at: string;
  people: number;
  /** The firm's people the owner let in themselves. Ending the firm leaves
   * them: each is removed in the member list. */
  direct: { membership_id: string; user_id: string; role: string }[];
}

/** One thing that waits for the caller in a client workspace: the workspace's
 * own Needs you item, with the workspace it belongs to. Open it by switching
 * to `workspace.tenant_id` and following the item as Needs you does. */
export interface FirmInboxItem extends NeedItem {
  workspace: { tenant_id: string; name: string };
}

/** One page of the inbox across a firm's clients, newest first. */
export interface FirmInboxPage {
  items: FirmInboxItem[];
  /** Pass it back as `cursor` for the next page; `null` on the last one. */
  next_cursor: string | null;
  /** Everything that waits in the clients that were read, not only this page. */
  count: number;
}

/** Why a link route refused (`ApiError.code`, always with status 403), so a
 * screen can say which thing went wrong. */
export const FIRM_REFUSALS = {
  /** The link is unknown, already used, expired or withdrawn. */
  linkNotUsable: "FIRM_LINK_NOT_USABLE",
  /** The link works but is the other kind: a client link opened where a
   * person joins a firm, or a member link where a workspace attaches one. */
  linkWrongKind: "FIRM_LINK_WRONG_KIND",
  /** The caller does not own the workspace they chose. */
  notWorkspaceOwner: "NOT_WORKSPACE_OWNER",
} as const;

const ROOT = "/api/v2/firm";
const seg = encodeURIComponent;
const firmPath = (firm: string): string => `${ROOT}/firms/${seg(firm)}`;
const clientPath = (firm: string, tenant: string): string =>
  `${firmPath(firm)}/clients/${seg(tenant)}`;

const json = (method: string, body?: unknown): RequestInit =>
  body === undefined ? { method } : { method, body: JSON.stringify(body) };

/** A call the server answers with 204 and no body. */
async function send(
  path: string,
  init: RequestInit,
  options: CallOptions,
): Promise<void> {
  const { release } = await apiFetch(path, init, options);
  release();
}

export const firmApi = {
  /** The firms the caller is in. Empty for someone in none. */
  firms: async (options: CallOptions = {}): Promise<Firm[]> =>
    (await requestJson<{ firms: Firm[] }>(`${ROOT}/firms`, {}, options)).firms,
  /** Create a firm. The caller becomes its first partner. */
  createFirm: (name: string, options: CallOptions = {}) =>
    requestJson<FirmMembership>(
      `${ROOT}/firms`,
      json("POST", { name }),
      options,
    ),

  /** Every client for a partner or manager; the assigned ones for staff. */
  clients: async (
    firm: string,
    options: CallOptions = {},
  ): Promise<FirmClient[]> =>
    (
      await requestJson<{ clients: FirmClient[] }>(
        `${firmPath(firm)}/clients`,
        {},
        options,
      )
    ).clients,
  /** Attach the caller's own firm to a workspace the caller owns. */
  attachOwn: (firm: string, tenantId: string, options: CallOptions = {}) =>
    requestJson<FirmAttachment>(
      `${firmPath(firm)}/clients`,
      json("POST", { tenant_id: tenantId }),
      options,
    ),
  /** The workspace's owner only. Assignments above the new role are lowered. */
  setHighestRole: (
    firm: string,
    tenant: string,
    highestRole: string,
    options: CallOptions = {},
  ) =>
    requestJson<{ assignments_lowered: number }>(
      clientPath(firm, tenant),
      json("PATCH", { highest_role: highestRole }),
      options,
    ),
  /** The workspace's owner, or a partner of the firm. */
  endClient: (firm: string, tenant: string, options: CallOptions = {}) =>
    send(clientPath(firm, tenant), json("DELETE"), options),

  /** What waits for the caller across the firm's clients they can open: every
   * client they hold a membership in for a partner or manager, the assigned
   * ones for staff. A client the caller cannot open contributes nothing.
   * `limit` is 1 to 100 (50 when left out). */
  inbox: (
    firm: string,
    page: { limit?: number; cursor?: string | null } = {},
    options: CallOptions = {},
  ) => {
    const query = new URLSearchParams();
    if (page.limit !== undefined) query.set("limit", String(page.limit));
    if (page.cursor) query.set("cursor", page.cursor);
    const suffix = query.toString();
    return requestJson<FirmInboxPage>(
      `${firmPath(firm)}/inbox${suffix ? `?${suffix}` : ""}`,
      {},
      options,
    );
  },

  /** Who from the firm is on a client. Partners and managers only. */
  assignments: async (
    firm: string,
    tenant: string,
    options: CallOptions = {},
  ): Promise<FirmAssignment[]> =>
    (
      await requestJson<{ assignments: FirmAssignment[] }>(
        `${clientPath(firm, tenant)}/assignments`,
        {},
        options,
      )
    ).assignments,
  /** Put a firm member on a client, or change the role they hold there. */
  assign: (
    firm: string,
    tenant: string,
    user: string,
    role: string,
    options: CallOptions = {},
  ) =>
    send(
      `${clientPath(firm, tenant)}/assignments/${seg(user)}`,
      json("PUT", { role }),
      options,
    ),
  unassign: (
    firm: string,
    tenant: string,
    user: string,
    options: CallOptions = {},
  ) =>
    send(
      `${clientPath(firm, tenant)}/assignments/${seg(user)}`,
      json("DELETE"),
      options,
    ),

  members: async (
    firm: string,
    options: CallOptions = {},
  ): Promise<FirmMember[]> =>
    (
      await requestJson<{ members: FirmMember[] }>(
        `${firmPath(firm)}/members`,
        {},
        options,
      )
    ).members,
  /** Partners only. The last partner cannot be demoted (409). */
  changeMemberRole: (
    firm: string,
    user: string,
    role: FirmRole,
    options: CallOptions = {},
  ) =>
    send(
      `${firmPath(firm)}/members/${seg(user)}`,
      json("PATCH", { role }),
      options,
    ),
  /** Partners only. The last partner cannot be removed (409). */
  removeMember: (firm: string, user: string, options: CallOptions = {}) =>
    send(`${firmPath(firm)}/members/${seg(user)}`, json("DELETE"), options),

  /** A single-use link: MEMBER brings a person into the firm (partners), CLIENT
   * lets a workspace's owner attach the firm (partners and managers). */
  createLink: (firm: string, input: NewFirmLink, options: CallOptions = {}) =>
    requestJson<CreatedFirmLink>(
      `${firmPath(firm)}/links`,
      json("POST", input),
      options,
    ),
  /** The links that can still be used, newest first: not used, not withdrawn,
   * not expired. Partners and managers only. A link's token is never listed;
   * it is given once, by `createLink`. */
  links: async (firm: string, options: CallOptions = {}): Promise<FirmLink[]> =>
    (
      await requestJson<{ links: FirmLink[] }>(
        `${firmPath(firm)}/links`,
        {},
        options,
      )
    ).links,
  revokeLink: (firm: string, link: string, options: CallOptions = {}) =>
    send(`${firmPath(firm)}/links/${seg(link)}`, json("DELETE"), options),

  /** Join the firm behind a MEMBER link. Refused with
   * `FIRM_REFUSALS.linkNotUsable` or `.linkWrongKind`. */
  acceptMemberLink: (token: string, options: CallOptions = {}) =>
    requestJson<FirmMembership>(
      `${ROOT}/member-links/${seg(token)}/accept`,
      json("POST"),
      options,
    ),
  /** The firm behind a CLIENT link, before attaching it. */
  clientLink: (token: string, options: CallOptions = {}) =>
    requestJson<{ id: string; name: string }>(
      `${ROOT}/client-links/${seg(token)}`,
      {},
      options,
    ),
  /** Attach the firm behind a CLIENT link to a workspace the caller owns.
   * Refused with `FIRM_REFUSALS.notWorkspaceOwner`, `.linkNotUsable` or
   * `.linkWrongKind`. */
  acceptClientLink: (
    token: string,
    input: { tenant_id: string; highest_role: string },
    options: CallOptions = {},
  ) =>
    requestJson<FirmAttachment>(
      `${ROOT}/client-links/${seg(token)}/accept`,
      json("POST", input),
      options,
    ),

  /** The firms attached to a workspace, for its owner. */
  workspaceFirms: async (
    tenant: string,
    options: CallOptions = {},
  ): Promise<WorkspaceFirm[]> =>
    (
      await requestJson<{ firms: WorkspaceFirm[] }>(
        `${ROOT}/workspaces/${seg(tenant)}/firms`,
        {},
        options,
      )
    ).firms,
};

/** What each highest role admits. The server decides by comparing the roles'
 * capabilities (`firms::role_within`) and refuses anything else with 403; this
 * is the same answer for today's roles, so a screen offers only what will be
 * accepted. */
const WITHIN: Record<FirmClientRole, readonly FirmClientRole[]> = {
  FINANCE_MANAGER: FIRM_CLIENT_ROLES,
  DATA_ENTRY: ["DATA_ENTRY"],
  EXTERNAL_AUDITOR: ["EXTERNAL_AUDITOR"],
  CA_PARTNER: ["CA_PARTNER", "EXTERNAL_AUDITOR"],
};

const isClientRole = (role: string): role is FirmClientRole =>
  (FIRM_CLIENT_ROLES as readonly string[]).includes(role);

/** Whether `role` can do nothing the client's highest role cannot. */
export function roleWithin(role: string, highest: string): boolean {
  return (
    isClientRole(role) &&
    isClientRole(highest) &&
    WITHIN[highest].includes(role)
  );
}

/** The roles a firm member may be given on a client with this highest role. */
export function assignableRoles(highest: string): FirmClientRole[] {
  return FIRM_CLIENT_ROLES.filter((role) => roleWithin(role, highest));
}

const FIRM_ROLE_LABELS: Record<FirmRole, string> = {
  PARTNER: "Partner",
  MANAGER: "Manager",
  STAFF: "Staff",
};

export function firmRoleLabel(role: string): string {
  const known = FIRM_ROLE_LABELS[role as FirmRole];
  if (known) return known;
  const words = role.toLowerCase().replace(/_/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : "Member";
}

export type FirmClientStatus = "NEEDS_YOU" | "OVERDUE" | "UP_TO_DATE";

export const CLIENT_STATUS_LABELS: Record<FirmClientStatus, string> = {
  NEEDS_YOU: "Needs you",
  OVERDUE: "Overdue",
  UP_TO_DATE: "Up to date",
};

/** A client's state in words, from its summary. A client can need a person
 * and have something overdue at once; it is up to date when neither holds.
 * Empty until the summary exists: nothing is known, so nothing is claimed. */
export function clientStatuses(
  summary: FirmClientSummary | null,
): FirmClientStatus[] {
  if (!summary) return [];
  const statuses: FirmClientStatus[] = [];
  if (summary.needs_you > 0 || summary.bank_lines_to_review > 0)
    statuses.push("NEEDS_YOU");
  if (
    summary.receivables_overdue_count > 0 ||
    summary.payables_overdue_count > 0
  )
    statuses.push("OVERDUE");
  return statuses.length > 0 ? statuses : ["UP_TO_DATE"];
}
