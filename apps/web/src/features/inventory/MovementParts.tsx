//! Pieces the stock movement dialogs share: the dialog frame, the warehouse and
//! location choosers, the account search, the live "what happens" panel, and
//! the notice shown once a movement is done. Nothing here shows an id: a
//! warehouse, a location and an account are picked and shown by name.

import { X } from "@finops/ui/icons";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EntityPicker,
  Field,
  InlineError,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import type { AccountChoice } from "../items/StockTracking";
import { searchAccounts } from "../suite/api";
import type { BalanceState, WarehouseRow } from "./movementData";
import { useWarehouseLocations } from "./movementData";

/** The frame every movement dialog uses: one primary action, Esc closes, and
 * nothing closes it while the command is running. */
export function MovementDialog({
  title,
  description,
  formId,
  submitLabel,
  pending,
  pendingLabel,
  submitDisabled = false,
  submitVariant = "primary",
  onOpenChange,
  onSubmit,
  error,
  dismissAction,
  locked = false,
  children,
}: {
  title: string;
  description?: string;
  formId: string;
  submitLabel: string;
  pending: boolean;
  pendingLabel: string;
  submitDisabled?: boolean;
  submitVariant?: "primary" | "secondary" | "destructive-confirm";
  onOpenChange: (open: boolean) => void;
  onSubmit: () => void;
  error: string | null;
  /** Replaces the Cancel button, for a step that goes back instead. */
  dismissAction?: React.ReactNode;
  /** The form cannot be changed: an earlier submit may have been recorded, so
   * the next one must send exactly what the first did. */
  locked?: boolean;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <Dialog open onOpenChange={(next) => (pending ? undefined : onOpenChange(next))}>
      <DialogContent
        title={title}
        description={description}
        footer={
          <>
            {dismissAction ?? (
              <DialogClose asChild>
                <Button variant="secondary" disabled={pending}>
                  Cancel
                </Button>
              </DialogClose>
            )}
            <Button
              variant={submitVariant}
              type="submit"
              form={formId}
              disabled={pending || submitDisabled}
            >
              {pending ? pendingLabel : submitLabel}
            </Button>
          </>
        }
      >
        <form
          id={formId}
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            e.stopPropagation();
            onSubmit();
          }}
        >
          <fieldset disabled={locked} className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
            {children}
          </fieldset>
          {error ? <InlineError message={error} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Choose one of the active warehouses. */
export function WarehouseField({
  label,
  warehouses,
  value,
  onChange,
  exclude,
  error,
}: {
  label: string;
  warehouses: readonly WarehouseRow[];
  value: string | null;
  onChange: (id: string) => void;
  exclude?: string | null;
  error?: string | null;
}): React.JSX.Element {
  return (
    <Field label={label} required error={error}>
      {(c) => (
        <Select
          // The primitive treats an empty value as uncontrolled; remounting
          // when one is first chosen keeps it controlled for its whole life.
          key={value ? "chosen" : "empty"}
          id={c.id}
          aria-describedby={c["aria-describedby"]}
          invalid={c.invalid}
          value={value}
          onValueChange={onChange}
          placeholder="Choose a warehouse"
          options={warehouses.map((w) => ({
            value: w.warehouse_id,
            label: w.name,
            disabled: w.warehouse_id === exclude && w.warehouse_id !== value,
          }))}
        />
      )}
    </Field>
  );
}

/** Choose a location inside a warehouse. A warehouse with only its default
 * location needs no choice, so nothing is shown for it. */
export function LocationField({
  label = "Location",
  warehouseId,
  value,
  onChange,
}: {
  label?: string;
  warehouseId: string | null;
  value: string | null;
  onChange: (id: string) => void;
}): React.JSX.Element | null {
  const locations = useWarehouseLocations(warehouseId);
  const places = (locations.data?.items ?? []).filter((l) => l.lifecycle === "ACTIVE");
  if (places.length < 2) return null;
  const chosen = value ?? places.find((l) => l.is_default)?.location_id ?? null;
  return (
    <Field label={label}>
      {(c) => (
        <Select
          key={chosen ? "chosen" : "empty"}
          id={c.id}
          value={chosen}
          onValueChange={onChange}
          options={places.map((l) => ({
            value: l.location_id,
            label: l.is_default ? `${l.code} (default)` : l.code,
          }))}
        />
      )}
    </Field>
  );
}

/** Account search for a picker: by number or name. */
export function accountSearch(bookId: string | null) {
  return async (query: string, signal: AbortSignal): Promise<AccountChoice[]> => {
    const page = await searchAccounts({ q: query || undefined, limit: 20 }, { signal }, bookId);
    return page.items.map((a) => ({
      id: a.id,
      label: `${a.account_number} ${a.account_name}`,
      number: a.account_number,
    }));
  };
}

export function AccountField({
  label,
  bookId,
  value,
  onChange,
  error,
}: {
  label: string;
  bookId: string | null;
  value: AccountChoice | null;
  onChange: (choice: AccountChoice | null) => void;
  error?: string | null;
}): React.JSX.Element {
  return (
    <Field label={label} required error={error}>
      {(c) => (
        <EntityPicker<AccountChoice>
          id={c.id}
          aria-describedby={c["aria-describedby"]}
          value={value}
          onChange={onChange}
          search={accountSearch(bookId)}
          placeholder="Choose an account"
          searchPlaceholder="Search by number or name"
          emptyText="No accounts match."
          invalid={c.invalid}
        />
      )}
    </Field>
  );
}

export interface PreviewRow {
  label: string;
  value: string;
}

/** What the movement will do, from the stock as the server last said it. It is
 * announced politely when it changes. */
export function Preview({
  balance,
  rows,
  note,
}: {
  balance: BalanceState;
  rows: readonly PreviewRow[] | null;
  note?: string | null;
}): React.JSX.Element | null {
  if (balance.status === "idle") return null;
  if (balance.status === "loading") {
    return (
      <div role="status" aria-label="Reading the current stock" className="flex flex-col gap-2">
        <Skeleton className="h-5 w-full" />
        <Skeleton className="h-5 w-full" />
      </div>
    );
  }
  if (balance.status === "error") {
    return (
      <InlineError
        message="The current stock could not be read, so the result cannot be shown."
        action={
          <Button size="compact" onClick={balance.retry}>
            Try again
          </Button>
        }
      />
    );
  }
  if (!rows) return null;
  return <PreviewPanel rows={rows} note={note} />;
}

/** The result lines on their own, for a dialog whose numbers do not come from a
 * balance read. */
export function PreviewPanel({
  rows,
  note,
}: {
  rows: readonly PreviewRow[];
  note?: string | null;
}): React.JSX.Element {
  return (
    <div
      role="status"
      aria-live="polite"
      className="flex flex-col gap-2 rounded-card border border-border bg-surface-2 p-3"
    >
      <dl className="m-0 flex flex-col gap-1">
        {rows.map((row) => (
          <div key={row.label} className="flex flex-wrap items-baseline justify-between gap-x-4">
            <dt className="text-sm text-text-2">{row.label}</dt>
            <dd className="m-0 text-sm font-medium whitespace-nowrap tabular-nums text-text">
              {row.value}
            </dd>
          </div>
        ))}
      </dl>
      {note ? <p className="m-0 text-xs text-text-3">{note}</p> : null}
    </div>
  );
}

/** The line shown once a movement is done: the server's own result. */
export function MovementNotice({
  message,
  onDismiss,
}: {
  message: string;
  onDismiss: () => void;
}): React.JSX.Element {
  return (
    <div
      role="status"
      className="flex items-start justify-between gap-3 rounded-card border border-border bg-surface-2 p-3"
    >
      <p className="m-0 text-sm text-text">{message}</p>
      <Button size="compact" variant="ghost" aria-label="Dismiss this message" onClick={onDismiss}>
        <X aria-hidden="true" className="size-4 stroke-icon" />
      </Button>
    </div>
  );
}

/** Shown when the workspace's stock settings could not be read: a screen must
 * not claim they are unset, and must not let the movement through. */
export function SetupFailed({ onRetry }: { onRetry: () => void }): React.JSX.Element {
  return (
    <InlineError
      message="Your stock settings could not be read, so this cannot be posted yet."
      action={
        <Button size="compact" onClick={onRetry}>
          Try again
        </Button>
      }
    />
  );
}

/** Shown in place of a form when stock cannot move yet. */
export function CannotMove({
  message,
  actionLabel,
  onAction,
}: {
  message: string;
  actionLabel: string;
  onAction: () => void;
}): React.JSX.Element {
  return (
    <InlineError
      message={message}
      action={
        <Button size="compact" onClick={onAction}>
          {actionLabel}
        </Button>
      }
    />
  );
}
