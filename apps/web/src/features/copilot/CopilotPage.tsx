import { useEffect, useMemo, useState } from "react";

import {
  Button,
  CopilotApprovalCard,
  CopilotComposer,
  CopilotMessage,
  CopilotToolCard,
  CopilotWorkspace,
  EmptyState,
  IconButton,
  RecordRow,
  Spinner,
  Text,
} from "@finops/ui";
import {
  useCopilotConversation,
  useCopilotConversations,
  useCopilotRun,
  useCreateConversation,
  useResolveProposal,
  useRunEvents,
  useSendMessage,
  TERMINAL_RUN_STATUSES,
} from "../../lib/copilot-hooks";
import type { CopilotRunEvent } from "../../lib/copilot-api";
import { queryError, shortDate } from "../../lib/ui-hooks";

/** `CopilotMessage.content` is `unknown` JSON on the wire — extract the
 * human-readable text defensively. */
function messageText(content: unknown): string {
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

function eventTool(event: CopilotRunEvent): { name: string; meta?: string } | null {
  if (!event.event_type.includes("tool")) return null;
  const data = (event.data ?? {}) as Record<string, unknown>;
  const name =
    typeof data.name === "string"
      ? data.name
      : typeof data.tool === "string"
        ? data.tool
        : event.event_type;
  const meta =
    typeof data.duration_ms === "number" ? `${Math.round(data.duration_ms)}ms` : undefined;
  return { name, meta };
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
function pendingProposalId(events: CopilotRunEvent[]): string | null {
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

function runErrorText(error: unknown): string {
  if (error && typeof error === "object") {
    const e = error as Record<string, unknown>;
    if (typeof e.message === "string" && e.message) return e.message;
    if (typeof e.code === "string" && e.code) return e.code;
  }
  return "The run failed before finishing.";
}

const PROMPTS = [
  "What changed in my books this week?",
  "Summarize receivables by customer",
  "Draft a journal entry for office rent",
  "Which documents are missing a match?",
];

function useNarrow(breakpoint = 940): boolean {
  const [narrow, setNarrow] = useState(
    () => window.matchMedia(`(max-width: ${breakpoint}px)`).matches,
  );
  useEffect(() => {
    const mq = window.matchMedia(`(max-width: ${breakpoint}px)`);
    const onChange = () => setNarrow(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [breakpoint]);
  return narrow;
}

export function CopilotPage(): React.JSX.Element {
  const conversations = useCopilotConversations();
  const [activeId, setActiveId] = useState<string | null>(null);
  const createConversation = useCreateConversation();
  const [draft, setDraft] = useState("");
  const [sendError, setSendError] = useState("");
  const [pendingRunId, setPendingRunId] = useState<string | null>(null);
  const narrow = useNarrow();
  const [threadOpen, setThreadOpen] = useState(false);

  const items = useMemo(
    () => conversations.data?.pages.flatMap((p) => p.conversations) ?? [],
    [conversations.data],
  );
  const selectedId = activeId ?? items[0]?.id ?? null;
  const conversation = useCopilotConversation(selectedId);
  const send = useSendMessage(selectedId ?? "");

  const messages = useMemo(
    () => conversation.data?.messages ?? [],
    [conversation.data],
  );
  // The run to stream: the one we just started, else the newest run id any
  // message on this conversation carries (durable resumption).
  const lastMessageRunId = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (messages[i]?.run_id) return messages[i]!.run_id!;
    }
    return null;
  }, [messages]);
  const liveRunId = pendingRunId ?? lastMessageRunId;
  const run = useCopilotRun(liveRunId);
  const stream = useRunEvents(liveRunId);
  const proposals = useResolveProposal(liveRunId);
  const pendingProposal = pendingProposalId(stream.events);

  const newChat = () => {
    setSendError("");
    createConversation.mutate(undefined, {
      onSuccess: (result) => {
        setActiveId(result.conversation.id);
        setPendingRunId(null);
        setThreadOpen(true);
      },
    });
  };
  const sendNow = (text: string) => {
    const message = text.trim();
    if (!message || !selectedId || send.isPending) return;
    setSendError("");
    setDraft("");
    void send
      .send(message)
      .then(({ run: started }) => setPendingRunId(started.id))
      .catch((error) => setSendError(queryError(error)));
  };

  const toolEvents = stream.events
    .map(eventTool)
    .filter((e): e is { name: string; meta?: string } => e !== null);
  const running =
    !!liveRunId &&
    !stream.terminal &&
    !(run.data?.run?.status && TERMINAL_RUN_STATUSES.has(run.data.run.status));
  const busy = send.isPending || running;
  const streamText = stream.events
    .filter((e) => /delta|token/i.test(e.event_type))
    .map((e) => messageText((e.data as Record<string, unknown> | undefined)?.delta ?? e.data))
    .join("");

  const rail = (
    <>
      {narrow ? null : (
        <Text variant="headingSm" color="primary" style={{ padding: "2px 4px 6px" }}>
          Copilot
        </Text>
      )}
      <Button size="sm" icon="plus" onClick={newChat} loading={createConversation.isPending}>
        New conversation
      </Button>
      <Text
        variant="caption"
        color="tertiary"
        style={{ padding: "10px 4px 4px", textTransform: "uppercase" }}
      >
        Recent
      </Text>
      {conversations.isLoading ? <Spinner /> : null}
      {items.map((item) => (
        <RecordRow
          key={item.id}
          icon="sparkles"
          title={item.title ?? "Conversation"}
          subtitle={item.updated_at ? shortDate(item.updated_at) : undefined}
          selected={item.id === selectedId}
          style={{ minHeight: 44, padding: "0 8px" }}
          onClick={() => {
            setActiveId(item.id);
            setPendingRunId(null);
            setThreadOpen(true);
          }}
        />
      ))}
      {conversations.hasNextPage ? (
        <button
          type="button"
          className="fu-link"
          style={{ marginTop: 6 }}
          onClick={() => void conversations.fetchNextPage()}
        >
          Load older
        </button>
      ) : null}
    </>
  );

  const activeTitle = items.find((i) => i.id === selectedId)?.title ?? "New conversation";
  const runMeta = run.data?.run;
  const threadMeta = [
    runMeta?.mode ? runMeta.mode[0]!.toUpperCase() + runMeta.mode.slice(1) : "Ask",
    runMeta?.model_id ?? "LedgerMind Auto",
  ].join(" · ");

  return (
    <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
      <CopilotWorkspace
        rail={rail}
        mobileView={narrow ? (threadOpen ? "thread" : "list") : undefined}
        header={
          <div
            style={{
              flex: 1,
              minWidth: 0,
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            <div style={{ minWidth: 0, display: "flex", alignItems: "center", gap: 8 }}>
              <div style={{ minWidth: 0 }}>
                <Text variant="headingSm" color="primary" truncate>
                  {activeTitle}
                </Text>
                <Text variant="caption" color="tertiary" style={{ display: "block" }}>
                  {threadMeta}
                </Text>
              </div>
            </div>
            <IconButton icon="more" aria-label="Conversation options" variant="ghost" size="sm" />
          </div>
        }
        composer={
          <div>
            {sendError ? (
              <Text
                variant="caption"
                style={{ color: "var(--lm-danger-default)", display: "block", marginBottom: 6 }}
              >
                {sendError}
              </Text>
            ) : null}
            <CopilotComposer
              value={draft}
              onChange={setDraft}
              onSend={() => sendNow(draft)}
              onPrompt={sendNow}
              sending={send.isPending}
              disabled={!selectedId}
              placeholder={selectedId ? "Ask LedgerMind…" : "Start a conversation to begin"}
              prompts={PROMPTS}
            />
          </div>
        }
      >
        <button
          type="button"
          className="fu-link lm-copilot-back"
          onClick={() => setThreadOpen(false)}
        >
          ‹ Conversations
        </button>
        {!selectedId ? (
          <EmptyState
            icon="sparkles"
            title="Ask LedgerMind anything"
            body="Copilot answers from your ledger, documents, and reports — every write waits for your approval."
            action={
              <Button size="sm" onClick={newChat} loading={createConversation.isPending}>
                New conversation
              </Button>
            }
          />
        ) : null}
        {selectedId &&
        !conversation.isLoading &&
        !conversation.error &&
        messages.length === 0 &&
        !busy ? (
          <EmptyState
            icon="sparkles"
            title="Ask LedgerMind anything"
            body="Pick a suggested prompt below or type a question — every write waits for your approval."
          />
        ) : null}
        {selectedId && conversation.isLoading ? <Spinner /> : null}
        {selectedId && conversation.error ? (
          <EmptyState title="Conversation unavailable" body={queryError(conversation.error)} />
        ) : null}
        {messages.map((message) => {
          const text = messageText(message.content);
          const role = message.role === "user" ? "user" : "assistant";
          return (
            <CopilotMessage key={message.id} role={role}>
              {text || "—"}
            </CopilotMessage>
          );
        })}
        {toolEvents.map((tool, i) => (
          <CopilotToolCard
            key={`${liveRunId}-${i}`}
            name={tool.name}
            meta={tool.meta}
            status={{
              label: stream.terminal ? "Done" : "Running",
              tone: stream.terminal ? "success" : "info",
            }}
          />
        ))}
        {busy && streamText ? <CopilotMessage role="assistant">{streamText}</CopilotMessage> : null}
        {busy ? (
          <Text variant="caption" color="tertiary" style={{ display: "block", padding: "4px 0" }}>
            Copilot is working…
          </Text>
        ) : null}
        {run.data?.run?.status === "failed" ? (
          <CopilotMessage role="assistant">
            {`Copilot couldn't finish this run — ${runErrorText(run.data.run.error)}`}
          </CopilotMessage>
        ) : null}
        {stream.error ? (
          <EmptyState
            title="Live updates paused"
            body="The event stream dropped; results still appear once the run settles."
          />
        ) : null}
        {pendingProposal ? (
          <CopilotApprovalCard
            title="Proposed write"
            detail="Copilot staged a change. Review it — nothing posts until you approve."
            approving={proposals.approve.isPending}
            rejecting={proposals.reject.isPending}
            onApprove={() => proposals.approve.mutate(pendingProposal)}
            onReject={() => proposals.reject.mutate(pendingProposal)}
          />
        ) : null}
      </CopilotWorkspace>
    </div>
  );
}
