import { useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button, EmptyState, Icon, Illustration, Spinner } from "@finops/ui";
import { AIConversation, AIUX_ACTIONS, type AiuxAction, type ContextEntity } from "@finops/ui/aiux";
import { rawUpload } from "@finops/api-client";
import {
  useCancelRun,
  useCopilotConversation,
  useCopilotModels,
  useCopilotRun,
  useResolveProposal,
  useRunEvents,
  TERMINAL_RUN_STATUSES,
} from "../../lib/copilot-hooks";
import { copilotApi, type ConversationDetail, type RunMode } from "../../lib/copilot-api";
import { Link, navigate, useSearch } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { activeTenantId } from "../../lib/active-workspace";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  lmAiuxTheme,
  messageText,
  pendingProposalId,
  toSnapshot,
  useCopilotAiuxSession,
} from "./aiux";
import { CopilotComposer } from "./CopilotComposer";
import "./ask-studio.css";

const PROMPTS = [
  {
    icon: "tasks" as const,
    title: "What needs attention?",
    detail: "Decisions, missing records and the next step",
    mode: "ask" as const,
    prompt: "What needs my attention today? Show the records and the next step.",
  },
  {
    icon: "money" as const,
    title: "Who owes me money?",
    detail: "Trace open invoices to their source",
    mode: "analyze" as const,
    prompt: "Who owes me money right now? Show overdue invoices and their source records.",
  },
  {
    icon: "receipt" as const,
    title: "Understand my spending",
    detail: "Review the bills behind this month’s costs",
    mode: "analyze" as const,
    prompt: "Help me understand my spending this month, using my bills and expense records.",
  },
  {
    icon: "document" as const,
    title: "Get ready for tax",
    detail: "Check your tax profile and missing records",
    mode: "ask" as const,
    prompt:
      "Help me prepare for tax. Check my configured country and tax profile, identify missing information, and show the records I need to review.",
  },
];

type UploadFile = { name: string; mimeType?: string; file?: File };

/** A URL identifies the real thread. Remount on scope changes so drafts and run events cannot cross workspaces. */
export function AskPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const search = useSearch();
  const params = new URLSearchParams(search);
  const conversationId = params.get("conversation");
  const prompt = params.get("prompt") ?? "";
  return (
    <CopilotChat
      key={`${tenant}:${conversationId ?? "new"}:${prompt}`}
      tenant={tenant}
      conversationId={conversationId}
      initialPrompt={prompt}
    />
  );
}

