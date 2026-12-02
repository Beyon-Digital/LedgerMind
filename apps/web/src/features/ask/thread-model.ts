//! The Copilot thread as plain data: stored messages plus the live run's events,
//! turned into the entries the thread draws. Nothing here renders.

import { triggerMessageText } from "@finops/api-client";
import type { TraceStatus } from "@finops/ui/ai-elements";

import type {
  ContextRef,
  CopilotMessage,
  CopilotProposal,
  CopilotRunEvent,
  RunStatus,
} from "../../lib/copilot-api";
import { parseReportView, type ReportView } from "./report-view";

/** One tool call, collapsed to its latest known state. */
export interface ThreadStep {
  id: string;
  /** The tool's own name, shown in the step's detail. */
  operation: string;
  title: string;
  status: TraceStatus;
  statusWords: string;
  note: string;
  duration?: string;
  /** A chart and table the tool returned, when it returned a drawable view. */
  view?: ReportView;
}

export interface ThreadFile {
  id: string;
  name: string;
  sizeBytes?: number;
}

export type ThreadEntry =
  | { kind: "system"; id: string; text: string }
  /** A write Copilot proposed, kept in the thread after it is decided. */
  | { kind: "proposal"; id: string; proposal: CopilotProposal }
  | { kind: "user"; id: string; text: string; files: ThreadFile[]; referenced: string }
  | {
      kind: "assistant";
      id: string;
      text: string;
      state: "complete" | "streaming" | "stopped" | "failed";
      steps: ThreadStep[];
      /** Records the answer cites, as text. */
      sources: string[];
      /** The stored message this answer is: what a rating is saved against. Absent
       * while the answer is still only on the event stream. */
      messageId?: string;
      /** The run that wrote it: what a retry starts from. */
      runId?: string;
      /** The credits the run used, a decimal string, when the server said. */
      credits?: string;
    };

/** `CopilotMessage.content` is `unknown` JSON on the wire — extract the
 * human-readable text defensively. */
export function messageText(content: unknown): string {
  if (typeof content === "string") return content;
  if (content && typeof content === "object") {
    const record = content as Record<string, unknown>;
    for (const key of ["text", "body", "content", "message"]) {
      const value = record[key];
      if (typeof value === "string") return value;
    }
  }
  return "";
}

const dataOf = (event: CopilotRunEvent) => (event.data ?? {}) as Record<string, unknown>;

/** A staged write surfaces on the event stream — pull the proposal id out
 * of whichever event carries one (`approval_required`, `proposal`, …). */
function eventProposalId(event: CopilotRunEvent): string | null {
  if (!/(approval|proposal)/i.test(event.event_type)) return null;
  const data = dataOf(event);
  const direct = data.proposal_id ?? data.id;
  if (typeof direct === "string") return direct;
  const nested = data.proposal;
  if (nested && typeof nested === "object") {
    const id = (nested as Record<string, unknown>).id;
    if (typeof id === "string") return id;
  }
  return null;
}

export const RESOLVED_PROPOSAL_EVENT = /^proposal\.(approved|rejected|expired|executed)/i;

/** The confirmation acts on the first proposal that has no resolution event on
 * the stream — a decided or expired proposal must stop offering actions. */
export function pendingProposalId(events: CopilotRunEvent[]): string | null {
  const resolved = new Set<string>();
  for (const event of events) {
    if (RESOLVED_PROPOSAL_EVENT.test(event.event_type)) {
      const id = eventProposalId(event);
      if (id) resolved.add(id);
    }
  }
  for (const event of events) {
    const id = eventProposalId(event);
    if (id && !resolved.has(id)) return id;
  }
  return null;
}

/** The model turn a streamed delta belongs to. Events written before turns
 * existed carry none, which counts as turn 0. */
function deltaTurn(event: CopilotRunEvent): number {
  const turn = dataOf(event).turn;
  return typeof turn === "number" && Number.isFinite(turn) ? turn : 0;
}

/** Text streamed so far for the live answer: the deltas of the highest turn
 * seen. A turn that ends in a tool call streams text that is never saved as
 * an answer, so once a later turn starts, the earlier turn's text drops. */
export function streamedText(events: CopilotRunEvent[]): string {
  const deltas = events.filter((e) => /delta|token/i.test(e.event_type));
  const latest = deltas.reduce((turn, e) => Math.max(turn, deltaTurn(e)), 0);
  return deltas
    .filter((e) => deltaTurn(e) === latest)
    .map((e) => messageText(dataOf(e).delta ?? e.data))
    .join("");
}

export function contextRefsOf(raw: unknown): ContextRef[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (r): r is ContextRef =>
      !!r &&
      typeof r === "object" &&
      typeof (r as ContextRef).kind === "string" &&
      typeof (r as ContextRef).id === "string",
  );
}

/** The ids a message carries as attachments, in the order they were attached. */
export function attachmentIdsOf(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((id): id is string => typeof id === "string" && id !== "");
}

