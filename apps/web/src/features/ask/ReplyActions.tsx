//! The quiet icon row under a finished answer: copy, rate, share, retry. It is
//! always in view under the latest answer; earlier ones show it on hover or focus
//! (always on a touch screen). Copied is the icon turning into
//! a check; a rating is pressed and filled, never colour alone.

import { useEffect, useId, useRef, useState } from "react";
import { Check, Copy, RotateCcw, Share2, ThumbsDown, ThumbsUp } from "@finops/ui/icons";
import {
  Button,
  Label,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Textarea,
} from "@finops/ui/primitives";

import { FEEDBACK_COMMENT_MAX, type FeedbackRating } from "../../lib/copilot-api";
import { copyText } from "./clipboard";

/** 36px on a desktop, 44px on a touch screen. */
export const ICON_BUTTON = "size-9 pointer-coarse:size-11";

export interface ReplyActionsProps {
  /** The answer, as the markdown it was written in. */
  text: string;
  /** The stored message. Without it the rating cannot be saved yet. */
  messageId?: string;
  /** Names the share sheet. */
  title: string;
  /** The thread's id, for the link a copied share ends with. */
  conversationId: string | null;
  /** The saved rating. */
  rating?: FeedbackRating | null;
  /** Save (`up`/`down`) or clear (`null`) the rating; rejects when it fails. When
   * it is left out, the rating buttons are not drawn. */
  onRate?: (messageId: string, rating: FeedbackRating | null, comment?: string) => Promise<void>;
  /** Present only where this answer may be retried. */
  onRetry?: () => void;
  retryDisabled?: boolean;
  /** The thread's latest answer: the row does not wait for a pointer. */
  latest?: boolean;
}

type Copied = "copy" | "share";

export function ReplyActions({
  text,
  messageId,
  title,
  conversationId,
  rating = null,
  onRate,
  onRetry,
  retryDisabled = false,
  latest = false,
}: ReplyActionsProps): React.JSX.Element {
  const [copied, setCopied] = useState<Copied | null>(null);
  const [pending, setPending] = useState<{ rating: FeedbackRating | null } | null>(null);
  const [problem, setProblem] = useState("");
  const [open, setOpen] = useState(false);
  const [comment, setComment] = useState("");
  const commentId = useId();
  const timer = useRef<number | undefined>(undefined);
  const saving = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      window.clearTimeout(timer.current);
    };
  }, []);

  const flash = (which: Copied) => {
    setCopied(which);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setCopied(null), 1500);
  };

  const copy = async () => {
    if (await copyText(text)) flash("copy");
  };

  const share = async () => {
    if (typeof navigator.share === "function") {
      try {
        await navigator.share({ title, text });
        return;
      } catch (error) {
        // Closing the sheet is a choice, not a failure.
        if (error instanceof DOMException && error.name === "AbortError") return;
      }
    }
    const link = conversationId
      ? `${window.location.origin}/app/ask?conversation=${encodeURIComponent(conversationId)}`
      : "";
    if (await copyText(link ? `${text}\n\n${link}` : text)) flash("share");
  };

  /** The button answers at once; a refusal puts it back. */
  const rate = async (next: FeedbackRating | null, note?: string) => {
    if (!onRate || !messageId || saving.current) return;
    saving.current = true;
    setProblem("");
    setPending({ rating: next });
    try {
      await onRate(messageId, next, note);
    } catch {
      if (mounted.current)
        setProblem(next === null ? "Couldn't clear your rating." : "Couldn't save your rating.");
    } finally {
      saving.current = false;
      if (mounted.current) setPending(null);
    }
  };

  const shown = pending ? pending.rating : rating;
  const canRate = !!onRate && !!messageId;

  return (
    <div
      role="group"
      aria-label="Reply actions"
      data-slot="reply-actions"
      data-open={open || problem ? "" : undefined}
      data-latest={latest ? "" : undefined}
      className="flex flex-wrap items-center gap-1 opacity-0 transition-opacity duration-150 ease-out group-hover/message:opacity-100 group-focus-within/message:opacity-100 pointer-coarse:opacity-100 data-[open]:opacity-100 data-[latest]:opacity-100 motion-reduce:transition-none"
    >
      <Button
        variant="ghost"
        size="icon"
        className={ICON_BUTTON}
        aria-label={copied === "copy" ? "Copied" : "Copy reply"}
        title={copied === "copy" ? "Copied" : "Copy reply"}
        onClick={() => void copy()}
      >
        {copied === "copy" ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
      </Button>
      {onRate ? (
        <>
          <Button
            variant="ghost"
            size="icon"
            className={ICON_BUTTON}
            aria-label="Good reply"
            title="Good reply"
            aria-pressed={shown === "up"}
            disabled={!canRate}
            onClick={() => void rate(shown === "up" ? null : "up")}
          >
            <ThumbsUp aria-hidden="true" className={shown === "up" ? "fill-current" : undefined} />
          </Button>
          <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                className={ICON_BUTTON}
                aria-label="Bad reply"
                title="Bad reply"
                aria-pressed={shown === "down"}
                disabled={!canRate}
                onClick={(event) => {
                  // A rating that is already down is cleared, not asked about again.
                  if (shown !== "down") return;
                  event.preventDefault();
                  void rate(null);
                }}
              >
                <ThumbsDown
                  aria-hidden="true"
                  className={shown === "down" ? "fill-current" : undefined}
                />
              </Button>
            </PopoverTrigger>
            <PopoverContent aria-label="Rate this reply" align="start" className="p-4">
              <form
                className="flex flex-col gap-3"
                onSubmit={(event) => {
                  event.preventDefault();
                  const note = comment.trim();
                  setOpen(false);
                  setComment("");
                  void rate("down", note || undefined);
                }}
              >
                <Label htmlFor={commentId}>What went wrong?</Label>
                <Textarea
                  id={commentId}
                  rows={3}
                  maxLength={FEEDBACK_COMMENT_MAX}
                  value={comment}
                  onChange={(event) => setComment(event.target.value)}
                />
                <div className="flex justify-end">
                  <Button type="submit" variant="secondary" size="compact">
                    Send
                  </Button>
                </div>
              </form>
            </PopoverContent>
          </Popover>
        </>
      ) : null}
      <Button
        variant="ghost"
        size="icon"
        className={ICON_BUTTON}
        aria-label={copied === "share" ? "Copied" : "Share reply"}
        title={copied === "share" ? "Copied" : "Share reply"}
        onClick={() => void share()}
      >
        {copied === "share" ? <Check aria-hidden="true" /> : <Share2 aria-hidden="true" />}
      </Button>
      {onRetry ? (
        <Button
          variant="ghost"
          size="icon"
          className={ICON_BUTTON}
          aria-label="Retry"
          title="Retry"
          disabled={retryDisabled}
          onClick={onRetry}
        >
          <RotateCcw aria-hidden="true" />
        </Button>
      ) : null}
      {problem ? (
        <span role="alert" className="text-xs text-danger">
          {problem}
        </span>
      ) : null}
    </div>
  );
}
