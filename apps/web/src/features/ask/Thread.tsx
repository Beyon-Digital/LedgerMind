//! The conversation, drawn with AI Elements: the person's message in a block, the
//! reply as plain prose, tool calls as closed one-line steps.

import type { KeyboardEvent } from "react";
import { CircleAlert, CircleStop, FileText, Pencil, RotateCcw, Sparkle } from "@finops/ui/icons";
import {
  Attachment,
  AttachmentDescription,
  AttachmentGroup,
  AttachmentMedia,
  AttachmentTitle,
  Bubble,
  BubbleContent,
  Markdown,
  Marker,
  MarkerContent,
  MarkerIcon,
  Message,
  MessageContent,
  MessageFooter,
  MessageScroller,
  MessageScrollerButton,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerProvider,
  MessageScrollerViewport,
  Trace,
  TraceCollapsible,
  TraceCollapsibleContent,
  TraceCollapsibleTrigger,
  TraceDescription,
  TraceIcon,
  TraceTitle,
} from "@finops/ui/ai-elements";
import { Button } from "@finops/ui/primitives";

import { formatBytes } from "./attachmentRules";
import type { CopilotProposal, FeedbackRating, MessageFeedback } from "../../lib/copilot-api";
import { creditsCaption } from "./creditWords";
import { ICON_BUTTON, ReplyActions } from "./ReplyActions";
import { ReportBlock } from "./ReportBlock";
import type { ThreadEntry, ThreadStep } from "./thread-model";

function Step({ step }: { step: ThreadStep }): React.JSX.Element {
  return (
    <>
      <TraceCollapsible>
        <TraceCollapsibleTrigger>
          <TraceIcon status={step.status} />
          <TraceTitle>{step.title}</TraceTitle>
          <TraceDescription>{step.statusWords}</TraceDescription>
        </TraceCollapsibleTrigger>
        <TraceCollapsibleContent>
          {step.note ? <span>{step.note}</span> : null}
          <span className="break-all font-medium">{step.operation}</span>
          {step.duration ? <span>Took {step.duration}</span> : null}
        </TraceCollapsibleContent>
      </TraceCollapsible>
      {step.view ? <ReportBlock view={step.view} /> : null}
    </>
  );
}

/** A failed or stopped reply, in words. A provider's raw payload is kept, but
 * closed: no raw data on screen unless asked for. */
function Outcome({ failed, text }: { failed: boolean; text: string }): React.JSX.Element {
  const at = text.indexOf("{");
  const summary =
    at < 0
      ? text
      : text
          .slice(0, at)
          .replace(/\s*with message:\s*$/i, "")
          .trim();
  return (
    <>
      <Marker className={failed ? "items-start text-danger" : "items-start"}>
        <MarkerIcon className="mt-px">{failed ? <CircleAlert /> : <CircleStop />}</MarkerIcon>
        <MarkerContent>{summary}</MarkerContent>
      </Marker>
      {at < 0 ? null : (
        <TraceCollapsible>
          <TraceCollapsibleTrigger>
            <TraceTitle>Technical details</TraceTitle>
          </TraceCollapsibleTrigger>
          <TraceCollapsibleContent>
            <span className="break-all">{text.slice(at)}</span>
          </TraceCollapsibleContent>
        </TraceCollapsible>
      )}
    </>
  );
}

const WHO = {
  system: "System",
  proposal: "Proposal",
  user: "You",
  assistant: "Assistant",
} as const;

/** What the host lends the row of actions under each finished answer. */
export interface ReplyActionsConfig {
  /** Names the share sheet; also the link a copied share ends with. */
  title: string;
  conversationId: string | null;
  /** The caller's ratings, by message id. */
  feedback?: Record<string, MessageFeedback>;
  /** Save (`up`/`down`) or clear (`null`) a rating; rejects when it fails. The
   * rating buttons are drawn only when this is given. */
  onRate?: (messageId: string, rating: FeedbackRating | null, comment?: string) => Promise<void>;
  /** Run the last answer again. Offered on the last answer only, and only when
   * nothing is running. */
  onRetry?: (runId: string) => void;
  retryDisabled?: boolean;
}