const refName = (ref: ContextRef) => ref.label ?? `${ref.kind} ${ref.id.slice(0, 8)}`;

/** `reporting.overview` reads as "Financial overview", `ap.draft_bill` as
 * "Draft bill". */
const TOOL_TITLES: Record<string, string> = {
  "reporting.overview": "Financial overview",
  web_search: "Web search",
  web_fetch: "Web page",
  exchange_rate: "Exchange rate",
  current_datetime: "Today's date",
  app_screens: "App screens",
  build_report: "Report",
};

export function toolTitle(operation: string): string {
  const titled = TOOL_TITLES[operation];
  if (titled) return titled;
  const last = operation.split(".").pop() ?? operation;
  const words = last.replace(/_/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : operation;
}

const STATUS_WORDS: Record<TraceStatus, string> = {
  running: "Running",
  done: "Completed",
  error: "Failed",
  denied: "Not allowed",
  waiting: "Waiting for your review",
};

const STATUS_NOTE: Record<TraceStatus, string> = {
  running: "",
  done: "",
  error: "This step could not finish. Check the records before trying again.",
  denied: "Not allowed, so it did not run.",
  waiting: "Waiting for approval.",
};

const UNCONFIRMED = "Completion was not confirmed.";

/** What one event says about its tool call. A refusal or failure is read from
 * the event's name and from its `status`, so it never shows as completed. */
function eventStatus(event: CopilotRunEvent): TraceStatus {
  const type = event.event_type;
  const outcome = dataOf(event).status;
  if (/denied/i.test(type) || outcome === "denied") return "denied";
  if (/failed|error/i.test(type) || outcome === "failed") return "error";
  if (/approval_required/i.test(type)) return "waiting";
  if (/completed|finished|done|succeeded/i.test(type)) return "done";
  return "running";
}

export function toSteps(
  events: CopilotRunEvent[],
  runId: string,
  streamTerminal: boolean,
): ThreadStep[] {
  const calls = new Map<
    string,
    { operation: string; status: TraceStatus; duration?: string; view?: ReportView }
  >();
  for (const event of events) {
    if (!event.event_type.includes("tool")) continue;
    const data = dataOf(event);
    const named = typeof data.name === "string" ? data.name : data.tool;
    const key =
      typeof data.tool_call_id === "string"
        ? data.tool_call_id
        : typeof data.id === "string"
          ? data.id
          : String(named ?? event.event_type);
    const previous = calls.get(key);
    const view = parseReportView(data.view) ?? previous?.view;
    calls.set(key, {
      operation: typeof named === "string" ? named : (previous?.operation ?? event.event_type),
      status: eventStatus(event),
      duration:
        typeof data.duration_ms === "number"
          ? `${Math.round(data.duration_ms)}ms`
          : previous?.duration,
      ...(view ? { view } : {}),
    });
  }
  return [...calls.entries()].map(([key, call]) => {
    // Still open when the response ended: say so, never call it completed.
    const unconfirmed = streamTerminal && (call.status === "running" || call.status === "waiting");
    const status: TraceStatus = unconfirmed ? "error" : call.status;
    return {
      id: `${runId}-tool-${key}`,
      operation: call.operation,
      title: toolTitle(call.operation),
      status,
      statusWords: STATUS_WORDS[status],
      note: unconfirmed ? UNCONFIRMED : STATUS_NOTE[status],
      ...(call.duration ? { duration: call.duration } : {}),
      ...(call.view && status === "done" ? { view: call.view } : {}),
    };
  });
}

/** A stored tool result that carries a drawable view, as the step it came from.
 * This is what brings a chart back when a conversation is opened again. */
function storedReportStep(message: CopilotMessage): ThreadStep | null {
  if (message.role !== "tool" || !message.run_id) return null;
  const content = message.content;
  if (!content || typeof content !== "object") return null;
  const record = content as Record<string, unknown>;
  const view = parseReportView(record.result);
  if (!view) return null;
  const operation = typeof record.name === "string" ? record.name : "build_report";
  const key = typeof record.tool_call_id === "string" ? record.tool_call_id : message.id;
  return {
    id: `${message.run_id}-tool-${key}`,
    operation,
    title: toolTitle(operation),
    status: "done",
    statusWords: STATUS_WORDS.done,
    note: "",
    view,
  };
}

function runErrorText(error: unknown): string {
  if (error && typeof error === "object") {
    const e = error as Record<string, unknown>;
    if (typeof e.message === "string" && e.message) return e.message;
    if (typeof e.code === "string" && e.code) return e.code;
  }
  return "The run failed before finishing.";
}

export const STOPPED_TEXT = "Response stopped. Check the recorded outcome.";

/** The credits a run used, when the server reported them. */
export type RunCredits = ReadonlyMap<string, string | null | undefined>;

export function toThread({
  messages,
  liveRunId,
  runStatus,
  runError,
  streamEvents,
  streamTerminal,
  running,
  attachmentNames,
  proposals = [],
  hiddenProposalId = null,
  runCredits,
}: {
  messages: CopilotMessage[];
  liveRunId: string | null;
  runStatus: RunStatus | undefined;
  runError: unknown;
  streamEvents: CopilotRunEvent[];
  streamTerminal: boolean;
  running: boolean;
  /** What each stored attachment is called, by media id. A sent message shows
   * these; an id with no entry shows as a generic file. */
  attachmentNames?: ReadonlyMap<string, { name: string; sizeBytes?: number }>;
  /** The conversation's write proposals; each sits where its tool call was made. */
  proposals?: readonly CopilotProposal[];
  /** The proposal the page is already showing with its decision buttons. */
  hiddenProposalId?: string | null;
  /** What each run used, by run id; shown under the run's answer. */
  runCredits?: RunCredits;
}): ThreadEntry[] {
  const entries: ThreadEntry[] = [];
  const creditsOf = (runId: string | null | undefined) =>
    (runId ? runCredits?.get(runId) : null) || undefined;
  const proposalOf = new Map(proposals.map((proposal) => [proposal.tool_call_id, proposal]));
  // Report steps found in stored tool results, by run, waiting for the answer
  // of that run to carry them.
  const reportSteps = new Map<string, ThreadStep[]>();
  for (const message of messages) {
    const reported = storedReportStep(message);
    if (reported && message.run_id) {
      reportSteps.set(message.run_id, [...(reportSteps.get(message.run_id) ?? []), reported]);
      continue;
    }
    const call = message.content as { type?: unknown; tool_call_id?: unknown } | null;
    const proposed =
      call?.type === "tool_call" && typeof call.tool_call_id === "string"
        ? proposalOf.get(call.tool_call_id)
        : undefined;
    if (proposed && proposed.id !== hiddenProposalId) {
      entries.push({ kind: "proposal", id: `proposal-${proposed.id}`, proposal: proposed });
      continue;
    }
    const text = messageText(message.content);
    const refs = contextRefsOf(message.context_refs);
    const files = attachmentIdsOf(message.attachment_ids);
    // Stored tool and phase rows carry no text; their steps live on the event
    // stream, and an empty bubble per row reads as noise.
    if (!text && refs.length === 0 && files.length === 0) continue;
    // A run the platform started opens with a fixed instruction the person
    // never typed: say what started it, not the instruction as their words.
    const started = triggerMessageText(message.content);
    if (started) {
      entries.push({ kind: "system", id: message.id, text: started });
    } else if (message.role === "user") {
      entries.push({
        kind: "user",
        id: message.id,
        text,
        files: files.map((id) => {
          const known = attachmentNames?.get(id);
          return {
            id,
            name: known?.name ?? "Attached file",
            ...(known?.sizeBytes ? { sizeBytes: known.sizeBytes } : {}),
          };
        }),
        referenced: refs.map(refName).join(", "),
      });
    } else {
      entries.push({
        kind: "assistant",
        id: message.id,
        text,
        state: "complete",
        steps: message.run_id ? (reportSteps.get(message.run_id) ?? []) : [],
        sources: refs.map(refName),
        messageId: message.id,
        ...(message.run_id ? { runId: message.run_id } : {}),
        ...(creditsOf(message.run_id) ? { credits: creditsOf(message.run_id) } : {}),
      });
      if (message.run_id) reportSteps.delete(message.run_id);
    }
  }
  // A report whose run has no stored answer: the live run draws its own from
  // events; any other run shows the report on its own.
  for (const [runId, steps] of reportSteps) {
    if (runId === liveRunId) continue;
    entries.push({
      kind: "assistant",
      id: `report-${runId}`,
      text: "",
      state: "complete",
      steps,
      sources: [],
    });
  }
  if (!liveRunId) return entries;

  // The live run: its steps and streamed text share one entry. Once the stored
  // answer for the run exists, that record wins and this entry drops.
  const stored = messages.some(
    (m) => m.run_id === liveRunId && m.role === "assistant" && messageText(m.content).trim() !== "",
  );
  const stopped = runStatus === "cancelled";
  const failed = runStatus === "failed";
  if (stored && !stopped && !failed) return entries;

  const steps = toSteps(streamEvents, liveRunId, streamTerminal);
  const text = stopped
    ? STOPPED_TEXT
    : failed
      ? `Copilot couldn't finish this response. ${runErrorText(runError)}`
      : streamedText(streamEvents);
  // A run can settle before the stored answer is refetched: with nothing to
  // show, there is no entry rather than an empty one.
  if (steps.length === 0 && !text) return entries;
  entries.push({
    kind: "assistant",
    id: `live-${liveRunId}`,
    text,
    state: stopped ? "stopped" : failed ? "failed" : running ? "streaming" : "complete",
    steps,
    sources: [],
    runId: liveRunId,
    ...(creditsOf(liveRunId) ? { credits: creditsOf(liveRunId) } : {}),
  });
  return entries;
}
