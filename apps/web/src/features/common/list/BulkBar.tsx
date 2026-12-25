//! What can be done with the rows a person chose: a bar that stays in view
//! while any are chosen, one confirmation per action, how far it has got, and,
//! for every row that was not done, why not.

import { useEffect, useRef, useState } from "react";
import { Download, MoreHorizontal, X } from "@finops/ui/icons";
import {
  Button,
  Dialog,
  DialogContent,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Field,
  Input,
  Progress,
  toast,
} from "@finops/ui/primitives";

import { useViewport } from "../../../app/viewport";
import { activeTenantId } from "../../../lib/active-workspace";
import { useOpener } from "../../../lib/opener";
import {
  NOT_TRIED,
  refused,
  runBatches,
  runEach,
  type BulkContext,
  type BulkOutcome,
  type ByBatch,
} from "./bulk";
import type { ListSelection } from "./useListSelection";

export interface Noun {
  one: string;
  many: string;
}
export const counted = (count: number, noun: Noun): string =>
  `${count} ${count === 1 ? noun.one : noun.many}`;

interface ActionWords<Row> {
  id: string;
  /** "Approve". The bar adds how many it is for. */
  label: string;
  /** "approved": what a finished row is. */
  done: string;
  /** It destroys something or cannot be taken back. */
  danger?: boolean;
  /** The rows it can run on; the rest are left as they are. */
  applies: (row: Row) => boolean;
  /** One line on what it does, where the label does not say it all. */
  consequence?: string;
  /** Ask why. The same words go on every row. */
  reason?: { required: boolean };
  /** More to choose before it runs, held by the page. */
  fields?: React.ReactNode;
  /** Why it cannot run yet, for those fields. */
  missing?: string | null;
}

/** Give `run` for an operation that takes one record, `runBatch` for one that
 * takes many. */
export type BulkAction<Row> = ActionWords<Row> &
  (
    | { run: (row: Row, context: BulkContext) => Promise<unknown>; runBatch?: undefined }
    | {
        run?: undefined;
        runBatch: (
          rows: readonly Row[],
          context: BulkContext,
        ) => ReturnType<ByBatch<Row>["runBatch"]>;
      }
  );

interface RunState {
  total: number;
  outcomes: BulkOutcome[];
  finished: boolean;
}

