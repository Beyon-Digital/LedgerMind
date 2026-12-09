import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { History, Plus, X } from "@finops/ui/icons";
import {
  Button,
  InlineError,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Skeleton,
} from "@finops/ui/primitives";

import { CopilotPanel } from "../features/ask/CopilotPanel";
import { CreditsIndicator } from "../features/ask/CreditsIndicator";
import { useCopilotConversations } from "../lib/copilot-hooks";
import { Link } from "../lib/router";
import { queryError } from "../lib/ui-hooks";
import { PANEL_MIN, PANEL_STEP, panelMaxWidth } from "./copilot-dock";
import type { RecordRef } from "./copilot-record";

export interface CopilotDockProps {
  tenant: string;
  /** The panel's width in pixels, already inside its limits. */
  width: number;
  viewport: number;
  /** The thread being read; `null` is a new chat. */
  conversationId: string | null;
  /** Move focus into the panel once it is on screen (it was just opened). */
  focusOnMount: boolean;
  /** Called once the panel has taken focus, so a later remount does not take it again. */
  onFocused: () => void;
  onResize: (width: number) => void;
  onClose: () => void;
  onConversation: (conversationId: string | null) => void;
  /** The record the person has open, sent with each message. */
  context: RecordRef | null;
  onRemoveContext: () => void;
}

/** The recent chats, for switching thread without leaving the page. */
function HistoryMenu({
  conversationId,
  onChoose,
}: {
  conversationId: string | null;
  onChoose: (conversationId: string) => void;
}): React.JSX.Element {
  const conversations = useCopilotConversations();
  const [open, setOpen] = useState(false);
  const chats =
    conversations.data?.pages
      .flatMap((page) => page.conversations)
      .filter((chat) => !chat.archived_at) ?? [];
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="icon" aria-label="Chat history">
          <History />
        </Button>
      </PopoverTrigger>
      <PopoverContent aria-label="Recent chats" className="flex max-h-dialog flex-col">
        <div className="overflow-y-auto p-1">
          {conversations.isLoading ? (
            <div className="flex flex-col gap-2 p-3" role="status" aria-label="Loading chats">
              <Skeleton className="h-5" />
              <Skeleton className="h-5" />
            </div>
          ) : conversations.error ? (
            <div className="p-3">
              <InlineError
                message={queryError(conversations.error)}
                action={
                  <Button
                    variant="secondary"
                    size="compact"
                    onClick={() => void conversations.refetch()}
                  >
                    Try again
                  </Button>
                }
              />
            </div>
          ) : chats.length === 0 ? (
            <p className="px-3 py-3 text-sm text-text-2">No chats yet.</p>
          ) : (
            <ul className="flex flex-col">
              {chats.map((chat) => (
                <li key={chat.id}>
                  <button
                    type="button"
                    data-slot="chat-choice"
                    aria-current={chat.id === conversationId ? "true" : undefined}
                    className={`flex h-9 w-full items-center truncate rounded-md px-3 text-left text-sm text-text hover:bg-surface-2${chat.id === conversationId ? " bg-surface-2 font-medium" : ""}`}
                    onClick={() => {
                      setOpen(false);
                      onChoose(chat.id);
                    }}
                  >
                    <span className="truncate">{chat.title ?? "New conversation"}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
        <div className="border-t border-border p-1">
          <Link
            href="/app/ask/history"
            onClick={() => setOpen(false)}
            className="flex h-9 items-center rounded-md px-3 text-sm text-text hover:bg-surface-2"
          >
            View all chats
          </Link>
        </div>
      </PopoverContent>
    </Popover>
  );
}

/**
 * The docked Copilot panel (requirement 7.1): a side column on the surface fill
 * with a 1px left border, a 48px header (title, new chat, history, close) and a
 * divider that resizes it by pointer or by keyboard (arrow keys, Home and End).
 * It sits beside the page, so the page keeps its own width, and it lives in the
 * shell, so it stays open across navigation. Escape from the header or the
 * divider closes it.
 */
export function CopilotDock({
  tenant,
  width,
  viewport,
  conversationId,
  focusOnMount,
  onFocused,
  onResize,
  onClose,
  onConversation,
  context,
  onRemoveContext,
}: CopilotDockProps): React.JSX.Element {
  const dock = useRef<HTMLElement>(null);
  const dragging = useRef(false);
  const max = panelMaxWidth(viewport);

  useEffect(() => {
    if (!focusOnMount) return;
    const frame = window.requestAnimationFrame(() => {
      const composer = document.getElementById("copilot-message");
      (composer ?? dock.current)?.focus();
      onFocused();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [focusOnMount, onFocused]);

  const closeOnEscape = (event: KeyboardEvent<HTMLElement>) => {
    // An open menu or popover has already taken this Escape.
    if (event.key === "Escape" && !event.nativeEvent.defaultPrevented) {
      event.preventDefault();
      onClose();
    }
  };
  const resizeByKey = (event: KeyboardEvent<HTMLDivElement>) => {
    // The panel is on the right, so the divider moves left to widen it.
    const next =
      event.key === "ArrowLeft"
        ? width + PANEL_STEP
        : event.key === "ArrowRight"
          ? width - PANEL_STEP
          : event.key === "Home"
            ? PANEL_MIN
            : event.key === "End"
              ? max
              : null;
    if (next === null) {
      closeOnEscape(event);
      return;
    }
    event.preventDefault();
    onResize(next);
  };
  const startDrag = (event: PointerEvent<HTMLDivElement>) => {
    dragging.current = true;
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const moveDrag = (event: PointerEvent<HTMLDivElement>) => {
    if (dragging.current) onResize(window.innerWidth - event.clientX);
  };
  const endDrag = (event: PointerEvent<HTMLDivElement>) => {
    dragging.current = false;
    event.currentTarget.releasePointerCapture(event.pointerId);
  };

  return (
    <aside
      ref={dock}
      tabIndex={-1}
      aria-label="Copilot"
      data-testid="copilot-dock"
      className="relative flex h-full shrink-0 flex-col border-l border-border bg-surface"
      style={{ width }}
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize Copilot panel"
        aria-valuemin={PANEL_MIN}
        aria-valuemax={max}
        aria-valuenow={width}
        tabIndex={0}
        data-slot="resize-handle"
        className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize touch-none hover:bg-border"
        onKeyDown={resizeByKey}
        onPointerDown={startDrag}
        onPointerMove={moveDrag}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
      />
      <header
        className="flex h-12 shrink-0 items-center gap-1 border-b border-border pl-4 pr-2"
        onKeyDown={closeOnEscape}
      >
        <h2 className="flex-1 text-sm font-semibold text-text">Copilot</h2>
        <CreditsIndicator />
        <Button
          variant="ghost"
          size="icon"
          aria-label="New chat"
          onClick={() => onConversation(null)}
        >
          <Plus />
        </Button>
        <HistoryMenu conversationId={conversationId} onChoose={onConversation} />
        <Button variant="ghost" size="icon" aria-label="Close Copilot" onClick={onClose}>
          <X />
        </Button>
      </header>
      <div className="flex min-h-0 flex-1 flex-col">
        <CopilotPanel
          key={`${tenant}:${conversationId ?? "new"}`}
          tenant={tenant}
          conversationId={conversationId}
          variant="docked"
          onConversationStarted={onConversation}
          context={context}
          onRemoveContext={onRemoveContext}
        />
      </div>
    </aside>
  );
}
