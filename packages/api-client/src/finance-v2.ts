//! Hand-written layer of the typed finance-v2 client (HC04): meta surface
//! (capabilities, command-outcome recovery, identity provisioning), the
//! canonical core read models, and the disconnect-safe command helper.
//!
//! `financeV2.commandWithRecovery` encodes the cutover rule "the UI must not
//! generate a new idempotency key just because the first response timed out":
//! on a transport failure it first re-posts with the SAME key (the kernel
//! replays the recorded receipt when the command actually committed) and, if
//! the transport still fails, resolves the recorded outcome through
//! `GET /outcomes/{operation}/{key}` — never by minting a fresh key.

import { ApiError } from "./errors";
import { requestJson } from "./http";
import type { CallOptions } from "./http";
import { financeV2 } from "./finance-v2.generated";
import type {
  AgentActivityAcknowledgeInput,
  AgentActivityUndoInput,
  AiActivityPage,
  AiActivityParams,
  DoneForYouPage,
} from "./activity";
import type { ApplyPresetInput, Autonomy, ComingUpPage } from "./autonomy";
import type { InboxState, MarkSeenInput } from "./inbox";
import type { AgentSuggestionRejectInput, NeedsYouPage } from "./needs-you";
import type {
  ExecutionResult,
  JsonRecord,
  JsonValue,
  MoneyString,
  OutcomeLookup,
  Paged,
  UuidString,
} from "./finance-v2.generated";

export { financeV2 };
export * from "./finance-v2.generated";

export interface ProvisioningOperation {
  id: UuidString;
  operation: string;
  state: string;
  completed_steps: string[];
  result_organization_id: UuidString | null;
  result_entity_id: UuidString | null;
  result_tenant_id: UuidString | null;
  failure_code: string | null;
  failure_detail: string | null;
  created_at: string;
  completed_at: string | null;
}

export interface ProvisionCompanyInput {
  organization:
    | { kind: "new"; name: string }
    | { kind: "existing"; organization_id: UuidString };
  entity_display_name: string;
  preferences: {
    base_currency: string;
    country: string;
    fiscal_year_start_month: number;
    business_type: string;
  };
  accounting_timezone: string;
  country_pack_version?: string | null;
}

export interface IdentityEntity {
  entity_id: UuidString;
  organization_id: UuidString;
  tenant_id: UuidString;
  display_name: string;
  status: string;
  provisioning_operation_id: UuidString | null;
  config_version: number;
  version: number;
}

export interface BookRead {
  id: UuidString;
  entity_id: UuidString;
  code: string;
  name: string;
  kind: string;
  lifecycle: string;
  version: number;
  created_at: string;
}

export interface FiscalYearRead {
  id: UuidString;
  book_id: UuidString;
  code: string;
  start_date: string;
  end_date: string;
  version: number;
  created_at: string;
}

export interface FiscalPeriodRead {
  id: UuidString;
  fiscal_year_id: UuidString;
  year_code: string;
  book_id: UuidString;
  seq: number;
  name: string;
  start_date: string;
  end_date: string;
  state: string;
  version: number;
  created_at: string;
}

export interface AccountRead {
  id: UuidString;
  account_number: string;
  account_name: string;
  account_type: string;
  /** Committed canonical balance — NUMERIC(28,4) rendered as a string. */
  balance: string;
  is_active: boolean;
}

export interface JournalRead {
  id: UuidString;
  book_id: UuidString;
  entity_id: UuidString;
  fiscal_period_id: UuidString;
  head_seq: number;
  accounting_date: string;
  description: string;
  created_at: string;
}

export interface WatermarkRead {
  book_id: UuidString;
  head: number;
  last_journal_id: UuidString | null;
}

interface Watermarked<T> extends Paged<T> {
  watermark?: { head: number; last_journal_id: UuidString | null } | null;
}

function q(params: Record<string, string | number | undefined>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined) p.set(k, String(v));
  }
  const s = p.toString();
  return s ? `?${s}` : "";
}

/** `/reads/*` responses are enveloped `{ok:true,data:…}` by `wrap_read`
 * (wire.rs) — commands/outcomes/meta are NOT. Unwrap the data field;
 * tolerant of bare payloads so a future unwrapped read cannot break the
 * client. */
