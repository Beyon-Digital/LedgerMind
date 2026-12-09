import React, {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { IconName } from "@finops/icons";
import { useFocusEffect, useLocalSearchParams, useRouter } from "expo-router";
import {
  Keyboard,
  KeyboardAvoidingView,
  Platform,
  Pressable,
  ScrollView,
  StyleSheet,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import {
  Button,
  CopilotApprovalCard,
  CopilotComposer,
  CopilotMessage,
  CopilotToolCard,
  EmptyState,
  ListRow,
  NIcon,
  NText,
  Spinner,
  haptic,
  useTheme,
  type ApprovalDecision,
} from "@finops/ui-native";
import { radius } from "@finops/design-tokens";
import {
  contextRefOf,
  recordKindWords,
  triggerMessageText,
  type RecordRef,
} from "@finops/api-client";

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
import { copilotApi } from "../../lib/copilot-api";
import type {
  ContextRef,
  CopilotRunEvent,
  RunMode,
} from "../../lib/copilot-api";
import { workspaceKeys } from "../../lib/query";
import { activeTenantId } from "../../lib/workspace";
import { askRecordFromParams } from "../../lib/ask-context";
import { pickDocument, uploadDocument } from "../../lib/documents";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { messageText, streamedText } from "./stream-text";
import { runErrorText } from "./runError";
import {
  RecoveryActions,
  ReplyActions,
  useMessageFeedback,
} from "./ReplyActions";

/** One event per tool-call phase (started/completed) — collapse onto the
 * call so a tool renders as a single row with its latest status. */
function eventTool(
  event: CopilotRunEvent,
): { key: string; name: string; meta?: string; done: boolean } | null {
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
    typeof data.duration_ms === "number"
      ? `${Math.round(data.duration_ms)}ms`
      : undefined;
  const done = /completed|finished|done|failed|succeeded/i.test(
    event.event_type,
  );
  return { key, name, meta, done };
}

/** Inline markdown for assistant prose — bold/italic/code spans inside a
 * single Text flow (nesting real views inside Text is unreliable on
 * Android). Block syntax is normalised to clean lines first. */
// Plain-object style — assignable to NText's style prop while staying
// spreadable for the heading transform (StyleProp can be array/false).
type MdSpan = {
  text: string;
  style?: {
    fontFamily?: string;
    fontWeight?: "400" | "500" | "600" | "700";
    fontStyle?: "italic" | "normal";
  };
};

function inlineMarkdown(line: string): MdSpan[] {
  const spans: MdSpan[] = [];
  // **bold** / __bold__ / *italic* / _italic_ / `code`
  const re = /(\*\*|__|\*|_|`)(.+?)\1/g;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(line))) {
    if (m.index > last) spans.push({ text: line.slice(last, m.index) });
    const style: MdSpan["style"] =
      m[1] === "`"
        ? {
            fontFamily: Platform.select({ ios: "Menlo", default: "monospace" }),
          }
        : m[1] === "**" || m[1] === "__"
          ? { fontWeight: "700" as const }
          : { fontStyle: "italic" as const };
    spans.push({ text: m[2]!, style });
    last = m.index + m[0].length;
  }
  if (last < line.length) spans.push({ text: line.slice(last) });
  return spans.length ? spans : [{ text: line }];
}

/** LLM markdown → RN-friendly blocks: headings become bold lines, rules
 * become a visual divider, bullets become • — nothing raw leaks. */
function assistantBlocks(
  text: string,
): { kind: "hr" | "text"; spans?: MdSpan[] }[] {
  return text
    .split(/\r?\n/)
    .map((raw) => {
      const line = raw.trimEnd();
      if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line))
        return { kind: "hr" as const };
      // Markdown table separator row (| --- | --- |) — the border, not data.
      if (/^\s*\|?[\s:|-]+\|?\s*$/.test(line) && line.includes("-"))
        return { kind: "hr" as const };
      const heading = line.match(/^\s{0,3}#{1,6}\s+(.*)$/);
      const bullet =
        line.match(/^\s*[-*+]\s+(.*)$/) ?? line.match(/^\s*\d+[.)]\s+(.*)$/);
      // Markdown table row → cells joined on ·; the |---| separator row
      // falls through to the hr rule above.
      const table =
        !heading && /^\s*\|/.test(line)
          ? line
              .replace(/^\s*\|\s*|\s*\|\s*$/g, "")
              .split(/\s*\|\s*/)
              .join("  ·  ")
          : null;
      const body = heading?.[1] ?? bullet?.[1] ?? table ?? line;
      const prefix = heading ? "" : bullet ? "• " : "";
      const spans = inlineMarkdown(prefix + body).map((s) =>
        heading
          ? { ...s, style: { ...s.style, fontWeight: "700" as const } }
          : s,
      );
      return { kind: "text" as const, spans };
    })
    .filter((b) => b.kind === "hr" || b.spans?.some((s) => s.text.trim()));
}

