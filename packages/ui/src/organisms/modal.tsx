import * as React from "react";
import { useEffect, useId, useRef } from "react";

import { IconButton } from "../components/button";
import { Text } from "../components/surface";

export interface ModalProps {
  open: boolean;
  title: string;
  description?: string;
  onClose: () => void;
  /** Explicit opener for pointer-only controls that macOS leaves unfocused. */
  returnFocusRef?: React.RefObject<HTMLElement | null>;
  children: React.ReactNode;
  footer?: React.ReactNode;
  /** Max width of the dialog card (default 460). */
  width?: number;
}

/** Modal — Escape + backdrop dismiss, focus moves to the close button on
 * open and returns to the previously focused element on close. Under 640px
 * the card becomes a bottom sheet (`.fu-modal-panel` media query). */
export function Modal({
  open,
  title,
  description,
  onClose,
  returnFocusRef,
  children,
  footer,
  width = 460,
}: ModalProps): React.JSX.Element | null {
  const titleId = useId();
  const closeRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useEffect(() => {
    if (!open) return;
    const previous = returnFocusRef?.current ?? (document.activeElement as HTMLElement | null);
    const onKey = (event: KeyboardEvent) => {
      const dialogs = document.querySelectorAll(".fu-modal-panel");
      // A nested picker owns the keyboard until it closes.
      if (dialogs[dialogs.length - 1] !== panelRef.current || event.isComposing) return;
      if (event.key === "Escape") {
        event.preventDefault();
        onCloseRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const controls = Array.from(
        panelRef.current?.querySelectorAll<HTMLElement>(
          'button:not(:disabled), a[href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
        ) ?? [],
      ).filter((control) => control.getClientRects().length > 0);
      const first = controls[0];
      const last = controls[controls.length - 1];
      if (!first || !last) return;
      if (!panelRef.current?.contains(document.activeElement)) {
        event.preventDefault();
        first.focus();
      } else if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    closeRef.current?.focus();
    return () => {
      document.removeEventListener("keydown", onKey);
      if (previous?.isConnected) previous.focus();
    };
  }, [open, returnFocusRef]);
  if (!open) return null;
  return (
    <div
      className="fu-modal-scrim"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <section
        ref={panelRef}
        className="fu-modal-panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        style={{ maxWidth: width }}
      >
        <header
          className="fu-reset"
          style={{
            display: "flex",
            alignItems: "flex-start",
            justifyContent: "space-between",
            gap: 12,
            padding: "18px 18px 0",
          }}
        >
          <div>
            <Text as="h2" variant="heading" color="primary" id={titleId}>
              {title}
            </Text>
            {description ? (
              <Text variant="small" color="secondary" style={{ display: "block", marginTop: 4 }}>
                {description}
              </Text>
            ) : null}
          </div>
          <IconButton
            ref={closeRef}
            icon="close"
            aria-label="Close"
            variant="ghost"
            onClick={onClose}
          />
        </header>
        <div className="fu-reset" style={{ padding: "16px 18px" }}>
          {children}
        </div>
        {footer ? (
          <footer
            className="fu-reset"
            style={{
              display: "flex",
              justifyContent: "flex-end",
              gap: 10,
              padding: "0 18px 18px",
            }}
          >
            {footer}
          </footer>
        ) : null}
      </section>
    </div>
  );
}