export function unwrapV2Read<T>(v: unknown): T {
  if (
    v !== null &&
    typeof v === "object" &&
    (v as { ok?: unknown }).ok === true
  ) {
    return (v as { data: T }).data;
  }
  return v as T;
}

/** Meta + identity + canonical core reads. Command/read domain dispatch lives
 * on `financeV2.commands` / `financeV2.reads` (generated). */
/** journal.post — the only claim-minting op: the server mints the claim for
 * the posting payload (LM-PAR-02); the client supplies idempotency_key. */
export interface JournalPostLine {
  account_number: string;
  debit: MoneyString;
  credit: MoneyString;
  currency?: string | null;
  dimension_set_id?: UuidString | null;
  tax?: JsonValue | null;
}
export interface JournalPostInput {
  idempotency_key?: string;
  book_id?: UuidString | null;
  accounting_date: string;
  description: string;
  lines: JournalPostLine[];
  source_refs?: { kind: string; id: string; version?: string | null }[];
  correlation_id?: string | null;
  causation_id?: string | null;
}

/** journal.reverse — the exact mirror of one posted journal, reversed at most
 * once (requirement 1.4). A journal carrying tax is refused ("undo it with
 * Correct"). `accounting_date` must fall in an open period; left out, the server
 * uses the original's date when its period is open, else today. The server
 * mints the claim; the client supplies the idempotency key, and a retry after a
 * refused date uses a new one. */
export interface JournalReverseInput {
  journal_id: UuidString;
  accounting_date?: string | null;
  description?: string | null;
}

