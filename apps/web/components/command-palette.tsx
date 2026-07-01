"use client";

/**
 * Command_Palette — the `Cmd/Ctrl+K` global search / command surface
 * (Requirement 6).
 *
 * {@link CommandPaletteProvider} mounts a single, app-wide palette above the
 * dashboard views and exposes an imperative `{ open, close, isOpen }` API via
 * {@link useCommandPalette}. It:
 *
 * - Opens on `Cmd+K` (macOS) / `Ctrl+K` (other platforms) with focus on the
 *   search input (Requirement 6.1). The keydown listener is registered on the
 *   document in the **capture** phase and is always active, so the palette is
 *   reachable from every authenticated view — including while a `Slideover` or
 *   `Confirmation_Modal` is open (Requirement 6.6).
 * - For a typed query, presents transaction-search results, a jump-to-settings
 *   navigation command, and an initiate-journal-entry command
 *   (Requirement 6.2), computed by the pure {@link buildCommandResults}.
 * - Opens the `Journal_Entry_Form` in a `Slideover` when the
 *   initiate-journal-entry command is selected (Requirement 6.3), delegating to
 *   {@link useOverlays}' `openSlideover`.
 * - Supports full keyboard activation — arrow keys move the highlight and Enter
 *   activates the highlighted result, and each result is a real `<button>` — so
 *   no mouse is required (Requirement 6.4).
 * - Closes on `Escape` and restores focus to the element that was focused
 *   before the palette opened (Requirement 6.5). The Escape handler runs in the
 *   capture phase and calls `stopImmediatePropagation`, so when the palette is
 *   layered over an open `Slideover` the Escape closes only the palette and not
 *   the drawer beneath it.
 *
 * ### Provider ordering note
 * The design's provider-stack diagram lists `CommandPalette → Overlay`, but the
 * palette must call `useOverlays().openSlideover` to launch the
 * `Journal_Entry_Form` (Requirement 6.3), which requires an `OverlayProvider`
 * **ancestor**. The working order is therefore `OverlayProvider →
 * CommandPaletteProvider` (Overlay outer, palette inner); the palette's own
 * fixed overlay still renders at a higher z-index than the Slideover, so it
 * visually sits on top (Requirement 6.6). This is wired in
 * `(dashboard)/providers.tsx`; task 16.1 finalizes the full stack.
 *
 * ### Journal_Entry_Form dependency
 * The real `Journal_Entry_Form` is delivered by task 9.1 and is not yet built.
 * The initiate-journal-entry command opens a placeholder node in the Slideover
 * by default; task 9.1 / 16.1 can inject the real form via the optional
 * `renderJournalEntryForm` prop without touching this file.
 */

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useRouter } from "next/navigation";

import { useOverlays } from "./overlay-provider";

/** A single actionable entry presented in the Command_Palette. */
export type CommandResult =
  | { kind: "transaction"; id: string; label: string }
  | { kind: "navigate"; href: string; label: string }
  | { kind: "initiate-journal-entry"; label: string };

/** The imperative palette API exposed by {@link useCommandPalette}. */
export interface CommandPaletteApi {
  /** Open the palette and focus its search input (Requirement 6.1). */
  open(): void;
  /** Close the palette and restore focus to the prior element (Requirement 6.5). */
  close(): void;
  /** Whether the palette is currently open. */
  isOpen: boolean;
}

const CommandPaletteContext = createContext<CommandPaletteApi | null>(null);

/** Destination for the jump-to-settings navigation command (Requirement 6.2). */
const SETTINGS_HREF = "/settings";

/**
 * Build the command results for a typed `query` (Requirement 6.2).
 *
 * A non-empty query yields, in order, a transaction-search result, the
 * jump-to-settings navigation command, and the initiate-journal-entry command.
 * An empty/whitespace query yields no results (the palette shows only its
 * input). This is a pure function so the result-generation contract is testable
 * without a DOM.
 */
export function buildCommandResults(query: string): CommandResult[] {
  const trimmed = query.trim();
  if (trimmed === "") {
    return [];
  }
  return [
    {
      kind: "transaction",
      id: `txn-search:${trimmed}`,
      label: `Search transactions for "${trimmed}"`,
    },
    { kind: "navigate", href: SETTINGS_HREF, label: "Jump to Settings" },
    { kind: "initiate-journal-entry", label: "Start a new journal entry" },
  ];
}

/** A stable key for a result, used for list rendering and highlighting. */
function resultKey(result: CommandResult): string {
  switch (result.kind) {
    case "transaction":
      return `transaction:${result.id}`;
    case "navigate":
      return `navigate:${result.href}`;
    case "initiate-journal-entry":
      return "initiate-journal-entry";
  }
}

/** Default placeholder shown until task 9.1 provides the real Journal_Entry_Form. */
function JournalEntryFormPlaceholder(): React.JSX.Element {
  return (
    <div data-command="journal-entry-form">
      <h2 className="text-sm font-semibold text-ink">New journal entry</h2>
      <p className="mt-2 text-sm text-muted">
        The journal entry form opens here. It is delivered by a later task and wired into this
        Slideover then.
      </p>
    </div>
  );
}

