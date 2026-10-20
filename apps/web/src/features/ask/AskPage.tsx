import { useEffect, useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import {
  Button,
  CopilotWorkspace,
  EmptyState,
  IconButton,
  PromptChip,
  RecordRow,
  Spinner,
  Text,
} from "@finops/ui";
import { AIConversation, AIUX_ACTIONS, type AiuxAction, type ContextEntity } from "@finops/ui/aiux";
import {
  useCancelRun,
  useCopilotConversation,
  useCopilotConversations,
  useCopilotRun,
  useCreateConversation,
  useResolveProposal,
  useRunEvents,
  useSendMessage,
  TERMINAL_RUN_STATUSES,
} from "../../lib/copilot-hooks";
import { copilotApi, type RunMode } from "../../lib/copilot-api";
import { rawUpload, type MediaObject } from "@finops/api-client";
import { navigate } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { activeTenantId } from "../../lib/active-workspace";
import { queryError, shortDate } from "../../lib/ui-hooks";
import {
  lmAiuxTheme,
  messageText,
  pendingProposalId,
  toSnapshot,
  useCopilotAiuxSession,
} from "./aiux";

const PROMPTS = [
  "What needs my attention today?",
  "Who owes me money right now?",
  "Which bills are waiting on me?",
  "Show money coming in this month",
];

/** Run modes are the designed surface: ask + analyze are read-only; act may
 * stage a reviewable proposal but never executes it inline. */
const RUN_MODES: { id: RunMode; label: string }[] = [
  { id: "ask", label: "Ask" },
  { id: "analyze", label: "Analyze" },
  { id: "act", label: "Act" },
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

export function AskPage(): React.JSX.Element {
  const conversations = useCopilotConversations();
  const [activeId, setActiveId] = useState<string | null>(null);
  const createConversation = useCreateConversation();
  const [sendError, setSendError] = useState("");
  const [pendingRunId, setPendingRunId] = useState<string | null>(null);
  const [attachments, setAttachments] = useState<{ id: string; name: string }[]>([]);
  const [uploading, setUploading] = useState(false);
  const narrow = useNarrow();
  const [threadOpen, setThreadOpen] = useState(false);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const queryClient = useQueryClient();

  const items = useMemo(
    () => conversations.data?.pages.flatMap((p) => p.conversations) ?? [],
    [conversations.data],
  );
  const selectedId = activeId ?? items[0]?.id ?? null;
  const conversation = useCopilotConversation(selectedId);
  const send = useSendMessage(selectedId ?? "");
  const [mode, setMode] = useState<RunMode>("ask");

  const messages = useMemo(() => conversation.data?.messages ?? [], [conversation.data]);
  const lastMessageRunId = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (messages[i]?.run_id) return messages[i]!.run_id!;
    }
    return null;
  }, [messages]);
  const liveRunId = pendingRunId ?? lastMessageRunId;
  const run = useCopilotRun(liveRunId);
  const stream = useRunEvents(liveRunId);
  const cancelRun = useCancelRun(liveRunId);
  const proposals = useResolveProposal(liveRunId);
  const pendingProposal = pendingProposalId(stream.events);

  // Runs settle before the conversation's durable assistant message refetches
  // — pull it the moment the stream goes terminal (or the polled run status
  // does, covering a dropped stream).
  const settled =
    stream.terminal || !!(run.data?.run?.status && TERMINAL_RUN_STATUSES.has(run.data.run.status));
  useEffect(() => {
    if (!settled || !selectedId) return;
    const t = activeTenantId() ?? "default";
    void queryClient.invalidateQueries({
      queryKey: workspaceKeys.copilotConversation(selectedId, t),
    });
    void queryClient.invalidateQueries({
      queryKey: workspaceKeys.copilotConversations(t),
    });
  }, [settled, selectedId, queryClient]);

  const newChat = () => {
    setSendError("");
    createConversation.mutate(undefined, {
      onSuccess: (result) => {
        setActiveId(result.conversation.id);
        setPendingRunId(null);
        setAttachments([]);
        setThreadOpen(true);
      },
      onError: (error) => setSendError(queryError(error)),
    });
  };

  const sendNow = (text: string) => {
    const message = text.trim();
    if (!message || send.isPending || createConversation.isPending) return;
    setSendError("");
    const t = activeTenantId() ?? "default";
    const attachmentIds = attachments.map((a) => a.id);
    const deliver = (conversationId: string) =>
      copilotApi
        .startRun(conversationId, {
          message,
          mode,
          ...(attachmentIds.length ? { attachment_ids: attachmentIds } : {}),
        })
        .then(({ run: started }) => {
          queryClient.setQueryData(workspaceKeys.copilotRun(started.id, t), {
            run: started,
          });
          void queryClient.invalidateQueries({
            queryKey: workspaceKeys.copilotConversation(conversationId, t),
          });
          void queryClient.invalidateQueries({
            queryKey: workspaceKeys.copilotConversations(t),
          });
          setPendingRunId(started.id);
          setAttachments([]);
        })
        .catch((error) => setSendError(queryError(error)));
    if (selectedId) {
      void send
        .sendMode(message, mode, attachmentIds.length ? { attachment_ids: attachmentIds } : {})
        .then(({ run: started }) => {
          setPendingRunId(started.id);
          setAttachments([]);
        })
        .catch((error) => setSendError(queryError(error)));
      return;
    }
    createConversation.mutate(undefined, {
      onSuccess: (result) => {
        setActiveId(result.conversation.id);
        setPendingRunId(null);
        setThreadOpen(true);
        void deliver(result.conversation.id);
      },
      onError: (error) => setSendError(queryError(error)),
    });
  };

  const attach = (files: readonly { name: string; mimeType?: string; file?: File }[]) => {
    const uploadable = files.filter((f) => f.file);
    if (uploadable.length === 0) return;
    setUploading(true);
    setSendError("");
    void Promise.all(
      uploadable.map((f) =>
        rawUpload({
          name: f.name,
          contentType: f.mimeType ?? "application/octet-stream",
          body: f.file!,
        }),
      ),
    )
      .then((objects) =>
        setAttachments((prev) => [
          ...prev,
          ...objects.map((o: MediaObject) => ({
            id: o.id,
            name: o.original_filename ?? o.object_key,
          })),
        ]),
      )
      .catch((error) => setSendError(queryError(error)))
      .finally(() => setUploading(false));
  };

  const running = !!liveRunId && !settled;

  const attachmentEntities: ContextEntity[] = attachments.map((a) => ({
    id: `attachment:${a.id}`,
    kind: "file",
    label: a.name,
    description: "Attached to the next message you send",
  }));

  const snapshot =
    selectedId && !conversation.error
      ? toSnapshot({
          conversationId: selectedId,
          title: items.find((i) => i.id === selectedId)?.title ?? "Ask LedgerMind",
          messages,
          liveRunId,
          runStatus: run.data?.run?.status,
          runError: run.data?.run?.error,
          streamEvents: stream.events,
          streamTerminal: stream.terminal,
          running,
          pendingProposalId: pendingProposal,
          pendingAttachments: attachmentEntities,
        })
      : null;
  const session = useCopilotAiuxSession(snapshot);

  const onAction = (action: AiuxAction) => {
    if (action.id === AIUX_ACTIONS.composerSubmit) {
      const text = (action.payload?.text as string | undefined) ?? "";
      sendNow(text);
    } else if (action.id === AIUX_ACTIONS.composerAttach) {
      const files = action.payload?.files as ContextEntity["data"] as
        | { name: string; mimeType?: string; file?: File }[]
        | undefined;
      attach(files ?? []);
    } else if (action.id === AIUX_ACTIONS.approvalResolve) {
      const approvalId = action.payload?.approvalId as string | undefined;
      const decision = action.payload?.decision as string | undefined;
      if (!approvalId) return;
      if (decision === "approved") proposals.approve.mutate(approvalId);
      else proposals.reject.mutate(approvalId);
    } else if (action.id === AIUX_ACTIONS.errorRetry) {
      const lastUser = [...messages].reverse().find((m) => m.role === "user");
      if (lastUser) sendNow(messageText(lastUser.content));
    }
  };

  const rail = (
    <>
      {narrow ? null : (
        <Text variant="headingSm" color="primary" style={{ padding: "2px 4px 6px" }}>
          Ask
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
            setAttachments([]);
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
      <div style={{ flex: 1 }} />
      <RecordRow
        icon="clock"
        title="Chat history"
        style={{ minHeight: 40, padding: "0 8px" }}
        onClick={() => navigate("/app/ask/history")}
      />
      <RecordRow
        icon="settings"
        title="AI settings"
        style={{ minHeight: 40, padding: "0 8px" }}
        onClick={() => navigate("/app/ask/settings")}
      />
    </>
  );

  const activeTitle = items.find((i) => i.id === selectedId)?.title ?? "Ask LedgerMind";
  const runMeta = run.data?.run;
  const threadMeta = [
    runMeta?.mode
      ? runMeta.mode[0]!.toUpperCase() + runMeta.mode.slice(1)
      : mode === "act"
        ? "Act"
        : mode === "analyze"
          ? "Analyze"
          : "Ask",
    runMeta?.model_id ?? "LedgerMind Auto",
  ].join(" · ");

  return (
    <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
      <CopilotWorkspace
        rail={rail}
        mobileView={narrow ? (threadOpen ? "thread" : "list") : undefined}
        fill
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
            <div
              role="group"
              aria-label="Run mode"
              style={{ display: "flex", gap: 4, flex: "none" }}
            >
              {RUN_MODES.map((m) => {
                const active = mode === m.id;
                return (
                  <button
                    key={m.id}
                    type="button"
                    aria-pressed={active}
                    title={
                      m.id === "act"
                        ? "Act stages a proposal — nothing posts until you approve."
                        : undefined
                    }
                    onClick={() => setMode(m.id)}
                    style={{
                      border: "none",
                      borderRadius: 999,
                      padding: "4px 12px",
                      fontSize: 12,
                      lineHeight: "18px",
                      fontWeight: 500,
                      cursor: "pointer",
                      fontFamily: "inherit",
                      background: active
                        ? "var(--lm-accent-default)"
                        : "var(--lm-surface-secondary)",
                      color: active
                        ? "var(--lm-accent-contrast, #fff)"
                        : "var(--lm-text-secondary)",
                    }}
                  >
                    {m.label}
                  </button>
                );
              })}
            </div>
            {running && liveRunId ? (
              <button
                type="button"
                className="fu-link"
                onClick={() => cancelRun.mutate()}
                disabled={cancelRun.isPending}
                style={{ fontSize: 12, flex: "none" }}
              >
                {cancelRun.isPending ? "Cancelling…" : "Stop"}
              </button>
            ) : null}
            <div style={{ position: "relative", flex: "none" }}>
              <IconButton
                icon="more"
                aria-label="Conversation options"
                aria-expanded={optionsOpen}
                variant="ghost"
                size="sm"
                onClick={() => setOptionsOpen((o) => !o)}
              />
              {optionsOpen ? (
                <div
                  role="menu"
                  style={{
                    position: "absolute",
                    top: "calc(100% + 4px)",
                    right: 0,
                    zIndex: 30,
                    minWidth: 168,
                    borderRadius: 10,
                    border: "1px solid var(--lm-border-default)",
                    background: "var(--lm-surface-primary)",
                    boxShadow: "var(--lm-shadow-md, 0 8px 24px rgba(0,0,0,.12))",
                    padding: 4,
                  }}
                >
                  {[
                    { label: "Chat history", icon: "clock" as const, href: "/app/ask/history" },
                    { label: "AI settings", icon: "settings" as const, href: "/app/ask/settings" },
                  ].map((item) => (
                    <RecordRow
                      key={item.href}
                      icon={item.icon}
                      title={item.label}
                      style={{ minHeight: 36, padding: "0 8px" }}
                      onClick={() => {
                        setOptionsOpen(false);
                        navigate(item.href);
                      }}
                    />
                  ))}
                </div>
              ) : null}
            </div>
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
            illustration="ask"
            title="A clearer picture of your business"
            body="Ask a question about your money, explore a document, or prepare a next step. You review and approve every financial action."
            action={
              <Button size="sm" onClick={newChat} loading={createConversation.isPending}>
                New conversation
              </Button>
            }
          />
        ) : conversation.isLoading ? (
          <Spinner />
        ) : conversation.error ? (
          <EmptyState title="Conversation unavailable" body={queryError(conversation.error)} />
        ) : (
          <div className="lm-aiux-host">
            <AIConversation
              session={session}
              theme={lmAiuxTheme}
              mode="embedded"
              capabilities={[{ id: "files.upload", enabled: true }]}
              onAction={onAction}
            />
            {messages.length === 0 && !running && !pendingRunId ? (
              <div className="lm-aiux-prompts" role="group" aria-label="Suggested prompts">
                {PROMPTS.map((prompt) => (
                  <PromptChip key={prompt} onClick={() => sendNow(prompt)}>
                    {prompt}
                  </PromptChip>
                ))}
              </div>
            ) : null}
          </div>
        )}
        {sendError ? (
          <Text
            variant="caption"
            style={{
              color: "var(--lm-danger-default)",
              display: "block",
              padding: "0 12px 8px",
            }}
          >
            {sendError}
          </Text>
        ) : null}
        {uploading ? (
          <Text
            variant="caption"
            color="tertiary"
            style={{ display: "block", padding: "0 12px 8px" }}
          >
            Uploading attachment…
          </Text>
        ) : null}
      </CopilotWorkspace>
    </div>
  );
}