export const financeV2Api = {
  /** POST /commands/journal.post — claim-minted server-side. */
  journalPost: (
    input: JournalPostInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      "/api/v2/finance/commands/journal.post",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),

  /** POST /commands/journal.reverse — claim-minted server-side (`journal:adjust`). */
  journalReverse: (
    input: JournalReverseInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      "/api/v2/finance/commands/journal.reverse",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),

  /** POST /commands/agent.activity.undo — person-only: undoes one thing
   * Copilot did on its own by running the write's compensator as the caller. */
  agentActivityUndo: (
    input: AgentActivityUndoInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      "/api/v2/finance/commands/agent.activity.undo",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),

  /** POST /commands/agent.activity.acknowledge — person-only: "Looks right". */
  agentActivityAcknowledge: (
    input: AgentActivityAcknowledgeInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      "/api/v2/finance/commands/agent.activity.acknowledge",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),

  /** POST /commands/agent.suggestion.reject — person-only: passes on a pending
   * AI suggestion, once. A suggestion already rejected answers success with
   * `already: true`; one already accepted is refused `suggestion_not_pending`. */
  agentSuggestionReject: (
    input: AgentSuggestionRejectInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      "/api/v2/finance/commands/agent.suggestion.reject",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),

  /** POST /commands/workflow.inbox.mark_seen — person-only: moves the caller's
   * notification cursor to the newest listed item's time. The server clamps it
   * to its own time and never moves it back; it resolves and hides no item. */
  workflowInboxMarkSeen: (
    input: MarkSeenInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      "/api/v2/finance/commands/workflow.inbox.mark_seen",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),

  /** POST /commands/workflow.policy.apply_preset — person-only, needs
   * `policy:manage`: activates "Review everything" or "Routine on its own" (with
   * a cap as text in the base currency) as the workspace's default policy. The
   * revision the person was looking at is required; a stale or missing one is a
   * 409 and nothing changes. */
  workflowPolicyApplyPreset: (
    input: ApplyPresetInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      "/api/v2/finance/commands/workflow.policy.apply_preset",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),

  // ---- meta ----
  capabilities: (options: CallOptions = {}) =>
    requestJson<JsonValue>("/api/v2/finance/capabilities", {}, options),

  /** Command-result recovery for disconnects: resolves the recorded receipt +
   * effects for (operation, idempotency_key). `found:false` means the kernel
   * never recorded a committed outcome for that key. */
  outcome: (
    operation: string,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<OutcomeLookup>(
      `/api/v2/finance/outcomes/${encodeURIComponent(operation)}/${encodeURIComponent(idempotencyKey)}`,
      {},
      options,
    ),
  outcomeByCommandId: (commandId: string, options: CallOptions = {}) =>
    requestJson<OutcomeLookup>(
      `/api/v2/finance/outcomes/by-id/${encodeURIComponent(commandId)}`,
      {},
      options,
    ),

  // ---- identity / provisioning (catalog-level) ----
  createOrganization: (
    name: string,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ProvisioningOperation>(
      "/api/v2/finance/identity/organizations",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: { name },
        }),
      },
      options,
    ),
  provisionCompany: (
    input: ProvisionCompanyInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ProvisioningOperation>(
      "/api/v2/finance/identity/provision-company",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          payload: input,
        }),
      },
      options,
    ),
  provisioningOperation: (operationId: string, options: CallOptions = {}) =>
    requestJson<ProvisioningOperation>(
      `/api/v2/finance/identity/provisioning/${encodeURIComponent(operationId)}`,
      {},
      options,
    ),
  resumeProvisioning: (operationId: string, options: CallOptions = {}) =>
    requestJson<ProvisioningOperation>(
      `/api/v2/finance/identity/provisioning/${encodeURIComponent(operationId)}/resume`,
      { method: "POST", body: "{}" },
      options,
    ),
  entities: (options: CallOptions = {}) =>
    requestJson<{ items: IdentityEntity[] }>(
      "/api/v2/finance/identity/entities",
      {},
      options,
    ),
  entity: (options: CallOptions = {}) =>
    requestJson<IdentityEntity>("/api/v2/finance/identity/entity", {}, options),

  // ---- canonical core read models (committed state + watermark) ----
  // Every /reads/* handler responds via `wrap_read` → `{ok:true,data:…}`.
  reads: {
    /** Everything waiting for the caller: approvals they may decide, work they
     * can act on, their own chat and automatic-run proposals and pending AI
     * suggestions, newest first. */
    needsYou: async (
      params: { limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<NeedsYouPage>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/workflow/needs_you${q(params)}`,
          {},
          options,
        ),
      ),
    /** How many Needs-you items arrived since the caller last looked, and the
     * newest ten. Polled on focus and at most once a minute. */
    inboxState: async (options: CallOptions = {}) =>
      unwrapV2Read<InboxState>(
        await requestJson<JsonValue>(
          "/api/v2/finance/reads/workflow/inbox_state",
          {},
          options,
        ),
      ),
    /** Which preset is active and what it lets the AI do on its own, in words:
     * what always needs a person, what the AI can never do, who set it and
     * whether the caller may change it. */
    autonomy: async (options: CallOptions = {}) =>
      unwrapV2Read<Autonomy>(
        await requestJson<JsonValue>(
          "/api/v2/finance/reads/workflow/autonomy",
          {},
          options,
        ),
      ),
    /** Dated things ahead (default 14 days, at most 90) and anything overdue:
     * invoices and bills falling due, approvals and proposals about to lapse,
     * the end of the open period, and documents the books expect. */
    comingUp: async (
      params: { days?: number } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<ComingUpPage>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/reporting/coming_up${q(params)}`,
          {},
          options,
        ),
      ),
    /** The last 30 days of AI writes the workspace policy let through on
     * their own, newest first, for what the caller may see. */
    doneForYou: async (
      params: { limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<DoneForYouPage>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/copilot/done_for_you${q(params)}`,
          {},
          options,
        ),
      ),
    /** What the AI tried to change in this workspace, newest first, for what
     * the caller may see: governed writes, refused or stopped attempts and
     * ungated tool calls. Filter by outcome, channel and day range; follow
     * `next_cursor` until it is `null`. */
    aiActivity: async (
      params: AiActivityParams = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<AiActivityPage>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/copilot/ai_activity${q(params)}`,
          {},
          options,
        ),
      ),
    books: async (options: CallOptions = {}) =>
      unwrapV2Read<{ items: BookRead[] }>(
        await requestJson<JsonValue>(
          "/api/v2/finance/reads/core/books",
          {},
          options,
        ),
      ),
    book: async (bookId: string, options: CallOptions = {}) =>
      unwrapV2Read<BookRead>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/core/book${q({ book_id: bookId })}`,
          {},
          options,
        ),
      ),
    fiscalYears: async (
      bookId: string | undefined,
      options: CallOptions = {},
    ) =>
      unwrapV2Read<{ items: FiscalYearRead[] }>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/core/fiscal_years${q({ book_id: bookId })}`,
          {},
          options,
        ),
      ),
    fiscalPeriods: async (
      bookId: string | undefined,
      options: CallOptions = {},
    ) =>
      unwrapV2Read<{ items: FiscalPeriodRead[] }>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/core/fiscal_periods${q({ book_id: bookId })}`,
          {},
          options,
        ),
      ),
    accounts: async (
      params: { book_id?: string; limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<Watermarked<AccountRead>>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/core/accounts${q(params)}`,
          {},
          options,
        ),
      ),
    account: async (
      accountId: string,
      params: { book_id?: string } = {},
      options: CallOptions = {},
    ) =>
      // Server contract is `?id=` (r_account → q_uuid_req("id")).
      unwrapV2Read<AccountRead>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/core/account${q({ ...params, id: accountId })}`,
          {},
          options,
        ),
      ),
    journals: async (
      params: { book_id?: string; limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<Watermarked<JournalRead>>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/core/journals${q(params)}`,
          {},
          options,
        ),
      ),
    bookHead: async (bookId: string | undefined, options: CallOptions = {}) =>
      unwrapV2Read<WatermarkRead>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/core/book_head${q({ book_id: bookId })}`,
          {},
          options,
        ),
      ),

    // ---- expert-surface discovery reads (picker feeds; `{items, next_cursor}` pages) ----
    listConsolidationGroups: async (
      params: { status?: string; limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<Paged<JsonRecord>>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/consolidation/list_groups${q(params)}`,
          {},
          options,
        ),
      ),
    listRequisitions: async (
      params: { lifecycle?: string; limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<Paged<JsonRecord>>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/procurement/list_requisitions${q(params)}`,
          {},
          options,
        ),
      ),
    listAssetSchedules: async (
      params: { status?: string; limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<Paged<JsonRecord>>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/assets/list_schedules${q(params)}`,
          {},
          options,
        ),
      ),
    listLeaseProfiles: async (
      params: { status?: string; limit?: number; cursor?: string } = {},
      options: CallOptions = {},
    ) =>
      unwrapV2Read<Paged<JsonRecord>>(
        await requestJson<JsonValue>(
          `/api/v2/finance/reads/assets/list_profiles${q(params)}`,
          {},
          options,
        ),
      ),
  },

  /** POST a command. `idempotencyKey` is caller-owned: identical key + payload
   * replays the recorded receipt server-side. */
  command: (
    operation: string,
    payload: JsonRecord,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    requestJson<ExecutionResult>(
      `/api/v2/finance/commands/${operation}`,
      {
        method: "POST",
        body: JSON.stringify({ idempotency_key: idempotencyKey, payload }),
      },
      options,
    ),

  /** Disconnect-safe command execution. On a transport failure it re-posts
   * with the SAME key once (the kernel replays the committed receipt on
   * replay) and then resolves the recorded outcome — a UI never rotates the
   * key merely because a response timed out. */
  commandWithRecovery: async (
    operation: string,
    payload: JsonRecord,
    idempotencyKey: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult & { recovered?: boolean }> => {
    try {
      return await financeV2Api.command(
        operation,
        payload,
        idempotencyKey,
        options,
      );
    } catch (e) {
      const retryable =
        e instanceof ApiError && (e.status === 0 || e.status >= 500);
      if (!retryable) throw e;
      // Same-key retry: a committed command replays its receipt, an
      // uncommitted one executes — either way the economic effect happens once.
      try {
        return await financeV2Api.command(
          operation,
          payload,
          idempotencyKey,
          options,
        );
      } catch {
        const outcome = await financeV2Api.outcome(
          operation,
          idempotencyKey,
          options,
        );
        if (outcome.found && outcome.receipt && outcome.effects) {
          return {
            receipt: outcome.receipt,
            effects: outcome.effects,
            recovered: true,
          };
        }
        throw e;
      }
    }
  },
};
