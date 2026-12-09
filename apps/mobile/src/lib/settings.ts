//! Data behind Settings, "+ New", joining from an invite and the recovery
//! screens. It mirrors the web modules that own the same calls: team access
//! (`features/suite/api`, `settings/team-roles`), `lib/inbound-email`,
//! `lib/copilot-memory`, denied operations (`lib/preferences`) and the receipt
//! read of `common/RecoveryPages`.

import Constants from "expo-constants";
import { useQuery } from "@tanstack/react-query";
import {
  ApiError,
  commandIdempotencyKey,
  financeV2,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type JsonRecord,
  type JsonValue,
} from "@finops/api-client";

import { uuid } from "./attempt-key";
import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

export const settingsKeys = {
  members: (t: string) =>
    [...workspaceKeys.tenant(t), "team", "members"] as const,
  inviteLinks: (t: string) =>
    [...workspaceKeys.tenant(t), "team", "invite-links"] as const,
  inboundEmail: (t: string) =>
    [...workspaceKeys.tenant(t), "inbound-email"] as const,
  memoryNotes: (t: string) =>
    [...workspaceKeys.tenant(t), "copilot", "memory-notes"] as const,
  deniedOperations: (t: string) =>
    [...workspaceKeys.tenant(t), "denied-operations"] as const,
};

export const isForbidden = (error: unknown): boolean =>
  error instanceof ApiError && error.status === 403;

// ---------------------------------------------------------------------------
// what the role may do
// ---------------------------------------------------------------------------

/** The operations the report says this person may not run. An unreadable report
 * denies nothing: the server still decides. */
export async function getDeniedOperations(
  options: CallOptions = {},
): Promise<Set<string>> {
  const body = unwrapV2Read<JsonValue>(
    (await financeV2Api.capabilities(options)) as JsonValue,
  );
  const denied = new Set<string>();
  const rows = (body as JsonRecord | null)?.["operations"];
  if (!Array.isArray(rows)) return denied;
  for (const row of rows) {
    const entry = row as JsonRecord | null;
    if (
      entry?.["available"] === false &&
      typeof entry["operation"] === "string"
    )
      denied.add(entry["operation"]);
  }
  return denied;
}

export function useDeniedOperations() {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: settingsKeys.deniedOperations(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getDeniedOperations({ signal }),
  });
}

// ---------------------------------------------------------------------------
// team
// ---------------------------------------------------------------------------

export interface Member {
  membership_id: string;
  user_id: string;
  role: string;
  version: number;
  label: string | null;
  is_you: boolean;
}

export interface InviteLink {
  id: string;
  role: string;
  note: string | null;
  status: "PENDING" | "ACCEPTED" | "REVOKED" | "EXPIRED";
  created_at: string;
  expires_at: string;
  accepted_at: string | null;
}

const IDENTITY = "/api/v2/finance/identity";

function post(path: string, body: unknown, options: CallOptions = {}) {
  return requestJson<unknown>(
    path,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    },
    options,
  );
}

export async function listMembers(options: CallOptions = {}) {
  const data = unwrapV2Read<{ items?: Member[] }>(
    await requestJson<unknown>(`${IDENTITY}/members`, {}, options),
  );
  return data.items ?? [];
}

export async function listInviteLinks(options: CallOptions = {}) {
  const data = unwrapV2Read<{
    items?: InviteLink[];
    invitable_roles?: string[];
  }>(await requestJson<unknown>(`${IDENTITY}/invite-links`, {}, options));
  return {
    items: data.items ?? [],
    invitable_roles: data.invitable_roles ?? [],
  };
}

/** Returns the one-time token. It is shown once and never cached. */
export async function createInviteLink(input: {
  role: string;
  note?: string;
  ttl_hours: number;
}): Promise<{ token: string }> {
  return unwrapV2Read(await post(`${IDENTITY}/invite-links`, input));
}

export async function revokeInviteLink(id: string): Promise<void> {
  await post(`${IDENTITY}/invite-links/${encodeURIComponent(id)}/revoke`, {});
}

export async function changeMemberRole(
  membershipId: string,
  input: { expected_version: number; role: string },
): Promise<void> {
  await post(
    `${IDENTITY}/members/${encodeURIComponent(membershipId)}/role`,
    input,
  );
}

export async function endMember(
  membershipId: string,
  expectedVersion: number,
): Promise<void> {
  await post(`${IDENTITY}/members/${encodeURIComponent(membershipId)}/end`, {
    expected_version: expectedVersion,
  });
}

export const ROLE_OPTIONS: ReadonlyArray<{ value: string; label: string }> = [
  { value: "COMPANY_OWNER", label: "Owner" },
  { value: "FINANCE_MANAGER", label: "Finance manager" },
  { value: "DATA_ENTRY", label: "Data entry" },
  { value: "EXTERNAL_AUDITOR", label: "Auditor" },
  { value: "CA_PARTNER", label: "Accountant (CA)" },
];

