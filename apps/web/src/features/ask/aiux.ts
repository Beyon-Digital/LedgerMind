import { useEffect, useRef } from "react";

import {
  EmitterSession,
  type AiuxPart,
  type AiuxSnapshot,
  type AiuxTheme,
  type ContextEntity,
  type Message,
  type Tool,
} from "@finops/ui/aiux";
import { triggerMessageText } from "@finops/api-client";
import type { ContextRef, CopilotMessage, CopilotRunEvent, RunStatus } from "../../lib/copilot-api";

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

/** One event per tool-call phase (started/completed) — collapse onto the
 * call so a tool renders as a single row with its latest status. */
function eventTool(
  event: CopilotRunEvent,
): { key: string; name: string; meta?: string; status: Tool["status"] } | null {
  if (!event.event_type.includes("tool")) return null;
  const data = (event.data ?? {}) as Record<string, unknown>;
  const name =
    typeof data.name === "string"
      ? data.name
      : typeof data.tool === "string"
        ? data.tool
        : event.event_type;
  const key =
    typeof data.tool_call_id === "string"
      ? data.tool_call_id
      : typeof data.id === "string"
        ? data.id
        : name;
  const meta =
    typeof data.duration_ms === "number" ? `${Math.round(data.duration_ms)}ms` : undefined;
  const status = /failed|error/i.test(event.event_type)
    ? "failed"
    : /completed|finished|done|succeeded/i.test(event.event_type)
      ? "completed"
      : "running";
  return { key, name, meta, status };
}

/** A staged write surfaces on the event stream — pull the proposal id out
 * of whichever event carries one (`approval_required`, `proposal`, …). */
function eventProposalId(event: CopilotRunEvent): string | null {
  if (!/(approval|proposal)/i.test(event.event_type)) return null;
  const data = (event.data ?? {}) as Record<string, unknown>;
  const direct = data.proposal_id ?? data.id;
  if (typeof direct === "string") return direct;
  const nested = data.proposal;
  if (nested && typeof nested === "object") {
    const id = (nested as Record<string, unknown>).id;
    if (typeof id === "string") return id;
  }
  return null;
}

const RESOLVED_PROPOSAL_EVENT = /^proposal\.(approved|rejected|expired|executed)/i;

/** The card acts on the first proposal that has no resolution event on the
 * stream — an approved/rejected/expired proposal must stop offering actions. */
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
  const turn = (event.data as Record<string, unknown> | undefined)?.turn;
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
    .map((e) => messageText((e.data as Record<string, unknown> | undefined)?.delta ?? e.data))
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

function runErrorText(error: unknown): string {
  if (error && typeof error === "object") {
    const e = error as Record<string, unknown>;
    if (typeof e.message === "string" && e.message) return e.message;
    if (typeof e.code === "string" && e.code) return e.code;
  }
  return "The run failed before finishing.";
}

