import * as React from "react";
import { useEffect, useRef } from "react";

import { IconButton } from "../components/button";
import { Text } from "../components/surface";

export interface ModalProps {
  open: boolean;
  title: string;
  description?: string;
  onClose: () => void;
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
  children,
  footer,
  width = 460,
}: ModalProps): React.JSX.Element | null {
  const closeRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    const previous = document.activeElement as HTMLElement | null;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    document.addEventListener("keydown", onKey);
    closeRef.current?.focus();
    return () => {
      document.removeEventListener("keydown", onKey);
      previous?.focus();
    };
  }, [onClose, open]);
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
        className="fu-modal-panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby="fu-modal-title"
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
            <Text as="h2" variant="heading" color="primary" id="fu-modal-title">
              {title}
            </Text>
            {description ? (
              <Text variant="small" color="secondary" style={{ display: "block", marginTop: 4 }}>
                {description}
              </Text>
            ) : null}
          </div>
          <IconButton ref={closeRef} icon="close" aria-label="Close" variant="ghost" onClick={onClose} />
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
