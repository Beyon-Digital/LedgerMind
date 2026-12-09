import { useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { History, LoaderCircle, Settings2, ShieldCheck, SquarePen } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Confirmation,
  ConfirmationActions,
  ConfirmationTitle,
  Marker,
  MarkerContent,
  MarkerIcon,
} from "@finops/ui/ai-elements";
import { Button, IconChip, InlineError, Skeleton } from "@finops/ui/primitives";
import { rawUpload, triggerMessageText } from "@finops/api-client";
import {
  useCancelRun,
  useCopilotConversation,
  useMessageFeedback,
  useCopilotModels,
  useCopilotRun,
  useResolveProposal,
  useRunEvents,
  TERMINAL_RUN_STATUSES,
} from "../../lib/copilot-hooks";
import {
  copilotApi,
  isInsufficientCredits,
  type ConversationDetail,
  type RunMode,
} from "../../lib/copilot-api";
import { navigate } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { activeTenantId } from "../../lib/active-workspace";
import { usePrimaryBook } from "../../lib/finance";
import { queryError } from "../../lib/ui-hooks";
import { contextRefOf, type RecordRef } from "../../app/copilot-record";
import { HeaderAction } from "../../app/HeaderAction";
import { settingsHref } from "../../app/nav";
import { addDocument } from "./addDocument";
import { screenFiles } from "./attachmentRules";
import { CopilotComposer } from "./CopilotComposer";
import { CreditsIndicator } from "./CreditsIndicator";
import { OUT_OF_CREDITS_TEXT } from "./creditWords";
import { DEFAULT_MODE, readMode, saveMode } from "./chatMode";
import { CopilotGreeting, CopilotSuggestions } from "./CopilotWelcome";
import { ProposalEntryCard } from "./ProposalEntry";
import { ProposalSummary } from "./ProposalSummary";
import { MAX_REFERENCES } from "./ReferencePicker";
import { Thread } from "./Thread";
import { messageText, pendingProposalId, toolTitle, toThread } from "./thread-model";
import { useFileDrop } from "./useFileDrop";
import { pendingProposal as proposalOf, useProposalDetails } from "./useProposalDetails";
import {
  CONNECTION_NOTICE_ID,
  CopilotConnectionNotice,
  copilotConnection,
  sendBlockedByConnection,
} from "./CopilotConnectionNotice";

/** What Copilot is asked when a document is added: read it and prepare the entry. */
const DOCUMENT_PROMPT = "Read this document and prepare the entry for my review.";

/** The agent profile a document run executes under: it may draft a bill from the
 * document, and every draft waits for a person. */
const DOCUMENT_PROFILE = "agent.ap_specialist";
/** What an Agent-mode chat runs under unless a document set a desk: the profile
 * that carries the tools Copilot may stage for a person to approve. */