function CopilotChat({
  tenant,
  conversationId,
  initialPrompt,
}: {
  tenant: string;
  conversationId: string | null;
  initialPrompt: string;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const conversation = useCopilotConversation(conversationId);
  const models = useCopilotModels();
  const availableModels = useMemo(
    () => models.data?.models.filter((model) => model.available) ?? [],
    [models.data],
  );
  const [draft, setDraft] = useState(initialPrompt);
  const [mode, setMode] = useState<RunMode>("ask");
  const [modelId, setModelId] = useState("");
  const [sendError, setSendError] = useState("");
  const [canRetryMessage, setCanRetryMessage] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [pendingRunId, setPendingRunId] = useState<string | null>(null);
  const [attachments, setAttachments] = useState<{ id: string; name: string }[]>([]);
  const [uploading, setUploading] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const mounted = useRef(true);
  const inFlight = useRef(false);
  const createdId = useRef<string | null>(null);
  const requestController = useRef<AbortController | null>(null);
  const lastSubmission = useRef<{ signature: string; key: string } | null>(null);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      requestController.current?.abort();
    };
  }, []);
  const stillCurrent = () => mounted.current && (activeTenantId() ?? "default") === tenant;

  const messages = useMemo(() => conversation.data?.messages ?? [], [conversation.data]);
  const lastMessageRunId = useMemo(
    () => [...messages].reverse().find((message) => message.run_id)?.run_id ?? null,
    [messages],
  );
  const liveRunId = pendingRunId ?? lastMessageRunId;
  const run = useCopilotRun(liveRunId);
  const stream = useRunEvents(liveRunId);
  const cancelRun = useCancelRun(liveRunId);
  const proposals = useResolveProposal(liveRunId);
  const settled =
    stream.terminal || !!(run.data?.run?.status && TERMINAL_RUN_STATUSES.has(run.data.run.status));
  const running = !!liveRunId && !settled;
  const pendingProposal = settled ? null : pendingProposalId(stream.events);
  useEffect(() => {
    if (!settled || !conversationId) return;
    void queryClient.invalidateQueries({
      queryKey: workspaceKeys.copilotConversation(conversationId, tenant),
    });
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotConversations(tenant) });
  }, [settled, conversationId, tenant, queryClient]);

  const sendNow = async (text = draft) => {
    const message = text.trim();
    if (
      !message ||
      inFlight.current ||
      uploading ||
      running ||
      conversation.isLoading ||
      conversation.error ||
      !models.isSuccess ||
      availableModels.length === 0
    )
      return;
    inFlight.current = true;
    setSubmitting(true);
    setSendError("");
    setCanRetryMessage(false);
    const attachmentIds = attachments.map((attachment) => attachment.id);
    const signature = JSON.stringify({ message, mode, modelId, attachmentIds });
    if (lastSubmission.current?.signature !== signature)
      lastSubmission.current = { signature, key: crypto.randomUUID() };
    const idempotencyKey = lastSubmission.current.key;
    const controller = new AbortController();
    requestController.current = controller;
    try {
      let selectedId = conversationId ?? createdId.current;
      if (!selectedId) {
        const created = await copilotApi.createConversation(
          Array.from(message.replace(/\s+/g, " ")).slice(0, 80).join(""),
          {
            signal: controller.signal,
          },
        );
        if (!stillCurrent()) return;
        selectedId = created.conversation.id;
        createdId.current = selectedId;
        queryClient.setQueryData(workspaceKeys.copilotConversation(selectedId, tenant), {
          conversation: created.conversation,
          messages: [],
        });
        void queryClient.invalidateQueries({
          queryKey: workspaceKeys.copilotConversations(tenant),
        });
      }
      const { run: started } = await copilotApi.startRun(
        selectedId,
        {
          message,
          mode,
          ...(modelId ? { model_id: modelId } : {}),
          ...(attachmentIds.length ? { attachment_ids: attachmentIds } : {}),
          idempotency_key: idempotencyKey,
        },
        { signal: controller.signal },
      );
      if (!stillCurrent()) return;
      queryClient.setQueryData(workspaceKeys.copilotRun(started.id, tenant), { run: started });
      // The server accepted this exact message. Seed its run association before
      // opening the new URL so a slow detail read cannot briefly enable a second send.
      queryClient.setQueryData<ConversationDetail>(
        workspaceKeys.copilotConversation(selectedId, tenant),
        (previous) =>
          previous &&
          !previous.messages.some((item) => item.run_id === started.id && item.role === "user")
            ? {
                ...previous,
                messages: [
                  ...previous.messages,
                  {
                    id: `accepted-${started.id}`,
                    conversation_id: selectedId,
                    run_id: started.id,
                    role: "user",
                    content: message,
                    context_refs: [],
                    attachment_ids: attachmentIds,
                    model_id: started.model_id,
                    created_at: started.started_at,
                  },
                ],
              }
            : previous,
      );
      void queryClient.invalidateQueries({
        queryKey: workspaceKeys.copilotConversation(selectedId, tenant),
      });
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotConversations(tenant) });
      setPendingRunId(started.id);
      setAttachments([]);
      setDraft("");
      lastSubmission.current = null;
      if (!conversationId) navigate(`/app/ask?conversation=${encodeURIComponent(selectedId)}`);
      else inputRef.current?.focus();
    } catch (error) {
      if (stillCurrent() && !controller.signal.aborted) {
        setSendError(queryError(error));
        setCanRetryMessage(true);
      }
    } finally {
      inFlight.current = false;
      if (stillCurrent()) setSubmitting(false);
    }
  };

  const attach = async (files: readonly UploadFile[]) => {
    const uploadable = files.filter((file) => file.file);
    if (!uploadable.length || uploading || inFlight.current) return;
    setUploading(true);
    setSendError("");
    setCanRetryMessage(false);
    const results = await Promise.allSettled(
      uploadable.map((file) =>
        rawUpload({
          name: file.name,
          contentType: file.mimeType ?? file.file?.type ?? "application/octet-stream",
          body: file.file!,
        }),
      ),
    );
    if (!stillCurrent()) return;
    const uploaded = results.flatMap((result) =>
      result.status === "fulfilled"
        ? [{ id: result.value.id, name: result.value.original_filename ?? result.value.object_key }]
        : [],
    );
    setAttachments((previous) => [...previous, ...uploaded]);
    const failed = results.find((result) => result.status === "rejected");
    if (failed?.status === "rejected")
      setSendError(`Some files could not be attached. ${queryError(failed.reason)}`);
    setUploading(false);
  };

  const snapshot = useMemo(
    () =>
      toSnapshot({
        conversationId: conversationId ?? "new",
        title: conversation.data?.conversation.title ?? "New conversation",
        messages,
        liveRunId,
        runStatus: run.data?.run?.status,
        runError: run.data?.run?.error,
        streamEvents: stream.events,
        streamTerminal: stream.terminal,
        running,
        pendingProposalId: null,
        pendingAttachments: [],
      }),
    [
      conversationId,
      conversation.data,
      messages,
      liveRunId,
      run.data,
      stream.events,
      stream.terminal,
      running,
    ],
  );
  const session = useCopilotAiuxSession(snapshot);
  const onAction = (action: AiuxAction) => {
    if (action.id === AIUX_ACTIONS.composerAttach) {
      const files = action.payload?.files as ContextEntity["data"] as UploadFile[] | undefined;
      void attach(files ?? []);
    } else if (action.id === AIUX_ACTIONS.errorRetry) {
      const lastUser = [...messages].reverse().find((message) => message.role === "user");
      if (lastUser) {
        setDraft(messageText(lastUser.content));
        inputRef.current?.focus();
      }
    }
  };

  const noModels = models.isSuccess && availableModels.length === 0;
  const noMessages = messages.length === 0 && !running && !submitting;
  const choosePrompt = (prompt: string, selectedMode: RunMode) => {
    setDraft(prompt);
    setMode(selectedMode);
    inputRef.current?.focus();
  };
  const emptyState = (
    <div className="lm-chat-welcome">
      <div className="lm-chat-intro">
        <div className="lm-chat-intro-copy">
          <span className="lm-chat-intro-label">
            <Icon name="ask" size={17} /> Your financial thinking partner
          </span>
          <h1>What can I help with?</h1>
          <p>
            Turn the details in your books into a clear next step. Ask a question, follow a source,
            or prepare a decision.
          </p>
          <span className="lm-chat-advisory">
            <Icon name="shield" size={15} /> You approve every change to your books.
          </span>
        </div>
        <div className="lm-chat-intro-art" aria-hidden="true">
          <Illustration name="ask" width={216} className="lm-chat-welcome-icon" />
          <span>Clarity, with a paper trail.</span>
        </div>
      </div>
      <div className="lm-chat-starters-heading">
        <h2>A useful place to start</h2>
        <span>Choose a question, then make it yours</span>
      </div>
      <div className="lm-chat-starters" role="group" aria-label="Suggested prompts">
        {PROMPTS.map((prompt) => (
          <button
            type="button"
            key={prompt.title}
            onClick={() => choosePrompt(prompt.prompt, prompt.mode)}
          >
            <span className="lm-chat-starter-icon">
              <Icon name={prompt.icon} size={22} />
            </span>
            <strong>{prompt.title}</strong>
            <span className="lm-chat-starter-detail">{prompt.detail}</span>
            <Icon name="arrow" size={15} className="lm-chat-starter-arrow" />
          </button>
        ))}
      </div>
      <div className="lm-chat-shortcuts">
        <span>Working from a document?</span>
        <Link href="/app/money/documents/new">
          <Icon name="upload" size={15} />
          Upload a receipt
        </Link>
        <Link href="/app/money/invoices/new">
          <Icon name="plus" size={15} />
          Create an invoice
        </Link>
        <Link href="/app/tools/tax">
          <Icon name="document" size={15} />
          Tax setup
        </Link>
      </div>
    </div>
  );

  const composer = (
    <div className="lm-composer-dock">
      {pendingProposal && liveRunId ? (
        <section className="lm-chat-review" aria-label="Change waiting for review">
          <div>
            <Icon name="shield" size={18} />
            <strong>Review before anything changes</strong>
            <p>Copilot prepared a proposal. Check its details before you approve.</p>
          </div>
          <Button
            size="sm"
            onClick={() => navigate(`/app/ask/proposal?run=${encodeURIComponent(liveRunId)}`)}
          >
            Review proposed change
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={proposals.reject.isPending}
            onClick={() => proposals.reject.mutate(pendingProposal)}
          >
            Reject
          </Button>
        </section>
      ) : null}
      {run.error ? (
        <div className="lm-chat-notice" role="alert">
          The response status could not load.{" "}
          <button type="button" className="fu-link" onClick={() => void run.refetch()}>
            Check status
          </button>
        </div>
      ) : null}
      {stream.error && running ? (
        <div className="lm-chat-notice" role="status">
          Reconnecting to the response. You can keep this conversation open.
        </div>
      ) : null}
      {cancelRun.data?.writeInProgress ? (
        <div className="lm-chat-notice" role="status">
          An approved change is already in progress. Copilot will stop when that change settles.
        </div>
      ) : null}
      {sendError || cancelRun.error || proposals.reject.error ? (
        <div className="lm-chat-notice lm-chat-notice--error" role="alert">
          {sendError || queryError(cancelRun.error ?? proposals.reject.error)}
          {canRetryMessage ? (
            <div className="lm-chat-retry">
              <span>Your message and attachments are kept here.</span>
              <Button
                variant="ghost"
                size="sm"
                disabled={submitting || running || !models.isSuccess || noModels}
                onClick={() => void sendNow()}
              >
                Try sending again
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
      {models.isPending ? (
        <div className="lm-chat-notice" role="status">
          Checking available AI models…
        </div>
      ) : null}
      {models.isError ? (
        <div className="lm-chat-notice lm-chat-notice--connection" role="alert">
          <Icon name="link" size={17} />
          <div>
            <strong>AI connection unavailable</strong>
            <span>Check the model connection, then try again. Your draft stays here.</span>
          </div>
          <Button variant="ghost" size="sm" onClick={() => void models.refetch()}>
            Retry connection
          </Button>
        </div>
      ) : null}
      {noModels ? (
        <div className="lm-chat-notice" role="status">
          No AI model is available for this workspace. Keep drafting while you check AI settings.{" "}
          <Link href="/app/ask/settings">Open AI settings</Link>
        </div>
      ) : null}
      {uploading ? (
        <div className="lm-chat-notice" role="status">
          Uploading files…
        </div>
      ) : null}
      {running ? (
        <div className="lm-chat-progress" role="status">
          <span className="lm-progress-dot" />
          {run.data?.run?.status === "awaiting_approval"
            ? "Waiting for your review"
            : "Copilot is working"}
          {run.data?.run?.model_id ? <span>{run.data.run.model_id}</span> : null}
        </div>
      ) : null}
      <CopilotComposer
        text={draft}
        onTextChange={setDraft}
        inputRef={inputRef}
        mode={mode}
        onModeChange={setMode}
        modelId={modelId}
        onModelChange={setModelId}
        models={availableModels}
        busy={submitting}
        running={running}
        disabled={!!conversation.error || conversation.isLoading}
        sendDisabled={!models.isSuccess || noModels}
        uploading={uploading}
        stopPending={cancelRun.isPending}
        attachments={attachments}
        onAttach={(files) =>
          void attach(files.map((file) => ({ name: file.name, mimeType: file.type, file })))
        }
        onRemoveAttachment={(id) =>
          setAttachments((previous) => previous.filter((file) => file.id !== id))
        }
        onSubmit={() => void sendNow()}
        onStop={() => cancelRun.mutate()}
      />
      <p className="lm-composer-note">
        <Icon name="shield" size={12} />
        {mode === "act"
          ? "Review and approve each proposed change before it runs."
          : "Ask and Analyze read your records. Changes always need your approval."}
      </p>
    </div>
  );

  return (
    <section
      className={`lm-chat-workspace lm-chat-studio${noMessages ? " lm-chat-workspace--empty" : ""}`}
      aria-label="Copilot workspace"
    >
      {conversationId ? (
        <div className="lm-chat-context">
          <div className="lm-chat-thread-label">
            <Icon name="ask" size={17} />
            <h1>{conversation.data?.conversation.title ?? "Conversation"}</h1>
          </div>
          <Link href="/app/ask">
            New chat <Icon name="plus" size={15} />
          </Link>
        </div>
      ) : null}
      {conversation.isLoading && conversationId ? (
        <div className="lm-chat-loading" role="status">
          <Spinner />
          Loading conversation…
        </div>
      ) : conversation.error ? (
        <EmptyState
          title="Conversation unavailable"
          body={queryError(conversation.error)}
          action={
            <Button variant="secondary" onClick={() => void conversation.refetch()}>
              Try again
            </Button>
          }
        />
      ) : (
        <div className="lm-aiux-host">
          <AIConversation
            session={session}
            theme={lmAiuxTheme}
            mode="embedded"
            header={null}
            composer={composer}
            emptyState={emptyState}
            capabilities={[{ id: "files.upload", enabled: !submitting && !uploading }]}
            onAction={onAction}
          />
        </div>
      )}
    </section>
  );
}
