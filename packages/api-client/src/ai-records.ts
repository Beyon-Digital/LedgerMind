//! The workspace's record of every call to an AI model
//! (`docs/finance-os/operations/ai-records.md`): what was asked, what came back,
//! who asked and when. The owner and external auditors see everybody's; anybody
//! else sees their own. Opening somebody else's record, and every export, is
//! written to the workspace's own event log by the server.

import { rawRequest, requestJson } from "./http";
import type { CallOptions } from "./http";
import type { JsonValue, UuidString } from "./finance-v2.generated";

export const AI_RECORD_PURPOSES = [
  "chat",
  "trigger",
  "suggest",
  "reconcile",
  "copilot_chat",
  "document",
  "eval",
] as const;
export type AiRecordPurpose = (typeof AI_RECORD_PURPOSES)[number];

/** `asked` that stays so is a call that never finished. */
export type AiRecordStatus = "asked" | "answered" | "failed" | "blocked";

export interface AiRecord {
  id: UuidString;
  at: string;
  user_id: UuidString | null;
  purpose: AiRecordPurpose;
  run_id: UuidString | null;
  conversation_id: UuidString | null;
  model: string;
  status: AiRecordStatus;
  request_bytes: number;
  answer_bytes: number | null;
  prompt_tokens: number;
  completion_tokens: number;
  finished_at: string | null;
}

/** A record with its text. Files are recorded by type, size and digest only. */
export interface AiRecordText extends AiRecord {
  request: JsonValue;
  answer: JsonValue;
}

export interface AiRecordPage {
  items: AiRecord[];
  next_cursor: string | null;
  /** The caller may see everybody's records. */
  everyone: boolean;
}

export interface AiRecordFilters {
  /** RFC 3339 moments. */
  from?: string;
  to?: string;
  user_id?: UuidString;
  purpose?: AiRecordPurpose;
}

export interface AiRecordRetention {
  /** What applies now. */
  days: number;
  /** The workspace's own choice; `null` follows the platform. */
  own_days: number | null;
  platform_days: number;
  min_days: number;
}

export type AiRecordAction =
  | "viewed"
  | "exported"
  | "reported"
  | "retention_changed"
  | "purged"
  | "operator_opened";

/** Somebody opened, exported or changed the records themselves. */
export interface AiRecordEvent {
  id: UuidString;
  at: string;
  actor_kind: "person" | "operator" | "system";
  actor_id: UuidString | null;
  action: AiRecordAction;
  record_id: UuidString | null;
  detail: JsonValue;
}

export interface AiRecordEventPage {
  items: AiRecordEvent[];
  next_cursor: string | null;
}

export interface AiRecordExportPart {
  /** One JSON object a line. */
  text: string;
  next_cursor: string | null;
}

const ROOT = "/api/v2/ai-activity";

function query(params: object): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params))
    if (value !== undefined && value !== "") search.set(key, String(value));
  const text = search.toString();
  return text ? `?${text}` : "";
}

const one = (id: UuidString) => `${ROOT}/${encodeURIComponent(id)}`;

export const aiRecords = {
  list: (
    params: AiRecordFilters & { limit?: number; cursor?: string } = {},
    options: CallOptions = {},
  ): Promise<AiRecordPage> =>
    requestJson(`${ROOT}${query(params)}`, {}, options),

  get: (id: UuidString, options: CallOptions = {}): Promise<AiRecordText> =>
    requestJson(one(id), {}, options),

  /** Up to 500 records with their text. Ask again with `next_cursor` for more;
   * each part is logged. */
  exportPart: async (
    params: Omit<AiRecordFilters, "purpose"> & { cursor?: string } = {},
    options: CallOptions = {},
  ): Promise<AiRecordExportPart> => {
    const response = await rawRequest(
      `${ROOT}/export${query(params)}`,
      {},
      options,
    );
    return {
      text: await response.text(),
      next_cursor: response.headers.get("x-next-cursor"),
    };
  },

  /** Who opened, exported or reported records, newest first. The owner and
   * external auditors only. */
  events: (
    params: { limit?: number; cursor?: string } = {},
    options: CallOptions = {},
  ): Promise<AiRecordEventPage> =>
    requestJson(`${ROOT}/events${query(params)}`, {}, options),

  retention: (options: CallOptions = {}): Promise<AiRecordRetention> =>
    requestJson(`${ROOT}/retention`, {}, options),

  /** Owner only. `null` follows the platform's period. */
  setRetention: (
    days: number | null,
    options: CallOptions = {},
  ): Promise<AiRecordRetention> =>
    requestJson(
      `${ROOT}/retention`,
      { method: "PUT", body: JSON.stringify({ days }) },
      options,
    ),

  /** Tell the platform's operators about an answer. */
  report: (
    id: UuidString,
    reason: string,
    options: CallOptions = {},
  ): Promise<{ report_id: UuidString }> =>
    requestJson(
      `${one(id)}/report`,
      { method: "POST", body: JSON.stringify({ reason }) },
      options,
    ),
};
