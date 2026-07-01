"use client";

/**
 * OverlayProvider / useOverlays — the Web_App's single overlay manager. It
 * enforces the ui-spec interaction contract (Requirement 7):
 *
 * - **Complex data entry / viewing** is presented in a right-side
 *   {@link Slideover} via `openSlideover` (Requirement 7.1). There is no API to
 *   show complex entry in a center modal, so the contract holds by construction
 *   (Requirement 7.3).
 * - **Destructive confirmation** is presented *only* in a center
 *   {@link ConfirmationModal} via `confirmDestructive` (Requirement 7.2), which
 *   returns a `Promise<boolean>` resolving `true` on confirm and `false` on
 *   decline.
 * - A destructive action triggered from inside an open Slideover keeps the
 *   Slideover open and launches a *separate* center modal on top of it
 *   (Requirement 7.4) — the Slideover and confirmation are independent states,
 *   so calling `confirmDestructive` never closes the drawer.
 * - On dismiss, the active overlay closes and focus returns to the control that
 *   opened it (Requirement 7.5). The opener is captured at open time (the
 *   explicitly-passed element, else the currently focused element) and refocused
 *   after the overlay unmounts.
 *
 * This provider sits near the top of the dashboard provider stack (below the
 * command palette) so overlays are reachable from every view; task 16.1 wires
 * it into the live shell.
 */

import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { ConfirmationModal } from "./confirmation-modal";
import { Slideover } from "./slideover";

/** Options for a destructive confirmation modal. */
export interface ConfirmDestructiveOptions {
  title: string;
  body: string;
  confirmLabel: string;
}

/** The imperative overlay API exposed by {@link useOverlays}. */
export interface OverlayApi {
  /**
   * Open `node` in a right-side Slideover for complex entry/viewing
   * (Requirement 7.1). `opener` is the control to return focus to on dismiss;
   * when omitted, the currently focused element is captured (Requirement 7.5).
   */
  openSlideover(node: ReactNode, opener?: HTMLElement): void;
  /** Close the Slideover and return focus to its opener (Requirement 7.5). */
  closeSlideover(): void;
  /**
   * Show a center Confirmation_Modal for a destructive action and resolve
   * `true` if confirmed, `false` if declined (Requirements 7.2, 7.4). Does not
   * affect an open Slideover.
   */
  confirmDestructive(opts: ConfirmDestructiveOptions): Promise<boolean>;
}

interface SlideoverState {
  node: ReactNode;
  opener: HTMLElement | null;
}

interface ConfirmState {
  opts: ConfirmDestructiveOptions;
  resolve: (confirmed: boolean) => void;
  opener: HTMLElement | null;
}

const OverlayContext = createContext<OverlayApi | null>(null);

/** Best-effort capture of the control that should regain focus on dismiss. */
function captureOpener(explicit?: HTMLElement): HTMLElement | null {
  if (explicit) {
    return explicit;
  }
  const active =
    typeof document !== "undefined" ? document.activeElement : null;
  return active instanceof HTMLElement ? active : null;
}

/** Return focus to a previously captured opener once the overlay is gone. */
function restoreFocus(opener: HTMLElement | null): void {
  if (opener && typeof opener.focus === "function") {
    // Defer to the next tick so the overlay has unmounted before refocusing.
    setTimeout(() => opener.focus(), 0);
  }
}

export function OverlayProvider({
  children,
}: {
  children: ReactNode;
}): React.JSX.Element {
  const [slideover, setSlideover] = useState<SlideoverState | null>(null);
  const [confirm, setConfirm] = useState<ConfirmState | null>(null);

  // Keep the latest confirm resolver reachable without stale closures.
  const confirmRef = useRef<ConfirmState | null>(null);
  confirmRef.current = confirm;

  const openSlideover = useCallback(
    (node: ReactNode, opener?: HTMLElement) => {
      setSlideover({ node, opener: captureOpener(opener) });
    },
    [],
  );

  const closeSlideover = useCallback(() => {
    setSlideover((current) => {
      restoreFocus(current?.opener ?? null);
      return null;
    });
  }, []);

  const confirmDestructive = useCallback(
    (opts: ConfirmDestructiveOptions): Promise<boolean> => {
      const opener = captureOpener();
      return new Promise<boolean>((resolve) => {
        setConfirm({ opts, resolve, opener });
      });
    },
    [],
  );

  const settleConfirm = useCallback((confirmed: boolean) => {
    const current = confirmRef.current;
    if (!current) {
      return;
    }
    current.resolve(confirmed);
    restoreFocus(current.opener);
    setConfirm(null);
  }, []);

  const api = useMemo<OverlayApi>(
    () => ({ openSlideover, closeSlideover, confirmDestructive }),
    [openSlideover, closeSlideover, confirmDestructive],
  );

  return (
    <OverlayContext.Provider value={api}>
      {children}
      <Slideover isOpen={slideover !== null} onClose={closeSlideover}>
        {slideover?.node}
      </Slideover>
      <ConfirmationModal
        isOpen={confirm !== null}
        title={confirm?.opts.title ?? ""}
        body={confirm?.opts.body ?? ""}
        confirmLabel={confirm?.opts.confirmLabel ?? ""}
        onConfirm={() => settleConfirm(true)}
        onCancel={() => settleConfirm(false)}
      />
    </OverlayContext.Provider>
  );
}

/**
 * Access the overlay API. Must be called within an {@link OverlayProvider}.
 */
export function useOverlays(): OverlayApi {
  const api = useContext(OverlayContext);
  if (api === null) {
    throw new Error("useOverlays must be used within an OverlayProvider");
  }
  return api;
}