function Entry({
  entry,
  onResend,
  renderProposal,
  actions,
  latest,
  busy,
}: {
  entry: ThreadEntry;
  onResend?: () => void;
  renderProposal?: (proposal: CopilotProposal) => React.ReactNode;
  actions?: ReplyActionsConfig;
  /** This is the thread's last answer. */
  latest: boolean;
  /** A run is going. */
  busy: boolean;
}): React.JSX.Element {
  const state = entry.kind === "assistant" ? entry.state : "complete";
  // Only the last answer can be run again, whether it finished, failed or was stopped.
  const runId = entry.kind === "assistant" ? entry.runId : undefined;
  const retry =
    latest && !busy && runId && actions?.onRetry ? () => actions.onRetry?.(runId) : undefined;
  const resend = state === "failed" ? onResend : undefined;
  return (
    <article
      aria-label={`${WHO[entry.kind]} message, ${state}`}
      tabIndex={-1}
      className="min-w-0 rounded-md"
      data-slot="entry"
    >
      {entry.kind === "proposal" ? (
        renderProposal?.(entry.proposal)
      ) : entry.kind === "system" ? (
        <Marker>
          <MarkerIcon>
            <Sparkle />
          </MarkerIcon>
          <MarkerContent>{entry.text}</MarkerContent>
        </Marker>
      ) : entry.kind === "user" ? (
        <Message align="end">
          <MessageContent>
            {entry.files.length > 0 ? (
              <AttachmentGroup className="justify-end">
                {entry.files.map((file) => (
                  <Attachment key={file.id} className="pr-3">
                    <AttachmentMedia>
                      <FileText />
                    </AttachmentMedia>
                    <AttachmentTitle>{file.name}</AttachmentTitle>
                    {file.sizeBytes ? (
                      <AttachmentDescription>{formatBytes(file.sizeBytes)}</AttachmentDescription>
                    ) : null}
                  </Attachment>
                ))}
              </AttachmentGroup>
            ) : null}
            {entry.text ? (
              <Bubble>
                <BubbleContent className="whitespace-pre-wrap">{entry.text}</BubbleContent>
              </Bubble>
            ) : null}
            {entry.referenced ? (
              <MessageFooter>Referenced: {entry.referenced}</MessageFooter>
            ) : null}
          </MessageContent>
        </Message>
      ) : (
        <Message>
          <MessageContent>
            {entry.steps.length > 0 ? (
              <Trace>
                {entry.steps.map((step) => (
                  <Step key={step.id} step={step} />
                ))}
              </Trace>
            ) : null}
            {entry.state === "stopped" || entry.state === "failed" ? (
              <Outcome failed={entry.state === "failed"} text={entry.text} />
            ) : entry.text ? (
              <Bubble variant="ghost">
                <BubbleContent>
                  <Markdown>{entry.text}</Markdown>
                  {entry.state === "streaming" ? (
                    <span data-slot="stream-caret" aria-hidden="true" />
                  ) : null}
                </BubbleContent>
              </Bubble>
            ) : null}
            {entry.sources.length > 0 ? (
              <MessageFooter>Sources: {entry.sources.join(", ")}</MessageFooter>
            ) : null}
            {(entry.state === "failed" || entry.state === "stopped") && (retry || resend) ? (
              <div className="flex items-center gap-1">
                {retry ? (
                  <Button
                    variant="ghost"
                    size="icon"
                    className={ICON_BUTTON}
                    aria-label="Retry"
                    title="Retry"
                    disabled={actions?.retryDisabled}
                    onClick={retry}
                  >
                    <RotateCcw aria-hidden="true" />
                  </Button>
                ) : null}
                {resend ? (
                  <Button
                    variant="ghost"
                    size="icon"
                    className={ICON_BUTTON}
                    aria-label="Edit and resend"
                    title="Edit and resend"
                    onClick={resend}
                  >
                    <Pencil aria-hidden="true" />
                  </Button>
                ) : null}
              </div>
            ) : null}
            {entry.state === "complete" && entry.text ? (
              <>
                <ReplyActions
                  text={entry.text}
                  messageId={entry.messageId}
                  title={actions?.title ?? "Copilot answer"}
                  conversationId={actions?.conversationId ?? null}
                  rating={
                    entry.messageId ? (actions?.feedback?.[entry.messageId]?.rating ?? null) : null
                  }
                  onRate={actions?.onRate}
                  onRetry={retry}
                  retryDisabled={actions?.retryDisabled}
                  latest={latest}
                />
                {creditsCaption(entry.credits) ? (
                  <MessageFooter className="tabular-nums">
                    {creditsCaption(entry.credits)}
                  </MessageFooter>
                ) : null}
              </>
            ) : null}
          </MessageContent>
        </Message>
      )}
    </article>
  );
}