function AssistantBody({ text }: { text: string }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View>
      {assistantBlocks(text).map((block, i) =>
        block.kind === "hr" ? (
          <View
            key={i}
            style={{
              height: StyleSheet.hairlineWidth,
              backgroundColor: colors.borderDefault,
              marginVertical: 6,
            }}
          />
        ) : (
          <NText key={i} selectable variant="body" color={colors.textPrimary}>
            {block.spans!.map((s, j) => (
              <NText
                key={j}
                variant="body"
                color={colors.textPrimary}
                style={s.style}
              >
                {s.text}
              </NText>
            ))}
          </NText>
        ),
      )}
    </View>
  );
}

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

const RESOLVED_PROPOSAL_EVENT =
  /^proposal\.(approved|rejected|expired|executed)/i;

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

const PROMPTS = [
  "What needs my attention today?",
  "Who owes me money right now?",
  "Which bills are waiting on me?",
  "Show payments received this month",
];

/** Run modes per design: ask + analyze are read-only; act may stage a
 * reviewable proposal but never executes inline. */
const RUN_MODES: { id: RunMode; label: string; icon: IconName }[] = [
  { id: "ask", label: "Ask", icon: "message" },
  { id: "analyze", label: "Analyze", icon: "chart" },
  { id: "act", label: "Agent", icon: "sparkles" },
];

/** Agent-mode runs name the general Copilot profile, which carries the tools
 * Copilot may stage for a person to approve; the other modes name none. */
const agentProfile = (mode: RunMode): { profile?: string } =>
  mode === "act" ? { profile: "agent.copilot" } : {};

/** `context_refs` arrives as `unknown` JSON — keep entries with the
 * grounding shape. */
function contextRefsOf(raw: unknown): ContextRef[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (r): r is ContextRef =>
      !!r &&
      typeof r === "object" &&
      typeof (r as ContextRef).kind === "string" &&
      typeof (r as ContextRef).id === "string",
  );
}

/** Retried runs, each pointing at the run that answers in its place. */
type Retries = Record<string, string>;

/** The run now standing in for `runId`: itself, unless it was retried. */
function latestAttempt(retries: Retries, runId: string): string {
  let id = runId;
  while (retries[id]) id = retries[id]!;
  return id;
}

