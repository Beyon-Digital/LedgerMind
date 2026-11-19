//! The person's own Copilot notes: list them and forget one.
//!
//! Forgetting stops Copilot using a note and records a redaction. It is
//! suppression, not erasure: the stored record stays in the audit trail.

import {
  ApiError,
  commandIdempotencyKey,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
} from "@finops/api-client";

export type NoteOrigin = "person" | "model" | "unknown";

export interface MemoryNote {
  evidence_id: string;
  summary: string;
  origin: NoteOrigin;
  saved_at: string;
  row_version: number;
}

function origin(value: unknown): NoteOrigin {
  return value === "person" || value === "model" ? value : "unknown";
}

export async function listMemoryNotes(options: CallOptions = {}): Promise<MemoryNote[]> {
  const page = unwrapV2Read<{ items?: Array<Record<string, unknown>> }>(
    await requestJson<unknown>("/api/v2/finance/reads/copilot/list_my_memory_notes", {}, options),
  );
  return (page.items ?? []).map((row) => ({
    evidence_id: String(row.evidence_id ?? ""),
    summary: String(row.summary ?? ""),
    origin: origin(row.origin),
    saved_at: String(row.saved_at ?? ""),
    row_version: Number(row.row_version ?? 0),
  }));
}

/** Why a forget did not happen, in plain words. */
export type ForgetFailure = "changed" | "failed";

export class ForgetError extends Error {
  constructor(readonly kind: ForgetFailure) {
    super(kind);
    this.name = "ForgetError";
  }
}

function isConflict(code: string | undefined | null, status?: number): boolean {
  return status === 409 || /conflict|version|stale/i.test(code ?? "");
}

/** `agent.memory.forget`. The key is derived from the payload, so a retry of
 * the same attempt replays instead of forgetting twice. */
export async function forgetMemoryNote(
  note: Pick<MemoryNote, "evidence_id" | "row_version">,
  options: CallOptions = {},
): Promise<void> {
  const payload = { evidence_id: note.evidence_id, expected_version: note.row_version };
  const key = commandIdempotencyKey("agent.memory.forget", payload);
  try {
    const result = await financeV2Api.commandWithRecovery(
      "agent.memory.forget",
      payload,
      key,
      options,
    );
    const receipt = result?.receipt;
    if (receipt?.state === "SUCCEEDED") return;
    throw new ForgetError(
      isConflict(receipt?.error_code ?? receipt?.error_reason) ? "changed" : "failed",
    );
  } catch (e) {
    if (e instanceof ForgetError) throw e;
    if (e instanceof ApiError) {
      throw new ForgetError(isConflict(e.code, e.status) ? "changed" : "failed");
    }
    throw new ForgetError("failed");
  }
}