export function roleLabel(role: string | null | undefined): string {
  if (!role) return "Member";
  const known = ROLE_OPTIONS.find((option) => option.value === role);
  if (known) return known.label;
  const words = role.toLowerCase().replace(/_/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : "Member";
}

/** The roles a person may be given: what the server lists, in a stable order,
 * plus the one they already hold. */
export function roleChoices(invitable: readonly string[], keep?: string) {
  const allowed = invitable.length
    ? invitable
    : ROLE_OPTIONS.map((option) => option.value);
  const values = new Set<string>(allowed);
  if (keep) values.add(keep);
  const known = ROLE_OPTIONS.map((option) => option.value);
  return [
    ...known.filter((value) => values.has(value)),
    ...[...values].filter((value) => !known.includes(value)),
  ].map((value) => ({ value, label: roleLabel(value) }));
}

/** What to tell a person when a team call fails. Never a code or a stack. */
export function teamErrorMessage(error: unknown): string {
  const generic = "Something went wrong. Try again.";
  if (!(error instanceof ApiError)) return generic;
  const reason = error.message
    .replace(/^\[[A-Z_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)\s*$/, "")
    .trim();
  if (/at least one owner/i.test(reason))
    return "A workspace must keep at least one owner. Make someone else an owner first.";
  if (error.status === 409)
    return "This person's access changed. Reload and try again.";
  if (error.status === 403) return "Only a workspace owner can do that.";
  if (error.status === 400 && reason)
    return (
      reason.charAt(0).toUpperCase() +
      reason.slice(1) +
      (/[.!?]$/.test(reason) ? "" : ".")
    );
  return generic;
}

// ---------------------------------------------------------------------------
// joining from an invite
// ---------------------------------------------------------------------------

/** The existing accept route. The caller is already signed in. */
export async function acceptInvitation(
  token: string,
): Promise<{ id: string; name: string }> {
  return requestJson(`/auth/invitations/${encodeURIComponent(token)}/accept`, {
    method: "POST",
  });
}

/** The link an owner shares: the web app's join page where the build names it
 * (`EXPO_PUBLIC_WEB_URL` or `extra.webUrl`), else a link that opens this app. */
export function joinLink(token: string): string {
  const extra = Constants.expoConfig?.extra as { webUrl?: string } | undefined;
  const web = (process.env.EXPO_PUBLIC_WEB_URL || extra?.webUrl || "").replace(
    /\/$/,
    "",
  );
  const query = `token=${encodeURIComponent(token)}`;
  return web ? `${web}/app/join?${query}` : `ledgermind://join?${query}`;
}

/** The token in a pasted invite link, or the pasted code itself. */
export function inviteToken(text: string): string | null {
  const value = text.trim();
  const inLink = /[?&]token=([^&#\s]+)/.exec(value)?.[1];
  if (inLink) {
    try {
      return decodeURIComponent(inLink);
    } catch {
      return null;
    }
  }
  return /^[^\s/?&=:]+$/.test(value) ? value : null;
}

let pendingInvite: string | null = null;

/** An invite link opened while signed out waits, in memory only, for sign-in. */
export function rememberInvite(token: string): void {
  pendingInvite = token;
}

export function takeInvite(): string | null {
  const token = pendingInvite;
  pendingInvite = null;
  return token;
}

// ---------------------------------------------------------------------------
// email-in
// ---------------------------------------------------------------------------

export interface InboundSender {
  sender_id: string;
  address: string;
}

export interface InboundEmailSettings {
  /** False when this server has no email-in mailbox configured. */
  enabled: boolean;
  route: { route_id: string; address: string | null } | null;
  senders: InboundSender[];
}

export async function getInboundEmail(
  options: CallOptions = {},
): Promise<InboundEmailSettings> {
  const data = unwrapV2Read<Partial<InboundEmailSettings>>(
    await financeV2.reads.readEvidenceInboundEmail({}, options),
  );
  return {
    enabled: data.enabled === true,
    route: data.route ?? null,
    senders: Array.isArray(data.senders) ? data.senders : [],
  };
}

export function useInboundEmail() {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: settingsKeys.inboundEmail(tenant),
    staleTime: stale.feed,
    retry: false,
    queryFn: ({ signal }) => getInboundEmail({ signal }),
  });
}

/** Why a change did not happen, in a form the screen can word. */
export type InboundFailure = "forbidden" | "invalid" | "gone" | "failed";

export class InboundEmailError extends Error {
  constructor(readonly kind: InboundFailure) {
    super(kind);
    this.name = "InboundEmailError";
  }
}

function classifyInbound(
  code?: string | null,
  reason?: string | null,
): InboundFailure {
  if (reason?.includes("address_invalid")) return "invalid";
  if (code === "FORBIDDEN") return "forbidden";
  if (code === "RESOURCE_NOT_FOUND") return "gone";
  return "failed";
}

/** A fresh id for one press; a retry of that press replays it. */
export const newAttempt = uuid;

async function inbound(
  operation: string,
  payload: JsonRecord,
  attempt: string,
): Promise<void> {
  const key = commandIdempotencyKey(operation, { ...payload, attempt });
  let receipt;
  try {
    receipt = (
      await financeV2Api.commandWithRecovery(operation, payload, key, {})
    ).receipt;
  } catch (e) {
    if (!(e instanceof ApiError)) throw new InboundEmailError("failed");
    throw new InboundEmailError(
      e.status === 403 && !e.message.includes("address_invalid")
        ? "forbidden"
        : classifyInbound(e.code, e.message),
    );
  }
  if (receipt?.state !== "SUCCEEDED")
    throw new InboundEmailError(
      classifyInbound(receipt?.error_code, receipt?.error_reason),
    );
}

export const addInboundSender = (address: string, attempt: string) =>
  inbound("evidence.inbound.sender.add", { address }, attempt);

export const removeInboundSender = (address: string, attempt: string) =>
  inbound("evidence.inbound.sender.remove", { address }, attempt);

export const replaceInboundAddress = (attempt: string) =>
  inbound("evidence.inbound.route.rotate", {}, attempt);

/** A quick shape check before sending; the server decides. */
export function looksLikeAddress(raw: string): boolean {
  return /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(raw.trim());
}

// ---------------------------------------------------------------------------
// Copilot's private notes
// ---------------------------------------------------------------------------

export interface MemoryNote {
  evidence_id: string;
  summary: string;
  origin: "person" | "model" | "unknown";
  saved_at: string;
  row_version: number;
}

export async function listMemoryNotes(
  options: CallOptions = {},
): Promise<MemoryNote[]> {
  const page = unwrapV2Read<{ items?: Array<Record<string, unknown>> }>(
    await requestJson<unknown>(
      "/api/v2/finance/reads/copilot/list_my_memory_notes",
      {},
      options,
    ),
  );
  return (page.items ?? []).map((row) => ({
    evidence_id: String(row.evidence_id ?? ""),
    summary: String(row.summary ?? ""),
    origin:
      row.origin === "person" || row.origin === "model"
        ? row.origin
        : "unknown",
    saved_at: String(row.saved_at ?? ""),
    row_version: Number(row.row_version ?? 0),
  }));
}

/** `changed`: someone else got there first, so nothing was forgotten. */
export class ForgetError extends Error {
  constructor(readonly kind: "changed" | "failed") {
    super(kind);
    this.name = "ForgetError";
  }
}

const isConflict = (code?: string | null, status?: number): boolean =>
  status === 409 || /conflict|version|stale/i.test(code ?? "");

/** `agent.memory.forget`. The key is derived from the payload, so a retry of
 * the same attempt replays instead of forgetting twice. */
export async function forgetMemoryNote(
  note: Pick<MemoryNote, "evidence_id" | "row_version">,
): Promise<void> {
  const payload = {
    evidence_id: note.evidence_id,
    expected_version: note.row_version,
  };
  const key = commandIdempotencyKey("agent.memory.forget", payload);
  let receipt;
  try {
    receipt = (
      await financeV2Api.commandWithRecovery(
        "agent.memory.forget",
        payload,
        key,
        {},
      )
    ).receipt;
  } catch (e) {
    throw new ForgetError(
      e instanceof ApiError && isConflict(e.code, e.status)
        ? "changed"
        : "failed",
    );
  }
  if (receipt?.state !== "SUCCEEDED")
    throw new ForgetError(
      isConflict(receipt?.error_code ?? receipt?.error_reason)
        ? "changed"
        : "failed",
    );
}

// ---------------------------------------------------------------------------
// recovery
// ---------------------------------------------------------------------------

export interface ReceiptRecord {
  state?: string;
  error_code?: string | null;
  error_reason?: string | null;
}

export async function readReceipt(
  operation: string,
  idempotencyKey: string,
  options: CallOptions = {},
): Promise<ReceiptRecord | null> {
  const raw = unwrapV2Read<unknown>(
    await financeV2.reads.readCommandsReadReceipt(
      { operation, idempotency_key: idempotencyKey },
      options,
    ),
  );
  return raw && typeof raw === "object" ? (raw as ReceiptRecord) : null;
}

/** A path inside the app, or Home: a link must never send Back elsewhere. */
export function backRoute(back: string | undefined): string {
  return back && back.startsWith("/") && !back.startsWith("//")
    ? back
    : "/home";
}

/** The recovery screen that owns a command error, or null when the caller keeps
 * it. Neither screen ever sends the command again. */
export function recoveryRoute(
  error: unknown,
  opts: { operation?: string; idempotencyKey?: string; back?: string } = {},
): string | null {
  if (!(error instanceof ApiError)) return null;
  const back = encodeURIComponent(backRoute(opts.back));
  if (error.code === "PERIOD_CLOSED")
    return `/recovery/period-blocked?back=${back}&reason=${encodeURIComponent(error.message)}`;
  if (error.code === "OUTCOME_UNKNOWN" && opts.operation && opts.idempotencyKey)
    return `/recovery/unknown?op=${encodeURIComponent(opts.operation)}&key=${encodeURIComponent(opts.idempotencyKey)}&back=${back}`;
  return null;
}
