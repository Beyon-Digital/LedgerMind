"use client";

/**
 * Slideover — the right-side drawer panel used for **complex data entry and
 * viewing** (booking a journal entry, editing a ledger entry, viewing a
 * document) per the ui-spec interaction contract (Requirement 7.1).
 *
 * This is a presentational component: it renders the drawer + backdrop, handles
 * `Escape` and backdrop-click dismissal, and moves focus into the panel on
 * open. It does **not** own *which* node is shown or *where focus returns* on
 * dismiss — that is the {@link OverlayProvider}'s job (Requirement 7.5), which
 * tracks the opener control and restores focus after `onClose`.
 *
 * Complex entry is presented here in a Slideover and never in a center modal;
 * the center {@link ConfirmationModal} is reserved strictly for destructive
 * confirmations (Requirements 7.2, 7.3). A destructive control inside a
 * Slideover keeps this drawer open and launches a separate Confirmation_Modal
 * on top of it (Requirement 7.4) — the two overlays are independent.
 */

import { useEffect, useRef } from "react";

export interface SlideoverProps {
  /** Whether the drawer is open. When false nothing is rendered. */
  isOpen: boolean;
  /**
   * Called when the user dismisses the drawer (Escape, backdrop click, or the
   * close button). The {@link OverlayProvider} wires this to `closeSlideover`,
   * which returns focus to the opener (Requirement 7.5).
   */
  onClose: () => void;
  /** The complex-entry / viewing content to present in the drawer. */
  children?: React.ReactNode;
  /** Optional heading rendered at the top of the drawer. */
  title?: string;
  /** Accessible label when no visible `title` is supplied. */
  "aria-label"?: string;
}

export function Slideover({
  isOpen,
  onClose,
  children,
  title,
  "aria-label": ariaLabel,
}: SlideoverProps): React.JSX.Element | null {
  const panelRef = useRef<HTMLDivElement | null>(null);

  // Dismiss on Escape while open (Requirement 7.5 dismissal path).
  useEffect(() => {
    if (!isOpen) {
      return;
    }
    function onKeyDown(event: KeyboardEvent): void {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose();
      }
    }
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [isOpen, onClose]);

  // Move focus into the panel when it opens so keyboard users land inside the
  // drawer rather than behind it.
  useEffect(() => {
    if (isOpen) {
      panelRef.current?.focus();
    }
  }, [isOpen]);

  if (!isOpen) {
    return null;
  }

  return (
    <div className="fixed inset-0 z-40 flex justify-end" data-overlay="slideover">
      {/* Backdrop — click to dismiss. */}
      <div
        className="absolute inset-0 bg-ink/20"
        aria-hidden="true"
        data-overlay-backdrop="slideover"
        onClick={onClose}
      />
      {/* Right-side drawer panel. */}
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={title ? undefined : ariaLabel}
        aria-labelledby={title ? "slideover-title" : undefined}
        tabIndex={-1}
        className="relative z-10 flex h-full w-full max-w-md flex-col border-l border-border bg-surface shadow-pop outline-none"
      >
        <div className="flex items-center justify-between border-b border-border px-5 py-4">
          {title ? (
            <h2 id="slideover-title" className="text-sm font-semibold text-ink">
              {title}
            </h2>
          ) : (
            <span />
          )}
          <button
            type="button"
            onClick={onClose}
            aria-label="Close"
            className="rounded-md px-2 py-1 text-muted transition-colors hover:bg-bg hover:text-ink focus:outline-none focus:ring-1 focus:ring-accent"
          >
            ✕
          </button>
        </div>
        <div className="flex-1 overflow-y-auto px-5 py-4">{children}</div>
      </div>
    </div>
  );
}