export function CopilotScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const conversations = useCopilotConversations();
  const router = useRouter();
  // Tasks opens the conversation an automatic run lives in with
  // `/ask?conversation=<id>`; a record screen opens Ask on that record with
  // `/ask?context=kind:id&label=...` (requirement 9.4).
  const {
    conversation: requestedConversation,
    context: requestedContext,
    label: requestedLabel,
  } = useLocalSearchParams<{
    conversation?: string;
    context?: string;
    label?: string;
  }>();
  // The record in context: the one the route names until the person removes it.
  // A removal is remembered for that record only, and only until the tab is
  // opened again: opening the same record a second time carries the same route
  // params, so the tab gaining focus is what offers the chip again.
  const routedRecord = useMemo(
    () =>
      askRecordFromParams({ context: requestedContext, label: requestedLabel }),
    [requestedContext, requestedLabel],
  );
  const [removedContext, setRemovedContext] = useState<string | null>(null);
  useFocusEffect(
    useCallback(() => {
      setRemovedContext(null);
    }, []),
  );
  const contextRecord: RecordRef | null =
    routedRecord && removedContext !== `${routedRecord.kind}:${routedRecord.id}`
      ? routedRecord
      : null;
  const [activeId, setActiveId] = useState<string | null>(
    requestedConversation ?? null,
  );
  useEffect(() => {
    if (requestedConversation) setActiveId(requestedConversation);
  }, [requestedConversation]);
  const createConversation = useCreateConversation();
  const [draft, setDraft] = useState("");
  const [sendError, setSendError] = useState("");
  const [pendingRunId, setPendingRunId] = useState<string | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const feedRef = useRef<ScrollView>(null);
  const [attachments, setAttachments] = useState<
    { id: string; name: string }[]
  >([]);
  const [attaching, setAttaching] = useState(false);

  /** AIUX composerAttach — pick + upload, chip shown as context until sent. */
  const attach = async () => {
    const picked = await pickDocument();
    if (!picked) return;
    setAttaching(true);
    setSendError("");
    try {
      const media = await uploadDocument(picked);
      setAttachments((prev) => [...prev, { id: media.id, name: picked.name }]);
    } catch (e) {
      setSendError(e instanceof Error ? e.message : "Upload failed.");
    } finally {
      setAttaching(false);
    }
  };

  const items = useMemo(
    () => conversations.data?.pages.flatMap((p) => p.conversations) ?? [],
    [conversations.data],
  );
  const selectedId = activeId ?? items[0]?.id ?? null;
  const conversation = useCopilotConversation(selectedId);
  const send = useSendMessage(selectedId ?? "");
  const [mode, setMode] = useState<RunMode>("act");

  const messages = useMemo(
    () => conversation.data?.messages ?? [],
    [conversation.data],
  );
  const lastMessageRunId = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (messages[i]?.run_id) return messages[i]!.run_id!;
    }
    return null;
  }, [messages]);
  // A retry stores no new question, so the messages still name the old run
  // until the new answer lands. Remembered here so leaving the chat and coming
  // back still follows the retry.
  const [retries, setRetries] = useState<Retries>({});
  const liveRunId =
    pendingRunId ??
    (lastMessageRunId ? latestAttempt(retries, lastMessageRunId) : null);
  const run = useCopilotRun(liveRunId);
  const stream = useRunEvents(liveRunId);
  const cancelRun = useCancelRun(liveRunId);
  const proposals = useResolveProposal(liveRunId);
  const pendingProposal = pendingProposalId(stream.events);
  /** The decision on this run's proposal, kept on screen as the outcome after
   * the event stream stops listing the proposal as waiting. */
  const [decision, setDecision] = useState<{
    runId: string | null;
    proposalId: string;
    verdict: ApprovalDecision;
  } | null>(null);
  // A later proposal on the same run is a new decision, not the old outcome.
  const decided =
    decision &&
    decision.runId === liveRunId &&
    (!pendingProposal || pendingProposal === decision.proposalId)
      ? decision.verdict
      : undefined;

  const queryClient = useQueryClient();
  const newChat = () => {
    setSendError("");
    createConversation.mutate(undefined, {
      onSuccess: (result) => {
        setActiveId(result.conversation.id);
        setPendingRunId(null);
        setPickerOpen(false);
      },
      onError: (error) => setSendError(queryError(error)),
    });
  };
  const sendNow = (text: string) => {
    const message = text.trim();
    if (!message || send.isPending || createConversation.isPending) return;
    if (retryInFlight.current) return;
    setSendError("");
    setDraft("");
    const attachment_ids = attachments.map((a) => a.id);
    const context_refs = contextRecord ? [contextRefOf(contextRecord)] : [];
    setAttachments([]);
    const t = activeTenantId() ?? "default";
    const deliver = (conversationId: string) =>
      copilotApi
        .startRun(conversationId, {
          message,
          mode,
          ...agentProfile(mode),
          attachment_ids,
          context_refs,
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
        })
        .catch((error) => setSendError(queryError(error)));
    if (selectedId) {
      void send
        .sendMode(message, mode, {
          ...agentProfile(mode),
          attachment_ids,
          context_refs,
        })
        .then(({ run: started }) => setPendingRunId(started.id))
        .catch((error) => setSendError(queryError(error)));
      return;
    }
    // No conversation yet — start one so prompt chips / send work from the
    // empty state instead of silently no-op'ing.
    createConversation.mutate(undefined, {
      onSuccess: (result) => {
        setActiveId(result.conversation.id);
        setPendingRunId(null);
        setPickerOpen(false);
        void deliver(result.conversation.id);
      },
      onError: (error) => setSendError(queryError(error)),
    });
  };

  const [retrying, setRetrying] = useState(false);
  const retryInFlight = useRef(false);
  const openId = useRef(selectedId);
  openId.current = selectedId;
  /** Run the latest answer again. The new run streams in like a sent message. */
  const retry = (runId: string) => {
    const conversationId = selectedId;
    if (!conversationId || retryInFlight.current || send.isPending) return;
    retryInFlight.current = true;
    setRetrying(true);
    setSendError("");
    const t = activeTenantId() ?? "default";
    void copilotApi
      .retryRun(runId)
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
        setRetries((previous) => ({ ...previous, [runId]: started.id }));
        if (openId.current === conversationId) setPendingRunId(started.id);
      })
      .catch((error) => setSendError(queryError(error)))
      .finally(() => {
        retryInFlight.current = false;
        setRetrying(false);
      });
  };

  // Keyed off liveRunId — a fresh conversation must not inherit the
  // previous run's tool rows while the stream state resets. Events arrive
  // per tool-call phase; collapse onto the call so each tool renders once.
  const toolEvents = useMemo(() => {
    const byCall = new Map<
      string,
      { name: string; meta?: string; done: boolean }
    >();
    for (const tool of (liveRunId ? stream.events : []).map(eventTool)) {
      if (!tool) continue;
      byCall.set(tool.key, {
        name: tool.name,
        meta: tool.meta ?? byCall.get(tool.key)?.meta,
        done: tool.done,
      });
    }
    return [...byCall.values()];
  }, [liveRunId, stream.events]);
  const settled =
    stream.terminal ||
    !!(run.data?.run?.status && TERMINAL_RUN_STATUSES.has(run.data.run.status));
  // The durable assistant message lands via the conversation query — pull it
  // the moment the run settles instead of leaving the stream's last frame.
  // Edge-to-edge Android does not shrink the window for the IME — pad the
  // column by the real overlap ourselves. (RN's KeyboardAvoidingView
  // mis-measures inside the native tab container: neither "height" nor
  // "padding" lifted the composer on the emulator.) Measure the column's
  // absolute bottom against the keyboard top so the composer lands flush —
  // padding by the raw keyboard height over-lifts by the tab bar + nav
  // insets already excluded from the layout.
  const chatColumnRef = useRef<View>(null);
  const [kbPad, setKbPad] = useState(0);
  useEffect(() => {
    if (Platform.OS !== "android") return;
    const show = Keyboard.addListener("keyboardDidShow", (event) => {
      const kbTop = event.endCoordinates.screenY;
      chatColumnRef.current?.measureInWindow((_x, y, _w, h) => {
        setKbPad(Math.max(0, y + h - kbTop));
      });
    });
    const hide = Keyboard.addListener("keyboardDidHide", () => setKbPad(0));
    return () => {
      show.remove();
      hide.remove();
    };
  }, []);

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
  const running = !!liveRunId && !settled;
  // A light tap when a run the person watched finishes well. A run that was
  // already finished when the screen opened stays quiet.
  const watchedRun = useRef<string | null>(null);
  useEffect(() => {
    if (running) watchedRun.current = liveRunId;
  }, [running, liveRunId]);
  const runStatus = run.data?.run?.status;
  useEffect(() => {
    if (!settled || !liveRunId || watchedRun.current !== liveRunId) return;
    if (runStatus === "completed") {
      watchedRun.current = null;
      haptic.light();
    } else if (runStatus === "failed" || runStatus === "cancelled") {
      watchedRun.current = null;
    }
  }, [settled, liveRunId, runStatus]);
  const busy = send.isPending || running;
  const streamText = streamedText(stream.events);

  const activeTitle =
    items.find((i) => i.id === selectedId)?.title ?? "New conversation";
  const cancelled = run.data?.run?.status === "cancelled";
  const failed = run.data?.run?.status === "failed";

  const rateMessage = useMessageFeedback(selectedId);
  const answers = messages.filter(
    (m) => m.role === "assistant" && messageText(m.content),
  );
  const answeredRuns = new Set(answers.map((m) => m.run_id));
  /** A retried answer stays out of the thread while its replacement runs and
   * once that is stored. It comes back if the retry ends with nothing. */
  const isReplaced = (runId: string | null): boolean => {
    let next = runId ? retries[runId] : undefined;
    while (next) {
      if (answeredRuns.has(next)) return true;
      if (next === liveRunId) return !failed && !cancelled;
      next = retries[next];
    }
    return false;
  };
  const lastAnswerId = answers[answers.length - 1]?.id;
  // The server retries chat questions only, never a run it started itself.
  const retryableRunId =
    liveRunId &&
    !messages.some(
      (m) => m.run_id === liveRunId && triggerMessageText(m.content),
    )
      ? liveRunId
      : null;
  const retryDisabled = retrying || busy || createConversation.isPending;

  return (
    <ScreenShell
      route="/ask"
      title="Copilot"
      scroll={false}
      headerAction={{
        icon: "sparkles",
        label: "AI settings",
        onPress: () => router.push("/ask/settings" as never),
      }}
    >
      <View style={{ flexDirection: "row", gap: 10 }}>
        <Button
          size="sm"
          variant="secondary"
          icon="message"
          oneLine
          onPress={() => setPickerOpen(true)}
          style={{ flex: 1 }}
        >
          {activeTitle}
        </Button>
        <Button
          size="sm"
          icon="plus"
          onPress={newChat}
          loading={createConversation.isPending}
        >
          New
        </Button>
      </View>
      <KeyboardAvoidingView
        style={{ flex: 1 }}
        behavior="padding"
        enabled={Platform.OS === "ios"}
        keyboardVerticalOffset={insets.top + 52}
      >
        <View
          ref={chatColumnRef}
          style={{
            flex: 1,
            paddingBottom: Platform.OS === "android" ? kbPad : 0,
          }}
        >
          <ScrollView
            ref={feedRef}
            style={{ flex: 1 }}
            contentContainerStyle={{ gap: 8, paddingBottom: 8 }}
            showsVerticalScrollIndicator={false}
            // Chat contract: the newest bubble/tool row/“Working…” indicator is
            // always what you see — no dead air below the fold mid-run.
            onContentSizeChange={() =>
              feedRef.current?.scrollToEnd({ animated: true })
            }
          >
            {!selectedId ? (
              <EmptyState
                illustration="ask"
                title="A clearer picture of your business"
                body="Ask a question about your money, explore a document, or prepare a next step. You review and approve every financial action."
                action={
                  <Button
                    size="sm"
                    onPress={newChat}
                    loading={createConversation.isPending}
                  >
                    New conversation
                  </Button>
                }
              />
            ) : null}
            {selectedId &&
            !conversation.isLoading &&
            !conversation.error &&
            messages.length === 0 &&
            !liveRunId ? (
              <EmptyState
                icon="sparkles"
                title="Nothing here yet"
                body="Ask about your ledger, documents, and reports — every write waits for your approval."
              />
            ) : null}
            {selectedId && conversation.isLoading ? <Spinner /> : null}
            {selectedId && conversation.error ? (
              <EmptyState
                icon="warning"
                title="Conversation unavailable"
                body={queryError(conversation.error)}
              />
            ) : null}
            {messages.map((message) => {
              // A run the platform started opens with a fixed instruction the
              // person never typed: say what started it, not their "words".
              const started = triggerMessageText(message.content);
              if (started) {
                return (
                  <NText
                    key={message.id}
                    variant="small"
                    color={colors.textSecondary}
                    style={{ textAlign: "center" }}
                  >
                    {started}
                  </NText>
                );
              }
              if (message.role === "assistant" && isReplaced(message.run_id))
                return null;
              const text = messageText(message.content);
              const role = message.role === "user" ? "user" : "assistant";
              const refs =
                role === "assistant" ? contextRefsOf(message.context_refs) : [];
              // Persisted tool/phase rows carry non-text content — nothing to
              // render (they live on the event stream instead); an empty "—"
              // bubble per row reads as a ghost column on multi-tool runs.
              if (!text && refs.length === 0) return null;
              return (
                <View key={message.id}>
                  {role === "assistant" && text ? (
                    <CopilotMessage role={role}>
                      <AssistantBody text={text} />
                    </CopilotMessage>
                  ) : (
                    <CopilotMessage role={role}>{text || "—"}</CopilotMessage>
                  )}
                  {refs.length > 0 ? (
                    <View
                      style={{
                        flexDirection: "row",
                        flexWrap: "wrap",
                        gap: 6,
                        marginTop: 4,
                      }}
                    >
                      {refs.map((ref) => (
                        <View
                          key={`${ref.kind}:${ref.id}`}
                          style={{
                            borderRadius: 999,
                            paddingHorizontal: 10,
                            paddingVertical: 3,
                            backgroundColor: colors.surfaceSecondary,
                            borderWidth: 1,
                            borderColor: colors.borderDefault,
                          }}
                        >
                          <NText variant="caption" color={colors.textSecondary}>
                            {ref.label ?? `${ref.kind} ${ref.id.slice(0, 8)}`}
                          </NText>
                        </View>
                      ))}
                    </View>
                  ) : null}
                  {message.role === "assistant" && text ? (
                    <ReplyActions
                      text={text}
                      title={activeTitle}
                      rating={
                        conversation.data?.feedback?.[message.id]?.rating ??
                        null
                      }
                      onRate={(rating) => rateMessage(message.id, rating)}
                      onRetry={
                        run.data?.run?.status === "completed" &&
                        message.id === lastAnswerId &&
                        message.run_id === retryableRunId
                          ? () => retry(retryableRunId!)
                          : undefined
                      }
                      retryDisabled={retryDisabled}
                    />
                  ) : null}
                </View>
              );
            })}
            {toolEvents.map((tool, i) => {
              const done = tool.done || stream.terminal;
              return (
                <CopilotToolCard
                  key={`${liveRunId}-${i}`}
                  name={tool.name}
                  meta={tool.meta}
                  status={{
                    label: done ? "Done" : "Running",
                    tone: done ? "success" : "info",
                  }}
                />
              );
            })}
            {busy && streamText ? (
              <CopilotMessage role="assistant">{`${streamText}▍`}</CopilotMessage>
            ) : null}
            {busy ? (
              <View
                style={{ flexDirection: "row", alignItems: "center", gap: 10 }}
              >
                <NText
                  variant="caption"
                  color={colors.textTertiary}
                  style={{ flex: 1 }}
                >
                  {mode === "act"
                    ? "Working — a proposal may need your approval…"
                    : "Working…"}
                </NText>
                {liveRunId ? (
                  <Pressable
                    onPress={() => cancelRun.mutate()}
                    disabled={cancelRun.isPending}
                  >
                    <NText variant="smallMedium" color={colors.accentStrong}>
                      {cancelRun.isPending ? "Cancelling…" : "Stop"}
                    </NText>
                  </Pressable>
                ) : null}
              </View>
            ) : null}
            {cancelled ? (
              <CopilotMessage role="assistant">
                Stopped before it changed anything — nothing was posted.
              </CopilotMessage>
            ) : null}
            {failed ? (
              <CopilotMessage role="assistant">
                {`Copilot couldn't finish this run — ${runErrorText(run.data?.run?.error)}`}
              </CopilotMessage>
            ) : null}
            {(failed || cancelled) && retryableRunId ? (
              <RecoveryActions
                onRetry={() => retry(retryableRunId)}
                disabled={retryDisabled}
              />
            ) : null}
            {stream.error ? (
              <EmptyState
                icon="refresh"
                title="Live updates paused"
                body="The event stream dropped; results still appear once the run settles."
              />
            ) : null}
            {pendingProposal || decided ? (
              <CopilotApprovalCard
                title="Proposed write"
                detail="Copilot staged a change. Review it — nothing posts until you approve."
                approving={proposals.approve.isPending}
                rejecting={proposals.reject.isPending}
                decided={decided}
                onApprove={() =>
                  proposals.approve.mutate(pendingProposal!, {
                    onSuccess: () => {
                      haptic.success();
                      setDecision({
                        runId: liveRunId,
                        proposalId: pendingProposal!,
                        verdict: "approved",
                      });
                    },
                  })
                }
                onReject={() =>
                  proposals.reject.mutate(pendingProposal!, {
                    onSuccess: () => {
                      haptic.light();
                      setDecision({
                        runId: liveRunId,
                        proposalId: pendingProposal!,
                        verdict: "rejected",
                      });
                    },
                  })
                }
              />
            ) : null}
          </ScrollView>
          {sendError ? (
            <NText variant="caption" color={colors.dangerDefault}>
              {sendError}
            </NText>
          ) : null}
          {contextRecord ? (
            <View
              style={{
                flexDirection: "row",
                flexWrap: "wrap",
                gap: 6,
                marginBottom: 8,
              }}
            >
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={`Remove ${contextRecord.label} from this question`}
                onPress={() =>
                  setRemovedContext(`${contextRecord.kind}:${contextRecord.id}`)
                }
                style={{
                  flexDirection: "row",
                  alignItems: "center",
                  gap: 5,
                  minHeight: 32,
                  borderRadius: radius.control,
                  paddingHorizontal: 12,
                  paddingVertical: 4,
                  backgroundColor: colors.surfaceSecondary,
                  borderWidth: 1,
                  borderColor: colors.borderDefault,
                }}
              >
                <NText variant="caption" color={colors.textSecondary}>
                  {`${recordKindWords(contextRecord.kind)}: ${contextRecord.label}`}
                </NText>
                <NText variant="caption" color={colors.textTertiary}>
                  ×
                </NText>
              </Pressable>
            </View>
          ) : null}
          {attachments.length > 0 ? (
            <View
              style={{
                flexDirection: "row",
                flexWrap: "wrap",
                gap: 6,
                marginBottom: 8,
              }}
            >
              {attachments.map((a) => (
                <Pressable
                  key={a.id}
                  accessibilityRole="button"
                  accessibilityLabel={`Remove ${a.name}`}
                  onPress={() =>
                    setAttachments((prev) => prev.filter((x) => x.id !== a.id))
                  }
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    gap: 5,
                    borderRadius: 999,
                    paddingHorizontal: 10,
                    paddingVertical: 4,
                    backgroundColor: colors.surfaceSecondary,
                    borderWidth: 1,
                    borderColor: colors.borderDefault,
                  }}
                >
                  <NText variant="caption" color={colors.textSecondary}>
                    {a.name}
                  </NText>
                  <NText variant="caption" color={colors.textTertiary}>
                    ×
                  </NText>
                </Pressable>
              ))}
            </View>
          ) : null}
          <View
            accessibilityRole="radiogroup"
            style={{ flexDirection: "row", gap: 6, marginBottom: 8 }}
          >
            {RUN_MODES.map((m) => {
              const active = mode === m.id;
              return (
                <Pressable
                  key={m.id}
                  onPress={() => setMode(m.id)}
                  accessibilityRole="radio"
                  accessibilityState={{ selected: active }}
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    gap: 6,
                    borderRadius: 999,
                    paddingHorizontal: 12,
                    paddingVertical: 4,
                    backgroundColor: active
                      ? colors.accentDefault
                      : colors.surfaceSecondary,
                  }}
                >
                  <NIcon
                    name={m.icon}
                    size={14}
                    color={active ? colors.textInverse : colors.textSecondary}
                  />
                  <NText
                    variant="smallMedium"
                    color={active ? colors.textInverse : colors.textSecondary}
                  >
                    {m.label}
                  </NText>
                </Pressable>
              );
            })}
          </View>
          <CopilotComposer
            value={draft}
            onChange={setDraft}
            onSend={() => sendNow(draft)}
            onAttach={() => void attach()}
            attaching={attaching}
            onPrompt={sendNow}
            sending={send.isPending}
            disabled={createConversation.isPending}
            placeholder={
              selectedId
                ? "Message Copilot…"
                : "Ask anything — we'll start a conversation"
            }
            prompts={PROMPTS}
          />
        </View>
      </KeyboardAvoidingView>
      <Sheet
        open={pickerOpen}
        title="Conversations"
        onClose={() => setPickerOpen(false)}
      >
        <Button
          size="sm"
          icon="plus"
          onPress={newChat}
          loading={createConversation.isPending}
        >
          New conversation
        </Button>
        <View style={{ marginTop: 10 }}>
          {items.map((item) => (
            <ListRow
              key={item.id}
              icon="message"
              title={item.title ?? "Conversation"}
              subtitle={
                item.updated_at ? shortDate(item.updated_at) : undefined
              }
              status={
                item.id === selectedId
                  ? { label: "Open", tone: "accent" }
                  : undefined
              }
              onPress={() => {
                setActiveId(item.id);
                setPendingRunId(null);
                setPickerOpen(false);
              }}
            />
          ))}
          {conversations.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void conversations.fetchNextPage()}
              style={{ alignSelf: "center", marginTop: 6 }}
            >
              Load older
            </Button>
          ) : null}
        </View>
      </Sheet>
    </ScreenShell>
  );
}
