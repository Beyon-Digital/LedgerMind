/**
 * Toast bridge. Mutations are declared outside React, so they report through this small
 * sink; a mounted `ToastBridge` (inside the theme) connects it to Astryx's toast viewport.
 */
export type ToastKind = "success" | "error";

export interface ToastMessage {
  kind: ToastKind;
  message: string;
  /** Repeated messages with the same id replace each other instead of stacking. */
  id?: string;
}

type Sink = (toast: ToastMessage) => void;

let sink: Sink | null = null;

export function setToastSink(next: Sink | null): void {
  sink = next;
}

export function toast(message: ToastMessage): void {
  sink?.(message);
}

export const notifySuccess = (message: string, id?: string) =>
  toast({ kind: "success", message, ...(id ? { id } : {}) });

export const notifyError = (message: string, id?: string) =>
  toast({ kind: "error", message, ...(id ? { id } : {}) });
