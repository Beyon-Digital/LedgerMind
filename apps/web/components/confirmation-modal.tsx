"use client";

/**
 * ConfirmationModal — the center-screen modal reserved **strictly for
 * destructive confirmations** (Requirements 7.2, 7.3). It is never used for
 * complex data entry; that always goes in a {@link Slideover} (Requirement 7.1).
 *
 * This is a presentational component driven by the {@link OverlayProvider}'s
 * `confirmDestructive`, which renders it in response to a destructive action
 * (including one launched from inside an open Slideover — Requirement 7.4) and
 * resolves its `Promise<boolean>` from `onConfirm` / `onCancel`.
 *
 * Dismissal (Escape, backdrop click, or Cancel) is treated as **declining** the
 * destructive action, so it resolves `false`.
 */

import { useEffect, useRef } from "react";

export interface ConfirmationModalProps {
  /** Whether the modal is open. When false nothing is rendered. */
  isOpen: boolean;
  /** Short title describing the destructive action. */
  title: string;
  /** Body text explaining the consequence of confirming. */
  body: string;
  /** Label for the confirm (destructive) control, e.g. "Delete". */
  confirmLabel: string;
  /** The user confirmed the destructive action. */
  onConfirm: () => void;
  /** The user declined (Cancel, Escape, or backdrop). */
  onCancel: () => void;
}

export function ConfirmationModal({
  isOpen,
  title,
  body,
  confirmLabel,
  onConfirm,
  onCancel,
}: ConfirmationModalProps): React.JSX.Element | null {
  const confirmRef = useRef<HTMLButtonElement | null>(null);

  // Escape declines the destructive action.
  useEffect(() => {
    if (!isOpen) {
      return;
    }
    function onKeyDown(event: KeyboardEvent): void {
      if (event.key === "Escape") {
        event.stopPropagation();
        onCancel();
      }
    }
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [isOpen, onCancel]);

  // Focus the confirm control when the modal opens so it is keyboard-operable.
  useEffect(() => {
    if (isOpen) {
      confirmRef.current?.focus();
    }
  }, [isOpen]);

  if (!isOpen) {
    return null;
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
      data-overlay="confirmation-modal"
    >
      {/* Backdrop — click declines. Higher z-index than the Slideover so a
          Slideover-launched confirmation (Req 7.4) sits on top of the drawer. */}
      <div
        className="absolute inset-0 bg-ink/30"
        aria-hidden="true"
        data-overlay-backdrop="confirmation-modal"
        onClick={onCancel}
      />
      <div
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="confirmation-modal-title"
        aria-describedby="confirmation-modal-body"
        className="relative z-10 w-full max-w-sm rounded-lg border border-border bg-surface p-6 shadow-pop"
      >
        <h2
          id="confirmation-modal-title"
          className="text-base font-semibold text-ink"
        >
          {title}
        </h2>
        <p id="confirmation-modal-body" className="mt-2 text-sm text-muted">
          {body}
        </p>
        <div className="mt-6 flex justify-end gap-3">
          <button
            type="button"
            onClick={onCancel}
            className="rounded-md border border-border bg-surface px-4 py-2 text-sm text-ink transition-colors hover:bg-bg focus:outline-none focus:ring-1 focus:ring-accent"
          >
            Cancel
          </button>
          <button
            ref={confirmRef}
            type="button"
            onClick={onConfirm}
            className="rounded-md bg-danger px-4 py-2 text-sm font-medium text-surface transition-opacity hover:opacity-90 focus:outline-none focus:ring-1 focus:ring-danger"
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