function BulkDialog<Row>({
  action,
  rows,
  chosen,
  rowId,
  rowName,
  noun,
  onDone,
  onClose,
}: {
  action: BulkAction<Row>;
  /** The rows it applies to, held from when the dialog opened. */
  rows: readonly Row[];
  /** How many were selected in all. */
  chosen: number;
  rowId: (row: Row) => string;
  rowName: (row: Row) => string;
  noun: Noun;
  /** The rows that were done, after every run. */
  onDone: (ids: string[]) => void;
  onClose: () => void;
}): React.JSX.Element {
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [state, setState] = useState<RunState | null>(null);
  const alive = useRef(true);
  const stop = useRef(false);
  // The dialog's own mark, so opening it again is a new attempt; within it a
  // row's attempt moves only when the server said no.
  const [seed] = useState(() => globalThis.crypto.randomUUID());
  const refusals = useRef(new Map<string, number>());
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const running = state !== null && !state.finished;
  const failed = state?.outcomes.filter((outcome) => outcome.error !== null) ?? [];
  const names = new Map(rows.map((row) => [rowId(row), rowName(row)] as const));

  const run = async (targets: readonly Row[]) => {
    const tenant = activeTenantId();
    stop.current = false;
    const outcomes: BulkOutcome[] = [];
    setState({ total: targets.length, outcomes: [], finished: false });
    const common = {
      rows: targets,
      rowId,
      // Leaving the page or changing workspace ends it: the next request would
      // go to other books.
      stopped: () => stop.current || !alive.current || activeTenantId() !== tenant,
      onOutcome: (outcome: BulkOutcome) => {
        outcomes.push(outcome);
        if (alive.current) {
          setState({ total: targets.length, outcomes: [...outcomes], finished: false });
        }
      },
    };
    const context = (id: string): BulkContext => ({
      attempt: `${seed}:${refusals.current.get(id) ?? 0}`,
      reason: reason.trim(),
    });
    if (action.runBatch) {
      const { runBatch } = action;
      const answered = () =>
        refusals.current.set("batch", (refusals.current.get("batch") ?? 0) + 1);
      await runBatches({
        ...common,
        // A batch succeeds as a command even when it refuses rows, so once it
        // has answered, sending the same rows again must be judged again.
        runBatch: async (batch) => {
          try {
            const outcomes = await runBatch(batch, context("batch"));
            answered();
            return outcomes;
          } catch (error) {
            if (refused(error)) answered();
            throw error;
          }
        },
      });
    } else {
      await runEach({
        ...common,
        run: (row) => action.run(row, context(rowId(row))),
        onRefused: (id) => refusals.current.set(id, (refusals.current.get(id) ?? 0) + 1),
      });
    }
    const done = outcomes.filter((outcome) => outcome.error === null).map(({ id }) => id);
    onDone(done);
    if (!alive.current) return;
    if (done.length === targets.length) {
      toast.success(`${counted(done.length, noun)} ${action.done}`);
      onClose();
      return;
    }
    setState({ total: targets.length, outcomes, finished: true });
  };

  const confirm = () => {
    setSubmitted(true);
    if (action.reason?.required && !reason.trim()) return;
    if (action.missing) return;
    void run(rows);
  };

  const done = (state?.outcomes.length ?? 0) - failed.length;
  const title = !state
    ? `${action.label} ${counted(rows.length, noun)}?`
    : running
      ? `${action.label} ${counted(state.total, noun)}`
      : done > 0
        ? `${counted(done, noun)} ${action.done}, ${failed.length} not`
        : `${counted(failed.length, noun)} not ${action.done}`;
  const description = state
    ? undefined
    : [
        rows.length < chosen ? `${rows.length} of the ${chosen} selected.` : null,
        action.consequence,
      ]
        .filter(Boolean)
        .join(" ") || undefined;

  return (
    <DialogContent
      title={title}
      description={description}
      onEscapeKeyDown={(event) => running && event.preventDefault()}
      onPointerDownOutside={(event) => running && event.preventDefault()}
      footer={
        !state ? (
          <>
            <Button onClick={onClose}>Cancel</Button>
            <Button variant={action.danger ? "destructive-confirm" : "primary"} onClick={confirm}>
              {action.label}
            </Button>
          </>
        ) : running ? (
          <Button
            onClick={() => {
              stop.current = true;
            }}
          >
            Stop
          </Button>
        ) : (
          <>
            <Button
              onClick={() => {
                const again = new Set(failed.map((outcome) => outcome.id));
                void run(rows.filter((row) => again.has(rowId(row))));
              }}
            >
              Try again
            </Button>
            <Button variant="primary" onClick={onClose}>
              Done
            </Button>
          </>
        )
      }
    >
      {!state ? (
        <>
          {action.fields}
          {submitted && action.missing ? (
            <p role="alert" className="m-0 text-sm text-danger">
              {action.missing}
            </p>
          ) : null}
          {action.reason ? (
            <Field
              label="Reason"
              required={action.reason.required}
              error={submitted && action.reason.required && !reason.trim() ? "Say why." : null}
            >
              {(control) => (
                <Input
                  {...control}
                  value={reason}
                  autoComplete="off"
                  onChange={(event) => setReason(event.target.value)}
                />
              )}
            </Field>
          ) : null}
        </>
      ) : running ? (
        <div className="flex flex-col gap-2">
          <Progress
            aria-label={title}
            value={state.outcomes.length}
            max={state.total}
            valueText={`${state.outcomes.length} of ${state.total}`}
          />
          <p className="m-0 text-sm tabular-nums text-text-2">
            {`${state.outcomes.length} of ${state.total}`}
          </p>
        </div>
      ) : (
        <ul
          role="alert"
          aria-label={`Not ${action.done}`}
          className="m-0 flex list-none flex-col border-t border-border p-0"
        >
          {failed.map((outcome) => (
            <li key={outcome.id} className="flex flex-col border-b border-border py-2">
              <span className="text-sm font-medium text-text">{names.get(outcome.id)}</span>
              <span
                className={
                  outcome.error === NOT_TRIED ? "text-sm text-text-2" : "text-sm text-danger"
                }
              >
                {outcome.error}
              </span>
            </li>
          ))}
        </ul>
      )}
    </DialogContent>
  );
}