export function toSnapshot(args: {
  conversationId: string;
  title: string;
  messages: CopilotMessage[];
  liveRunId: string | null;
  runStatus: RunStatus | undefined;
  runError: unknown;
  streamEvents: CopilotRunEvent[];
  streamTerminal: boolean;
  running: boolean;
  pendingProposalId: string | null;
  pendingAttachments: ContextEntity[];
  /** What each stored attachment is called, by media id. A sent message shows
   * these; an id with no entry shows as a generic file. */
  attachmentNames?: ReadonlyMap<string, { name: string; sizeBytes?: number }>;
}): AiuxSnapshot {
  const {
    conversationId,
    title,
    messages,
    liveRunId,
    runStatus,
    runError,
    streamEvents,
    streamTerminal,
    running,
    pendingProposalId,
    pendingAttachments,
    attachmentNames,
  } = args;

  // Persisted tool/phase rows carry non-text content — they live on the
  // event stream, and rendering each as an empty "—" bubble reads as a
  // ghost column on multi-tool runs.
  const mapped: Message[] = messages
    .filter(
      (m) =>
        messageText(m.content) !== "" ||
        contextRefsOf(m.context_refs).length > 0 ||
        attachmentIdsOf(m.attachment_ids).length > 0,
    )
    .map((m): Message => {
      // A run the platform started opens with a fixed instruction the person
      // never typed: say what started it, not the instruction as their words.
      const started = triggerMessageText(m.content);
      if (started) {
        return {
          id: m.id,
          role: "system",
          status: "complete",
          parts: [{ type: "status", id: `${m.id}-started`, text: started, level: "info" }],
          createdAt: m.created_at,
        };
      }
      const parts: AiuxPart[] = [
        { type: "markdown", id: `${m.id}-md`, markdown: messageText(m.content) || "—" },
      ];
      if (m.role === "user") {
        attachmentIdsOf(m.attachment_ids).forEach((id, i) => {
          const known = attachmentNames?.get(id);
          parts.push({
            type: "attachment",
            id: `${m.id}-file-${i}`,
            attachment: {
              id,
              name: known?.name ?? "Attached file",
              ...(known?.sizeBytes ? { sizeBytes: known.sizeBytes } : {}),
            },
          });
        });
        // The records the person referenced, as text: what Copilot was shown.
        const referenced = contextRefsOf(m.context_refs);
        if (referenced.length > 0) {
          parts.push({
            type: "status",
            id: `${m.id}-refs`,
            level: "info",
            text: `Referenced: ${referenced
              .map((ref) => ref.label ?? `${ref.kind} ${ref.id.slice(0, 8)}`)
              .join(", ")}`,
          });
        }
      }
      if (m.role !== "user") {
        contextRefsOf(m.context_refs).forEach((ref, i) => {
          parts.push({
            type: "citation",
            id: `${m.id}-cite-${i}`,
            citation: {
              title: ref.label ?? `${ref.kind} ${ref.id.slice(0, 8)}`,
              source: ref.kind,
              uri: ref.id,
            },
          });
        });
      }
      return {
        id: m.id,
        role: m.role === "user" ? "user" : "assistant",
        status: "complete",
        parts,
        createdAt: m.created_at,
      };
    });

  // Live run: tools + streamed tokens ride one synthetic assistant message so
  // they render where they happened. Once the durable assistant message for
  // this run exists, the canonical record wins and the synthetic drops.
  const durableForRun = liveRunId
    ? messages.some(
        (m) =>
          m.run_id === liveRunId && m.role === "assistant" && messageText(m.content).trim() !== "",
      )
    : false;
  const toolsByCall = new Map<string, { name: string; status: Tool["status"] }>();
  for (const tool of streamEvents.map(eventTool)) {
    if (!tool) continue;
    toolsByCall.set(tool.key, {
      name: tool.meta ? `${tool.name} · ${tool.meta}` : tool.name,
      status: tool.status,
    });
  }
  const tools: Tool[] = [...toolsByCall.entries()].map(([key, tool]) => ({
    id: `${liveRunId}-tool-${key}`,
    name: tool.name,
    status: tool.status === "running" && streamTerminal ? "failed" : tool.status,
    ...(tool.status === "running" && streamTerminal
      ? {
          error: {
            code: "TOOL_COMPLETION_UNCONFIRMED",
            message: "Tool completion was not confirmed before this response ended.",
          },
        }
      : {}),
  }));
  const streamText = streamedText(streamEvents);

  const cancelled = runStatus === "cancelled";
  const failed = runStatus === "failed";
  if (liveRunId && (!durableForRun || cancelled || failed)) {
    const parts: AiuxPart[] = tools.map((t) => ({
      type: "tool" as const,
      id: `${t.id}-part`,
      toolId: t.id,
    }));
    let markdown = streamText;
    let status: Message["status"] = running ? "streaming" : "complete";
    if (cancelled) {
      markdown =
        "Response stopped. Check the conversation and any approved changes for their recorded outcome.";
      status = "cancelled";
    } else if (failed) {
      markdown = `Ask couldn't finish this run — ${runErrorText(runError)}`;
      status = "failed";
    }
    if (markdown) parts.push({ type: "markdown", id: `${liveRunId}-stream`, markdown });
    // A run can settle before the durable assistant message refetches — with
    // no tools and no streamed text the synthetic would be an empty bubble,
    // so only render it when it carries something.
    if (parts.length > 0) {
      mapped.push({
        id: `live-${liveRunId}`,
        role: "assistant",
        status,
        parts,
      });
    }
  }

  return {
    session: { id: conversationId, title },
    messages: mapped,
    tools,
    approvals: pendingProposalId
      ? [
          {
            id: pendingProposalId,
            prompt: "Ask staged a change — nothing posts until you approve.",
            description: "Review the staged write, then approve or reject it.",
            status: "requested" as const,
          },
        ]
      : [],
    context: pendingAttachments,
    activeRunId: running && liveRunId ? liveRunId : undefined,
  };
}

/** Live `AiuxSessionLike` whose snapshot the owning page rebuilds from its
 * react-query + SSE state each render. */
export function useCopilotAiuxSession(snapshot: AiuxSnapshot | null): EmitterSession {
  const ref = useRef<EmitterSession | null>(null);
  if (!ref.current) ref.current = new EmitterSession({});
  const session = ref.current;
  useEffect(() => {
    session.update(snapshot ?? { session: { id: "empty", title: "Ask" } });
  }, [session, snapshot]);
  return session;
}

/** LedgerMind tokens → AIUX semantic roles. Values resolve to the app's
 * `--lm-*` custom properties at the `.aiux` root so theme switches propagate. */
export const lmAiuxTheme: AiuxTheme = {
  colors: {
    background: "var(--lm-surface-primary)",
    foreground: "var(--lm-text-primary)",
    surface: "var(--lm-surface-primary)",
    surfaceElevated: "var(--lm-surface-secondary)",
    userSurface: "var(--lm-surface-secondary)",
    assistantSurface: "var(--lm-surface-primary)",
    accent: "var(--lm-accent-default)",
    accentForeground: "var(--lm-accent-contrast, #fff)",
    muted: "var(--lm-text-tertiary)",
    border: "var(--lm-border-default)",
    destructive: "var(--lm-danger-default)",
    success: "var(--lm-positive-default)",
    warning: "var(--lm-warning-default)",
  },
  typography: {
    body: { fontFamily: '"Inter", system-ui, sans-serif' },
  },
};