const AGENT_PROFILE = "agent.copilot";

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
  const [mode, setModeState] = useState<RunMode>(
    () => readMode(tenant, conversationId)?.mode ?? DEFAULT_MODE,
  );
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
  // A retry in flight: the answer it replaces is left out of the thread until
  // the new one is stored (or the run ends without one).
  const [retry, setRetry] = useState<{ replaced: string; by: string } | null>(null);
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
  const proposal = useMemo(
    () => (settled ? null : proposalOf(stream.events)),
    [settled, stream.events],
  );
  const proposed = useProposalDetails(
    proposal,
    conversation.data,
    liveRunId,
    () => void conversation.refetch(),
  );

  // A returning chat opens in the mode it was left in.
  const loadedRun = run.data?.run;
  const loadedRunId = loadedRun?.id;
  const loadedMode = loadedRun?.mode;
  useEffect(() => {
    if (!conversationId || !loadedRunId || !loadedMode) return;
    const saved = readMode(tenant, conversationId);
    if (saved?.afterRun === loadedRunId) {
      setModeState(saved.mode);
      return;
    }
    setModeState(loadedMode);
    saveMode(tenant, conversationId, { mode: loadedMode, afterRun: loadedRunId });
  }, [tenant, conversationId, loadedRunId, loadedMode]);
  const setMode = (next: RunMode) => {
    setModeState(next);
    if (conversationId) saveMode(tenant, conversationId, { mode: next, afterRun: liveRunId });
  };
  useEffect(() => {
    if (!settled || !conversationId) return;
    void queryClient.invalidateQueries({
      queryKey: workspaceKeys.copilotConversation(conversationId, tenant),
    });
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotConversations(tenant) });
  }, [settled, conversationId, tenant, queryClient]);

  // What a run used is known when it ends; its answer and the balance follow.
  const sawRunning = useRef(false);
  useEffect(() => {
    if (running) {
      sawRunning.current = true;
      return;
    }
    if (!settled || !sawRunning.current || !liveRunId) return;
    sawRunning.current = false;
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotCredits(tenant) });
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotRun(liveRunId, tenant) });
  }, [running, settled, liveRunId, tenant, queryClient]);
  useEffect(() => {
    if (!retry) return;
    const status = run.data?.run?.id === retry.by ? run.data.run.status : undefined;
    const answered = messages.some(
      (message) => message.run_id === retry.by && message.role === "assistant",
    );
    if (answered || (status && TERMINAL_RUN_STATUSES.has(status) && status !== "completed"))
      setRetry(null);
  }, [retry, run.data, messages]);
  const refreshCredits = () =>
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotCredits(tenant) });
  const feedback = useMessageFeedback(conversationId ?? createdId.current);

  const sendNow = async (options: SendOptions = {}): Promise<boolean> => {
    const fromDraft = options.message === undefined;
    // A document with no message of the person's own is read with a plain instruction.
    const message =
      (options.message ?? draft).trim() ||
      (options.message === undefined && documentProfile && attachments.length > 0
        ? DOCUMENT_PROMPT
        : "");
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
    // A document added from the menu is read under the payables profile; every
    // other Agent-mode run uses the general Copilot profile. Profiles exist only
    // in Act mode.
    const profile =
      options.profile ?? (runMode === "act" ? (documentProfile ?? AGENT_PROFILE) : undefined);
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
      // The composer's own mode stays with the chat, also past a message the
      // panel sent in another one.
      saveMode(tenant, selectedId, {
        mode: options.message === undefined ? runMode : mode,
        afterRun: started.id,
      });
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
        if (isInsufficientCredits(error)) {
          // The draft stays; sending again would be refused the same way.
          setSendError(OUT_OF_CREDITS_TEXT);
          refreshCredits();
        } else {
          const reason = queryError(error);
          setSendError(reason.includes("context not found") ? CONTEXT_REFUSED : reason);
          setCanRetryMessage(true);
        }
      }
      return false;
    } finally {
      inFlight.current = false;
      if (stillCurrent()) setSubmitting(false);
    }
  };

  /** Run the last answer again. The new run streams in like a sent message. */
  const retryReply = async (runId: string) => {
    const threadId = conversationId ?? createdId.current;
    if (
      !threadId ||
      inFlight.current ||
      uploading ||
      running ||
      conversation.isLoading ||
      conversation.error ||
      sendBlocked
    )
      return;
    inFlight.current = true;
    setSubmitting(true);
    setSendError("");
    setNotice("");
    setCanRetryMessage(false);
    const controller = new AbortController();
    requestController.current = controller;
    try {
      const { run: started } = await copilotApi.retryRun(runId, { signal: controller.signal });
      if (!stillCurrent()) return;
      queryClient.setQueryData(workspaceKeys.copilotRun(started.id, tenant), { run: started });
      void queryClient.invalidateQueries({
        queryKey: workspaceKeys.copilotConversation(threadId, tenant),
      });
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotConversations(tenant) });
      saveMode(tenant, threadId, { mode, afterRun: started.id });
      setRetry({ replaced: runId, by: started.id });
      setPendingRunId(started.id);
    } catch (error) {
      if (stillCurrent() && !controller.signal.aborted) {
        if (isInsufficientCredits(error)) {
          setSendError(OUT_OF_CREDITS_TEXT);
          refreshCredits();
        } else {
          setSendError(queryError(error));
        }
      }
    } finally {
      inFlight.current = false;
      if (stillCurrent()) setSubmitting(false);
    }
  };

  const attach = async (files: readonly File[]) => {
    if (!files.length || uploading || inFlight.current) return;
    setSendError("");
    setCanRetryMessage(false);
    // Say no before uploading anything the selected model cannot use, so a
    // refused file never reaches the vault.
    const { accepted, refusals } = screenFiles([...files], attachments.length, activeModel);
    if (refusals.length) setSendError(refusals.join(" "));
    if (!accepted.length) return;
    setUploading(true);
    const results = await Promise.allSettled(
      accepted.map((file) =>
        rawUpload({
          name: file.name,
          contentType: file.type || "application/octet-stream",
          body: file,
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
   * starts, so it is never drafted twice. Otherwise the document is attached in
   * Act mode under the payables profile and left for the person to write their own
   * message about it; with none written, Send uses a plain instruction to read it. */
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
      // The document waits in the composer for the person's own message: nothing
      // is sent, and nothing is written into the box for them.
      setAttachments((previous) =>
        previous.some((item) => item.id === attachment.id) ? previous : [...previous, attachment],
      );
      setMode("act");
      setDocumentProfile(DOCUMENT_PROFILE);
      inputRef.current?.focus();
    } catch (error) {
      if (stillCurrent()) setSendError(`The document could not be added. ${queryError(error)}`);
    } finally {
      if (stillCurrent()) setUploading(false);
    }
  };

  const runCredits = useMemo(
    () => new Map([[run.data?.run?.id ?? "", run.data?.run?.credits_charged]]),
    [run.data],
  );
  const entries = useMemo(
    () =>
      toThread({
        messages,
        liveRunId,
        runStatus: run.data?.run?.status,
        runError: run.data?.run?.error,
        streamEvents: stream.events,
        streamTerminal: stream.terminal,
        running,
        attachmentNames: attachmentNames.current,
        proposals: conversation.data?.proposals,
        // The card with the decision buttons already shows this one.
        hiddenProposalId: pendingProposal,
        runCredits,
      }).filter(
        (entry) => !(retry && entry.kind === "assistant" && entry.runId === retry.replaced),
      ),
    [
      retry,
      runCredits,
      messages,
      liveRunId,
      run.data,
      stream.events,
      stream.terminal,
      running,
      conversation.data?.proposals,
      pendingProposal,
    ],
  );
  const drop = useFileDrop(
    (files) => void attach(files),
    !submitting && !uploading && !conversation.isLoading && !conversation.error,
  );

  /** Put the person's last message back in the box. The instruction an automatic
   * run starts from is not something they typed, so it is never offered. */
  const resendable = [...messages]
    .reverse()
    .find((message) => message.role === "user" && triggerMessageText(message.content) === null);
  const resend = resendable
    ? () => {
        setDraft(messageText(resendable.content));
        inputRef.current?.focus();
      }
    : undefined;

  const empty = messages.length === 0 && !running && !submitting;
  const docked = variant === "docked";
  const choosePrompt = (prompt: string, selectedMode: RunMode) => {
    setDraft(prompt);
    setMode(selectedMode);
    inputRef.current?.focus();
  };

  const threadFooter = running ? (
    <div className="flex flex-col gap-3">
      {pendingProposal && liveRunId ? (
        <Confirmation aria-label="Change waiting for review">
          <ConfirmationTitle>
            <ShieldCheck aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
            {proposed.view?.headline ??
              (proposal ? toolTitle(proposal.tool) : "Change waiting for review")}
          </ConfirmationTitle>
          {proposed.view ? <ProposalSummary view={proposed.view} /> : null}
          {proposed.problem ? <InlineError message={proposed.problem} /> : null}
          <ConfirmationActions>
            <Button
              variant="primary"
              onClick={() => navigate(`/app/ask/proposal?run=${encodeURIComponent(liveRunId)}`)}
            >
              Review proposed change
            </Button>
            <Button
              variant="ghost"
              pending={proposals.reject.isPending}
              onClick={() => proposals.reject.mutate(pendingProposal)}
            >
              Reject
            </Button>
          </ConfirmationActions>
        </Confirmation>
      ) : null}
      {/* The card above already says it waits for a review. */}
      <Marker role="status" className={pendingProposal ? "lm-sr-only" : undefined}>
        {run.data?.run?.status === "awaiting_approval" ? null : (
          <MarkerIcon>
            <LoaderCircle className="motion-spin" />
          </MarkerIcon>
        )}
        <MarkerContent>
          {run.data?.run?.status === "awaiting_approval"
            ? "Waiting for your review"
            : "Copilot is working"}
          {run.data?.run?.model_id ? (
            <span className="text-text-3"> · {run.data.run.model_id}</span>
          ) : null}
        </MarkerContent>
      </Marker>
    </div>
  ) : null;

  const notices = (
    <>
      {run.error ? (
        <InlineError
          message="The response status could not load."
          action={
            <Button size="compact" onClick={() => void run.refetch()}>
              Check status
            </Button>
          }
        />
      ) : null}
      {stream.error && running ? (
        <p role="status" className="text-sm text-text-2">
          Reconnecting to the response.
        </p>
      ) : null}
      {cancelRun.data?.writeInProgress ? (
        <p role="status" className="text-sm text-text-2">
          An approved change is already in progress. Copilot will stop when that change settles.
        </p>
      ) : null}
      {sendError || cancelRun.error || proposals.reject.error ? (
        <div role="alert" className="flex flex-col items-start gap-2 text-sm text-danger">
          <span>{sendError || queryError(cancelRun.error ?? proposals.reject.error)}</span>
          {canRetryMessage ? (
            <Button
              size="compact"
              disabled={submitting || running || sendBlocked}
              onClick={() => void sendNow()}
            >
              Try sending again
            </Button>
          ) : null}
        </div>
      ) : null}
      <CopilotConnectionNotice
        connection={connection}
        retrying={models.isFetching}
        onRetry={() => void models.refetch()}
      />
      {uploading ? (
        <p role="status" className="text-sm text-text-2">
          Uploading files…
        </p>
      ) : null}
      {notice ? (
        <p role="status" className="text-sm text-text-2">
          {notice}
        </p>
      ) : null}
    </>
  );

  const composer = (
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
      documentReady={!!documentProfile && attachments.length > 0}
      sendDisabledReasonId={CONNECTION_NOTICE_ID}
      uploading={uploading}
      stopPending={cancelRun.isPending}
      attachments={attachments}
      onAttach={(files) => void attach(files)}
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
  );

  return (
    <section
      aria-label="Copilot workspace"
      className="font-spec relative flex h-full min-h-0 flex-1 flex-col bg-bg text-text"
      {...drop.props}
    >
      {docked ? null : (
        <PageHeader
          className="px-4"
          title={
            conversationId ? (conversation.data?.conversation.title ?? "Conversation") : "Copilot"
          }
          actions={
            <>
              <CreditsIndicator />
              <HeaderAction icon={History} label="History" href="/app/ask/history" />
              <HeaderAction icon={Settings2} label="AI settings" href={settingsHref("ai")} />
              {conversationId ? (
                <HeaderAction icon={SquarePen} label="New chat" href="/app/ask" />
              ) : null}
            </>
          }
        />
      )}
      {conversation.isLoading && conversationId ? (
        <div role="status" className="mx-auto flex w-full max-w-reading flex-col gap-3 px-4 py-6">
          <span className="lm-sr-only">Loading conversation…</span>
          <Skeleton className="h-10" />
          <Skeleton className="h-16" />
        </div>
      ) : conversation.error ? (
        <div className="mx-auto flex w-full max-w-reading flex-col items-start gap-3 px-4 py-6">
          <IconChip icon="warning" size="lg" tone="muted" />
          <h2 className="text-xl font-semibold">Conversation unavailable</h2>
          <p className="text-sm text-text-2">{queryError(conversation.error)}</p>
          <Button onClick={() => void conversation.refetch()}>Try again</Button>
        </div>
      ) : (
        // The composer keeps one place in the tree, so it is not remounted (and
        // does not lose focus) when the first message turns a greeting into a thread.
        <>
          <div
            className={
              empty
                ? "flex min-h-0 flex-1 flex-col justify-end overflow-y-auto px-4 pb-6"
                : "min-h-0 flex-1"
            }
          >
            {empty ? (
              <CopilotGreeting docked={docked} />
            ) : (
              <Thread
                entries={entries}
                busy={running}
                onResend={resend}
                footer={threadFooter}
                actions={{
                  title: conversation.data?.conversation.title ?? "Copilot answer",
                  conversationId: conversationId ?? createdId.current,
                  feedback: conversation.data?.feedback,
                  onRate: feedback.setRating,
                  onRetry: (runId) => void retryReply(runId),
                  retryDisabled: submitting || sendBlocked,
                }}
                renderProposal={(proposal) => (
                  <ProposalEntryCard
                    proposal={proposal}
                    conversation={conversation.data}
                    refresh={() => void conversation.refetch()}
                  />
                )}
              />
            )}
          </div>
          <div className="mx-auto flex w-full max-w-reading flex-col gap-2 px-4 pb-3">
            {notices}
            {composer}
          </div>
          {empty ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-4 pt-3 pb-6">
              <div className="mx-auto w-full max-w-reading">
                <CopilotSuggestions docked={docked} onChoose={choosePrompt} />
              </div>
            </div>
          ) : null}
        </>
      )}
      {drop.active ? (
        <div className="pointer-events-none absolute inset-2 flex items-center justify-center rounded-lg border border-accent bg-surface text-sm font-medium">
          Drop files to attach
        </div>
      ) : null}
    </section>
  );
}