export function BulkBar<Row>({
  rows,
  selection,
  rowId,
  rowName,
  noun,
  actions = [],
  onExport,
  onDone,
}: {
  /** The rows on screen. A chosen row that is no longer among them is left out. */
  rows: readonly Row[];
  selection: ListSelection;
  rowId: (row: Row) => string;
  rowName: (row: Row) => string;
  noun: Noun;
  actions?: ReadonlyArray<BulkAction<Row>>;
  onExport: (rows: Row[]) => void;
  /** These rows were done: read the list again. */
  onDone?: (ids: string[]) => void;
}): React.JSX.Element | null {
  const [open, setOpen] = useState<{ id: string; rows: Row[]; chosen: number } | null>(null);
  const opener = useOpener();
  const { compact } = useViewport();
  const chosen = rows.filter((row) => selection.isSelected(rowId(row)));
  const action = open ? actions.find((candidate) => candidate.id === open.id) : undefined;

  const offered = actions.flatMap((candidate) => {
    const fits = chosen.filter(candidate.applies);
    return fits.length > 0 ? [{ action: candidate, fits }] : [];
  });
  const start = (candidate: BulkAction<Row>, fits: Row[]) => {
    opener.remember();
    setOpen({ id: candidate.id, rows: fits, chosen: chosen.length });
  };
  const close = () => setOpen(null);
  return (
    <>
      <p role="status" className="sr-only">
        {chosen.length > 0 ? `${chosen.length} selected` : ""}
      </p>
      {chosen.length > 0 ? (
        <div
          role="toolbar"
          aria-label="Selected rows"
          className="sticky bottom-4 z-10 flex flex-wrap items-center gap-2 rounded-card border border-border-strong bg-surface p-2 pl-4 shadow-overlay"
        >
          <span className="mr-auto text-sm font-medium tabular-nums text-text">
            {`${chosen.length} selected`}
          </span>
          {(compact ? offered.slice(0, 1) : offered).map(({ action: candidate, fits }) => (
            <Button
              key={candidate.id}
              size="compact"
              variant={candidate.danger ? "destructive" : "secondary"}
              onClick={() => start(candidate, fits)}
            >
              {`${candidate.label} ${fits.length}`}
            </Button>
          ))}
          {compact ? (
            <DropdownMenu modal={false}>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon" aria-label="More for selected" title="More">
                  <MoreHorizontal aria-hidden="true" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent
                align="end"
                // A chosen action opens a dialog, which must keep the focus it takes.
                onCloseAutoFocus={(event) => open && event.preventDefault()}
              >
                {offered.slice(1).map(({ action: candidate, fits }) => (
                  <DropdownMenuItem
                    key={candidate.id}
                    className={candidate.danger ? "text-danger" : undefined}
                    onSelect={() => start(candidate, fits)}
                  >
                    {`${candidate.label} ${fits.length}`}
                  </DropdownMenuItem>
                ))}
                <DropdownMenuItem icon={<Download />} onSelect={() => onExport(chosen)}>
                  Export selected
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          ) : (
            <Button
              variant="ghost"
              size="icon"
              aria-label="Export selected"
              title="Export selected"
              onClick={() => onExport(chosen)}
            >
              <Download aria-hidden="true" />
            </Button>
          )}
          <Button
            variant="ghost"
            size="icon"
            aria-label="Clear selection"
            title="Clear selection"
            onClick={selection.clear}
          >
            <X aria-hidden="true" />
          </Button>
        </div>
      ) : null}
      <Dialog open={action !== undefined} onOpenChange={(next) => !next && close()}>
        {open && action ? (
          <BulkDialog
            key={open.id}
            action={action}
            rows={open.rows}
            chosen={open.chosen}
            rowId={rowId}
            rowName={rowName}
            noun={noun}
            onDone={(ids) => {
              selection.drop(ids);
              if (ids.length > 0) onDone?.(ids);
            }}
            onClose={close}
          />
        ) : null}
      </Dialog>
    </>
  );
}