/** PageUp and PageDown step between messages; Home and End jump to the first and
 * last (the ARIA feed pattern). */
function moveBetweenMessages(event: KeyboardEvent<HTMLDivElement>): void {
  if (!["PageUp", "PageDown", "Home", "End"].includes(event.key)) return;
  if ((event.target as HTMLElement).closest("input, textarea, select")) return;
  const articles = Array.from(
    event.currentTarget.querySelectorAll<HTMLElement>('[data-slot="entry"]'),
  );
  if (articles.length === 0) return;
  const current = articles.findIndex((article) => article === document.activeElement);
  const next =
    event.key === "Home"
      ? 0
      : event.key === "End"
        ? articles.length - 1
        : event.key === "PageDown"
          ? current + 1
          : current - 1;
  event.preventDefault();
  event.stopPropagation();
  articles[Math.min(Math.max(next, 0), articles.length - 1)]?.focus();
}

export function Thread({
  entries,
  busy,
  onResend,
  footer,
  renderProposal,
  actions,
}: {
  entries: ThreadEntry[];
  busy: boolean;
  /** How a kept proposal is drawn; the host has what its words are read from. */
  renderProposal?: (proposal: CopilotProposal) => React.ReactNode;
  /** Offered on a failed reply: put the person's last message back in the box. */
  onResend?: () => void;
  /** What follows the last message: a waiting confirmation, the progress line. */
  footer?: React.ReactNode;
  /** The row under each finished answer: copy and share always, rating and
   * retry when the host gives their handlers. */
  actions?: ReplyActionsConfig;
}): React.JSX.Element {
  const lastId = entries[entries.length - 1]?.id;
  const lastAnswerId = [...entries].reverse().find((entry) => entry.kind === "assistant")?.id;
  return (
    <MessageScrollerProvider autoScroll defaultScrollPosition="end">
      <MessageScroller>
        <MessageScrollerViewport>
          <MessageScrollerContent
            role="feed"
            aria-label="Conversation"
            aria-busy={busy}
            onKeyDown={moveBetweenMessages}
            className="mx-auto w-full max-w-reading px-4 py-6"
          >
            {entries.map((entry) => (
              <MessageScrollerItem key={entry.id} messageId={entry.id}>
                <Entry
                  entry={entry}
                  onResend={entry.id === lastId ? onResend : undefined}
                  renderProposal={renderProposal}
                  actions={actions}
                  latest={entry.id === lastAnswerId}
                  busy={busy}
                />
              </MessageScrollerItem>
            ))}
            {footer ? (
              <MessageScrollerItem messageId="thread-footer">{footer}</MessageScrollerItem>
            ) : null}
          </MessageScrollerContent>
        </MessageScrollerViewport>
        <MessageScrollerButton />
      </MessageScroller>
    </MessageScrollerProvider>
  );
}
