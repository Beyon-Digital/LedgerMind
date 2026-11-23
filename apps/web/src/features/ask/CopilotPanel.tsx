import { useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button, EmptyState, Icon, Illustration, Spinner } from "@finops/ui";
import { Button as SpecButton } from "@finops/ui/primitives";
import { AIConversation, AIUX_ACTIONS, type AiuxAction, type ContextEntity } from "@finops/ui/aiux";
import { rawUpload, triggerMessageText } from "@finops/api-client";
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
import { Link, navigate } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { activeTenantId } from "../../lib/active-workspace";
import { usePrimaryBook } from "../../lib/finance";
import { queryError } from "../../lib/ui-hooks";
import {
  lmAiuxTheme,
  messageText,
  pendingProposalId,
  toSnapshot,
  useCopilotAiuxSession,
} from "./aiux";
import { contextRefOf, type RecordRef } from "../../app/copilot-record";
import { addDocument } from "./addDocument";
import { screenFiles } from "./attachmentRules";
import { CopilotComposer } from "./CopilotComposer";
import { MAX_REFERENCES } from "./ReferencePicker";
import {
  CONNECTION_NOTICE_ID,
  CopilotConnectionNotice,
  copilotConnection,
  sendBlockedByConnection,
} from "./CopilotConnectionNotice";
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
    icon: "money-in" as const,
    title: "Who owes me money?",
    detail: "Trace open invoices to their source",
    mode: "analyze" as const,
    prompt: "Who owes me money right now? Show overdue invoices and their source records.",
  },
  {
    icon: "money-out" as const,
    title: "Understand my spending",
    detail: "Review the bills behind this month’s costs",
    mode: "analyze" as const,
    prompt: "Help me understand my spending this month, using my bills and expense records.",
  },
  {
    icon: "tax" as const,
    title: "Get ready for tax",
    detail: "Check your tax profile and missing records",
    mode: "ask" as const,
    prompt:
      "Help me prepare for tax. Check my configured country and tax profile, identify missing information, and show the records I need to review.",
  },
];

/** What Copilot is asked when a document is added: read it and prepare the entry. */
const DOCUMENT_PROMPT = "Read this document and prepare the entry for my review.";

/** The agent profile a document run executes under: it may draft a bill from the
 * document, and every draft waits for a person. */
const DOCUMENT_PROFILE = "agent.ap_specialist";

/** What a person reads when the server could not open the record in context. */
const CONTEXT_REFUSED =
  "Copilot could not open the record you have in context. Remove it from the message to send without it.";

/** One send: the draft by default, or a message the panel itself sends. */
interface SendOptions {
  message?: string;
  mode?: RunMode;
  profile?: string;
  attachmentIds?: string[];
  /** Carry the record in context; a document hand-off does not. */
  withContext?: boolean;
}

type UploadFile = { name: string; mimeType?: string; file?: File };

export interface CopilotPanelProps {
  tenant: string;
  /** The thread to show; `null` is a new chat. */
  conversationId: string | null;
  initialPrompt?: string;
  /** `page` is the full-page Copilot, which carries its own thread heading;
   * `docked` is the shell's side panel, whose header is the dock's. */
  variant: "page" | "docked";
  /** The first message of a new chat was accepted: the host now owns the id. */
  onConversationStarted: (conversationId: string) => void;
  /** The record the person has open, shown as a removable chip and sent with
   * each message as a context reference. */
  context?: RecordRef | null;
  /** The person removed the chip. */
  onRemoveContext?: () => void;
}

/**
 * The Copilot conversation without page chrome: the thread, the composer and
 * the notices around it. The full page (`AskPage`) and the shell's docked panel
 * both host it. The host decides how a thread is identified (the URL on the page,
 * the shell's state when docked) and remounts it, by key, when the workspace or
 * the thread changes, so drafts and run events cannot cross either.
 */
