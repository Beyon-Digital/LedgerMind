//! Email-in settings: the workspace's address and the senders whose bills it
//! accepts. Only a person who manages documents can read or change them; the
//! AI never can (the server refuses these commands on every AI surface).
//!
//! Every change is one command. Adding or removing a sender and replacing the
//! address are deliberate, repeatable actions, so each click carries a fresh
//! attempt id in its idempotency key: a retry of the same click (after a
//! timeout) replays it, while adding a sender again after removing it is a new
//! change and not a replay of the first add.

import {
  ApiError,
  commandIdempotencyKey,
  financeV2,
  financeV2Api,
  unwrapV2Read,
  type CallOptions,
  type JsonRecord,
} from "@finops/api-client";

export interface InboundSender {
  sender_id: string;
  address: string;
  added_by: string;
  added_at: string;
}

export interface InboundEmailSettings {
  /** False when this server has no email-in mailbox configured. */
  enabled: boolean;
  route: { route_id: string; created_at: string; address: string | null } | null;
  senders: InboundSender[];
}

export async function getInboundEmail(options: CallOptions = {}): Promise<InboundEmailSettings> {
  const data = unwrapV2Read<Partial<InboundEmailSettings>>(
    await financeV2.reads.readEvidenceInboundEmail({}, options),
  );
  return {
    enabled: data.enabled === true,
    route: data.route ?? null,
    senders: Array.isArray(data.senders) ? data.senders : [],
  };
}

/** Why a change did not happen, in a form the screen can word. */
export type InboundFailure = "forbidden" | "invalid" | "gone" | "failed";

export class InboundEmailError extends Error {
  constructor(readonly kind: InboundFailure) {
    super(kind);
    this.name = "InboundEmailError";
  }
}

export function classifyInbound(code?: string | null, reason?: string | null): InboundFailure {
  if (reason?.includes("address_invalid")) return "invalid";
  if (code === "FORBIDDEN") return "forbidden";
  if (code === "RESOURCE_NOT_FOUND") return "gone";
  return "failed";
}

/** A fresh id for one click. */
export function newAttempt(): string {
  return globalThis.crypto.randomUUID();
}

async function run(
  operation: string,
  payload: JsonRecord,
  attempt: string,
  options: CallOptions,
): Promise<void> {
  const key = commandIdempotencyKey(operation, { ...payload, attempt });
  let receipt;
  try {
    receipt = (await financeV2Api.commandWithRecovery(operation, payload, key, options)).receipt;
  } catch (e) {
    if (e instanceof ApiError) {
      throw new InboundEmailError(
        e.status === 403 && !e.message.includes("address_invalid")
          ? "forbidden"
          : classifyInbound(e.code, e.message),
      );
    }
    throw new InboundEmailError("failed");
  }
  if (receipt?.state !== "SUCCEEDED") {
    throw new InboundEmailError(classifyInbound(receipt?.error_code, receipt?.error_reason));
  }
}

export const addInboundSender = (address: string, attempt: string, options: CallOptions = {}) =>
  run("evidence.inbound.sender.add", { address }, attempt, options);

export const removeInboundSender = (address: string, attempt: string, options: CallOptions = {}) =>
  run("evidence.inbound.sender.remove", { address }, attempt, options);

export const replaceInboundAddress = (attempt: string, options: CallOptions = {}) =>
  run("evidence.inbound.route.rotate", {}, attempt, options);

/** A quick shape check before sending; the server decides. */
export function looksLikeAddress(raw: string): boolean {
  return /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(raw.trim());
}