export function CommandPaletteProvider({
  children,
  renderJournalEntryForm,
}: {
  children: ReactNode;
  /**
   * Optional factory for the Journal_Entry_Form node opened by the
   * initiate-journal-entry command. Defaults to a placeholder until task 9.1
   * provides the real form (Requirement 6.3).
   */
  renderJournalEntryForm?: () => ReactNode;
}): React.JSX.Element {
  const [isOpen, setIsOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);

  const inputRef = useRef<HTMLInputElement | null>(null);
  // The element focused before the palette opened, restored on close (Req 6.5).
  const openerRef = useRef<HTMLElement | null>(null);

  const router = useRouter();
  const { openSlideover } = useOverlays();

  const results = useMemo(() => buildCommandResults(query), [query]);

  // Keep the latest open state reachable from the always-on document listeners
  // without re-registering them on every render.
  const isOpenRef = useRef(isOpen);
  isOpenRef.current = isOpen;

  const open = useCallback(() => {
    const active = typeof document !== "undefined" ? document.activeElement : null;
    openerRef.current = active instanceof HTMLElement ? active : null;
    setQuery("");
    setActiveIndex(0);
    setIsOpen(true);
  }, []);

  /** Hide the palette; optionally return focus to the pre-open element. */
  const dismiss = useCallback((restoreFocus: boolean) => {
    setIsOpen(false);
    if (restoreFocus) {
      const opener = openerRef.current;
      if (opener && typeof opener.focus === "function") {
        // Defer so the palette has unmounted before refocusing (Req 6.5).
        setTimeout(() => opener.focus(), 0);
      }
    }
    openerRef.current = null;
  }, []);

  const close = useCallback(() => dismiss(true), [dismiss]);

  // Focus the search input whenever the palette opens (Requirement 6.1).
  useEffect(() => {
    if (isOpen) {
      inputRef.current?.focus();
    }
  }, [isOpen]);

  // Always-on global shortcut: Cmd+K / Ctrl+K opens the palette from anywhere,
  // including over an open Slideover/modal (Requirements 6.1, 6.6).
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent): void {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (!isOpenRef.current) {
          open();
        }
      }
    }
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [open]);

  // While open, Escape closes the palette and restores focus (Requirement 6.5).
  // Registered in the capture phase with stopImmediatePropagation so, when the
  // palette is layered over a Slideover, Escape closes only the palette and not
  // the drawer beneath it (Requirement 6.6).
  useEffect(() => {
    if (!isOpen) {
      return;
    }
    function onKeyDown(event: KeyboardEvent): void {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        close();
      }
    }
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [isOpen, close]);

  const executeResult = useCallback(
    (result: CommandResult) => {
      switch (result.kind) {
        case "navigate":
          dismiss(false);
          router.push(result.href);
          break;
        case "transaction":
          dismiss(false);
          router.push(`/ledger?focus=${encodeURIComponent(result.id)}`);
          break;
        case "initiate-journal-entry":
          // Hide the palette without restoring focus, then let the Slideover
          // take focus itself (Requirement 6.3).
          dismiss(false);
          openSlideover(
            renderJournalEntryForm ? renderJournalEntryForm() : <JournalEntryFormPlaceholder />,
          );
          break;
      }
    },
    [dismiss, router, openSlideover, renderJournalEntryForm],
  );

  const onListKeyDown = useCallback(
    (event: React.KeyboardEvent) => {
      if (results.length === 0) {
        return;
      }
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setActiveIndex((i) => Math.min(i + 1, results.length - 1));
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        setActiveIndex((i) => Math.max(i - 1, 0));
      } else if (event.key === "Enter") {
        event.preventDefault();
        const clamped = Math.min(activeIndex, results.length - 1);
        const result = results[clamped];
        if (result) {
          executeResult(result);
        }
      }
    },
    [results, activeIndex, executeResult],
  );

  const api = useMemo<CommandPaletteApi>(() => ({ open, close, isOpen }), [open, close, isOpen]);

  const clampedIndex = results.length === 0 ? 0 : Math.min(activeIndex, results.length - 1);

  return (
    <CommandPaletteContext.Provider value={api}>
      {children}
      {isOpen ? (
        <div
          className="fixed inset-0 z-50 flex items-start justify-center pt-24"
          data-overlay="command-palette"
        >
          {/* Backdrop — click to dismiss (keyboard users use Escape). */}
          <div
            className="absolute inset-0 bg-ink/20"
            aria-hidden="true"
            data-overlay-backdrop="command-palette"
            onClick={() => close()}
          />
          <div
            role="dialog"
            aria-modal="true"
            aria-label="Command palette"
            className="relative z-10 w-full max-w-lg overflow-hidden rounded-lg border border-border bg-surface shadow-pop"
            onKeyDown={onListKeyDown}
          >
            <input
              ref={inputRef}
              type="text"
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setActiveIndex(0);
              }}
              aria-label="Search commands and transactions"
              placeholder="Search transactions, jump to settings, start a journal entry…"
              className="w-full border-b border-border bg-surface px-4 py-3 text-sm text-ink outline-none placeholder:text-muted"
            />
            {results.length > 0 ? (
              <ul role="listbox" className="max-h-80 overflow-y-auto py-1">
                {results.map((result, index) => {
                  const active = index === clampedIndex;
                  return (
                    <li key={resultKey(result)} role="presentation">
                      <button
                        type="button"
                        role="option"
                        aria-selected={active}
                        data-command-result={result.kind}
                        data-active={active ? "true" : "false"}
                        onMouseEnter={() => setActiveIndex(index)}
                        onClick={() => executeResult(result)}
                        className={`flex w-full items-center px-4 py-2 text-left text-sm transition-colors ${
                          active ? "bg-bg text-ink" : "text-muted hover:bg-bg"
                        }`}
                      >
                        {result.label}
                      </button>
                    </li>
                  );
                })}
              </ul>
            ) : null}
          </div>
        </div>
      ) : null}
    </CommandPaletteContext.Provider>
  );
}

/**
 * Access the Command_Palette API. Must be called within a
 * {@link CommandPaletteProvider}.
 */
export function useCommandPalette(): CommandPaletteApi {
  const api = useContext(CommandPaletteContext);
  if (api === null) {
    throw new Error("useCommandPalette must be used within a CommandPaletteProvider");
  }
  return api;
}