export function CopilotPanel({
  tenant,
  conversationId,
  initialPrompt = "",
  variant,
  onConversationStarted,
  context = null,
  onRemoveContext = () => undefined,
}: CopilotPanelProps): React.JSX.Element {
  const queryClient = useQueryClient();
  const conversation = useCopilotConversation(conversationId);
  const models = useCopilotModels();
  const availableModels = useMemo(
    () => models.data?.models.filter((model) => model.available) ?? [],
    [models.data],
  );
  const connection = copilotConnection(models);
  const sendBlocked = sendBlockedByConnection(connection);
  const [draft, setDraft] = useState(initialPrompt);
  const [mode, setMode] = useState<RunMode>("ask");
  const [modelId, setModelId] = useState("");
  const activeModel =
    availableModels.find((model) => model.model_id === modelId) ??
    availableModels.find((model) => model.auto_default) ??
    availableModels[0] ??
    null;
  const [sendError, setSendError] = useState("");
  const [canRetryMessage, setCanRetryMessage] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [pendingRunId, setPendingRunId] = useState<string | null>(null);
  const [attachments, setAttachments] = useState<
    { id: string; name: string; sizeBytes?: number }[]
  >([]);
  // What each file attached in this session is called, so a sent message can show it.
  const attachmentNames = useRef(new Map<string, { name: string; sizeBytes?: number }>());
  // Records the person chose to reference; sent with the message as context refs.
  const [references, setReferences] = useState<RecordRef[]>([]);
  const [uploading, setUploading] = useState(false);
  const [notice, setNotice] = useState("");
  // Set when a document was added from the menu: the run that reads it executes
  // under this agent profile.
  const [documentProfile, setDocumentProfile] = useState<string | undefined>();
  const book = usePrimaryBook();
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

  const sendNow = async (options: SendOptions = {}): Promise<boolean> => {
    const fromDraft = options.message === undefined;
    const message = (options.message ?? draft).trim();
    if (
      !message ||
      inFlight.current ||
      uploading ||
      running ||
      conversation.isLoading ||
      conversation.error ||
      sendBlocked
    )
      return false;
    inFlight.current = true;
    setSubmitting(true);
    setSendError("");
    setNotice("");
    setCanRetryMessage(false);
    const attachmentIds = options.attachmentIds ?? attachments.map((attachment) => attachment.id);
    const runMode = options.mode ?? mode;
    // A document added from the menu is read under the payables profile, which
    // exists only in Act mode.
    const profile = options.profile ?? (runMode === "act" ? documentProfile : undefined);
    const contextRefs = [
      ...(context && options.withContext !== false ? [contextRefOf(context)] : []),
      ...(options.withContext === false ? [] : references.map(contextRefOf)),
    ].filter(
      (ref, index, all) =>
        all.findIndex((other) => other.kind === ref.kind && other.id === ref.id) === index,
    );
    const signature = JSON.stringify({
      message,
      mode: runMode,
      modelId,
      attachmentIds,
      profile: profile ?? null,
      contextRefs,
    });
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
        if (!stillCurrent()) return false;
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
          mode: runMode,
          ...(modelId ? { model_id: modelId } : {}),
          ...(attachmentIds.length ? { attachment_ids: attachmentIds } : {}),
          ...(contextRefs.length ? { context_refs: contextRefs } : {}),
          ...(profile ? { profile } : {}),
          idempotency_key: idempotencyKey,
        },
        { signal: controller.signal },
      );
      if (!stillCurrent()) return false;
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
                    context_refs: contextRefs,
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
      // What the person typed stays when the panel sent a message of its own.
      if (fromDraft) {
        setAttachments([]);
        setReferences([]);
        setDraft("");
        setDocumentProfile(undefined);
      }
      lastSubmission.current = null;
      if (!conversationId) onConversationStarted(selectedId);
      else inputRef.current?.focus();
      return true;
    } catch (error) {
      if (stillCurrent() && !controller.signal.aborted) {
        const reason = queryError(error);
        setSendError(reason.includes("context not found") ? CONTEXT_REFUSED : reason);
        setCanRetryMessage(true);
      }
      return false;
    } finally {
      inFlight.current = false;
      if (stillCurrent()) setSubmitting(false);
    }
  };

  const attach = async (files: readonly UploadFile[]) => {
    const uploadable = files.filter((file) => file.file);
    if (!uploadable.length || uploading || inFlight.current) return;
    setSendError("");
    setCanRetryMessage(false);
    // Say no before uploading anything the selected model cannot use, so a
    // refused file never reaches the vault.
    const { accepted, refusals } = screenFiles(
      uploadable.map((file) => file.file as File),
      attachments.length,
      activeModel,
    );
    if (refusals.length) setSendError(refusals.join(" "));
    const toUpload = uploadable.filter((file) => accepted.includes(file.file as File));
    if (!toUpload.length) return;
    setUploading(true);
    const results = await Promise.allSettled(
      toUpload.map((file) =>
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
        ? [
            {
              id: result.value.id,
              name: result.value.original_filename ?? result.value.object_key,
              sizeBytes: result.value.size_bytes,
            },
          ]
        : [],
    );
    for (const item of uploaded)
      attachmentNames.current.set(item.id, { name: item.name, sizeBytes: item.sizeBytes });
    setAttachments((previous) => [
      ...previous,
      ...uploaded.filter((item) => !previous.some((existing) => existing.id === item.id)),
    ]);
    const failed = results.find((result) => result.status === "rejected");
    if (failed?.status === "rejected")
      setSendError(
        [...refusals, `Some files could not be attached. ${queryError(failed.reason)}`].join(" "),
      );
    setUploading(false);
  };

  /** Store and register the document as the manual upload does, then hand it to
   * Copilot (requirement 7.7). When the workspace's document trigger takes it (it
   * is subscribed to supplier bills, has budget today, and the extraction the
   * trigger waits for was queued), the document is with Copilot and nothing more
   * starts, so it is never drafted twice. Otherwise an Act-mode run starts at once
   * with the document attached under the payables profile; a run that cannot
   * start, or a workspace whose trigger cannot be read, leaves the document
   * attached and the request drafted for the person to send. */
  const addDocuments = async (files: readonly File[]) => {
    const file = files[0];
    if (!file || uploading || inFlight.current) return;
    setUploading(true);
    setSendError("");
    setNotice("");
    setCanRetryMessage(false);
    try {
      const added = await addDocument(file, book.data ?? null);
      if (!stillCurrent()) return;
      const attachment = {
        id: added.media.id,
        name: added.media.original_filename ?? file.name,
        sizeBytes: added.media.size_bytes,
      };
      attachmentNames.current.set(attachment.id, {
        name: attachment.name,
        sizeBytes: attachment.sizeBytes,
      });
      const trigger = await queryClient
        .fetchQuery({
          queryKey: [...workspaceKeys.copilotCatalogs(tenant), "capabilities"],
          queryFn: ({ signal }) => copilotApi.capabilities({ signal }),
          staleTime: 0,
        })
        .then((report) => report.document_trigger_active ?? null)
        .catch(() => null);
      if (!stillCurrent()) return;
      if (trigger === true && added.queued) {
        setNotice("The document is with Copilot. It will appear in Needs you when it is ready.");
        return;
      }
      const handOver = () => {
        setAttachments((previous) =>
          previous.some((item) => item.id === attachment.id) ? previous : [...previous, attachment],
        );
        setDraft((previous) => (previous.trim() ? previous : DOCUMENT_PROMPT));
        setMode("act");
        setDocumentProfile(DOCUMENT_PROFILE);
        inputRef.current?.focus();
      };
      if (trigger === null) {
        handOver();
        return;
      }
      setUploading(false);
      const started = await sendNow({
        message: DOCUMENT_PROMPT,
        mode: "act",
        profile: DOCUMENT_PROFILE,
        attachmentIds: [attachment.id],
        withContext: false,
      });
      if (!started && stillCurrent()) handOver();
    } catch (error) {
      if (stillCurrent()) setSendError(`The document could not be added. ${queryError(error)}`);
    } finally {
      if (stillCurrent()) setUploading(false);
    }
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
        attachmentNames: attachmentNames.current,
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
      // The instruction an automatic run starts from is not something the person typed.
      const lastUser = [...messages]
        .reverse()
        .find((message) => message.role === "user" && triggerMessageText(message.content) === null);
      if (lastUser) {
        setDraft(messageText(lastUser.content));
        inputRef.current?.focus();
      }
    }
  };

  const noMessages = messages.length === 0 && !running && !submitting;
  const choosePrompt = (prompt: string, selectedMode: RunMode) => {
    setDraft(prompt);
    setMode(selectedMode);
    inputRef.current?.focus();
  };
  const pageWelcome = (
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

  const dockedWelcome = (
    <div className="flex flex-col gap-4 px-4 py-6">
      <div className="flex flex-col gap-1">
        <h2 className="text-xl font-semibold text-text">What can I help with?</h2>
        <p className="text-sm text-text-2">
          Ask about your books, or add a document and I will prepare it for your review.
        </p>
      </div>
      <div role="group" aria-label="Suggested prompts" className="flex flex-col gap-1">
        {PROMPTS.map((prompt) => (
          <SpecButton
            key={prompt.title}
            variant="ghost"
            className="h-auto justify-start py-2 text-left"
            onClick={() => choosePrompt(prompt.prompt, prompt.mode)}
          >
            <span className="flex flex-col items-start">
              <span>{prompt.title}</span>
              <span className="text-xs font-normal text-text-3">{prompt.detail}</span>
            </span>
          </SpecButton>
        ))}
      </div>
    </div>
  );
  const emptyState = variant === "docked" ? dockedWelcome : pageWelcome;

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
                disabled={submitting || running || sendBlocked}
                onClick={() => void sendNow()}
              >
                Try sending again
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
      <CopilotConnectionNotice
        connection={connection}
        retrying={models.isFetching}
        onRetry={() => void models.refetch()}
      />
      {uploading ? (
        <div className="lm-chat-notice" role="status">
          Uploading files…
        </div>
      ) : null}
      {notice ? (
        <div className="lm-chat-notice" role="status">
          {notice}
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
        sendDisabled={sendBlocked}
        sendDisabledReasonId={CONNECTION_NOTICE_ID}
        uploading={uploading}
        stopPending={cancelRun.isPending}
        attachments={attachments}
        onAttach={(files) =>
          void attach(files.map((file) => ({ name: file.name, mimeType: file.type, file })))
        }
        onAddDocument={(files) => void addDocuments(files)}
        context={context}
        onRemoveContext={onRemoveContext}
        references={references}
        onAddReference={(record) =>
          setReferences((previous) =>
            previous.length >= MAX_REFERENCES ||
            previous.some((item) => item.kind === record.kind && item.id === record.id)
              ? previous
              : [...previous, record],
          )
        }
        onRemoveReference={(record) =>
          setReferences((previous) =>
            previous.filter((item) => !(item.kind === record.kind && item.id === record.id)),
          )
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
      {conversationId && variant === "page" ? (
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
