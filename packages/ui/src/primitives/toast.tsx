import { CircleCheck, Info, X } from "lucide-react";
import { Toast } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

/**
 * Toasts (ADR-0013): short confirmations for a change that leaves the person on
 * the page. Success and information only; errors stay inline with a recovery
 * action. One optional action (for example Undo). Imperative so a mutation
 * cache can raise one without a component in scope.
 */
export type ToastTone = "success" | "info";

export interface ToastAction {
  label: string;
  onClick: () => void;
}

export interface ToastOptions {
  action?: ToastAction;
  /** Milliseconds before it closes. Default 4000, or 7000 with an action. */
  duration?: number;
}

interface ToastItem {
  id: string;
  tone: ToastTone;
  message: string;
  action?: ToastAction;
  duration: number;
}

const MAX_VISIBLE = 3;
let items: readonly ToastItem[] = [];
let counter = 0;
const listeners = new Set<() => void>();

function emit(next: readonly ToastItem[]): void {
  items = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function push(tone: ToastTone, message: string, options: ToastOptions = {}): string {
  counter += 1;
  const id = `toast-${counter}`;
  const item: ToastItem = {
    id,
    tone,
    message,
    action: options.action,
    duration: options.duration ?? (options.action ? 7000 : 4000),
  };
  emit([...items, item].slice(-MAX_VISIBLE));
  return id;
}

export const toast = {
  success: (message: string, options?: ToastOptions) => push("success", message, options),
  info: (message: string, options?: ToastOptions) => push("info", message, options),
  dismiss: (id: string) => emit(items.filter((item) => item.id !== id)),
  /** Remove every toast. Used by tests and on sign-out. */
  clear: () => emit([]),
};

const icons = { success: CircleCheck, info: Info } as const;

function ToastView({ item }: { item: ToastItem }): React.JSX.Element {
  const [open, setOpen] = React.useState(true);
  // Keep the closed toast mounted for its exit animation, then drop it.
  React.useEffect(() => {
    if (open) return undefined;
    const timer = setTimeout(() => toast.dismiss(item.id), 200);
    return () => clearTimeout(timer);
  }, [open, item.id]);
  const Icon = icons[item.tone];
  return (
    <Toast.Root
      open={open}
      onOpenChange={setOpen}
      type="background"
      duration={item.duration}
      data-slot="toast"
      data-tone={item.tone}
      className={cn(
        "motion-toast pointer-events-auto flex w-full max-w-md list-none items-center gap-3",
        "rounded-lg border border-border bg-surface px-4 py-3 text-sm text-text shadow-overlay",
      )}
    >
      <Icon
        aria-hidden="true"
        className={cn(
          "size-5 shrink-0 stroke-icon",
          item.tone === "success" ? "text-success" : "text-text-2",
        )}
      />
      <Toast.Description className="m-0 min-w-0 flex-1">{item.message}</Toast.Description>
      {item.action ? (
        <Toast.Action
          altText={item.action.label}
          onClick={item.action.onClick}
          data-slot="button"
          className="inline-flex h-8 shrink-0 items-center rounded-md border border-border-strong bg-transparent px-3 text-sm font-medium text-text hover:bg-surface-2 pointer-coarse:h-11"
        >
          {item.action.label}
        </Toast.Action>
      ) : null}
      <Toast.Close
        aria-label="Dismiss"
        className="inline-flex size-8 shrink-0 items-center justify-center rounded-md border-0 bg-transparent p-0 text-text-2 hover:bg-surface-2 pointer-coarse:size-11"
      >
        <X aria-hidden="true" className="size-4 stroke-icon" />
      </Toast.Close>
    </Toast.Root>
  );
}

/** Mount once, near the app root. */
export function Toaster(): React.JSX.Element {
  const current = React.useSyncExternalStore(
    subscribe,
    () => items,
    () => items,
  );
  return (
    <Toast.Provider label="Notifications" swipeDirection="down">
      {current.map((item) => (
        <ToastView key={item.id} item={item} />
      ))}
      <Toast.Viewport
        data-slot="toast-viewport"
        className="pointer-events-none fixed inset-x-0 bottom-0 z-50 m-0 flex list-none flex-col items-center gap-2 p-4 pb-16 outline-none lg:items-end lg:pb-4"
      />
    </Toast.Provider>
  );
}
