//! "Private notes": what Copilot has saved for you, with a working Forget.
//!
//! Forgetting stops Copilot using a note and records a redaction. It is
//! suppression, not erasure, and the copy says so.

import { useState } from "react";

import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  EmptyState,
  InlineError,
  Skeleton,
} from "@finops/ui/primitives";

import { ForgetError, type MemoryNote } from "../../lib/copilot-memory";
import { useCopilotMemoryNotes, useForgetMemoryNote } from "../../lib/copilot-hooks";

const ORIGIN_LABEL: Record<MemoryNote["origin"], string> = {
  person: "Saved by you",
  model: "Saved by Copilot",
  unknown: "Saved earlier",
};

export function savedOn(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return "";
  return at.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

function ForgetButton({
  note,
  onForgotten,
  onProblem,
}: {
  note: MemoryNote;
  onForgotten: () => void;
  onProblem: (text: string) => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const forget = useForgetMemoryNote();

  const confirm = () => {
    forget.mutate(note, {
      onSuccess: () => {
        setOpen(false);
        onForgotten();
      },
      onError: (error) => {
        setOpen(false);
        onProblem(
          error instanceof ForgetError && error.kind === "changed"
            ? "This note changed, so it was not forgotten. The list is up to date; try again if you still want it gone."
            : "Could not forget this note. Nothing changed, so you can try again.",
        );
      },
    });
  };

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button variant="destructive" size="compact" aria-label={`Forget note: ${note.summary}`}>
          Forget
        </Button>
      </DialogTrigger>
      <DialogContent
        title="Forget this note?"
        description="Copilot will stop using this note. A redacted record stays in the audit trail."
        size="sm"
        footer={
          <>
            <DialogClose asChild>
              <Button variant="secondary">Keep note</Button>
            </DialogClose>
            <Button variant="destructive-confirm" onClick={confirm} disabled={forget.isPending}>
              {forget.isPending ? "Forgetting…" : "Forget note"}
            </Button>
          </>
        }
      >
        <p className="text-sm text-text">{note.summary}</p>
      </DialogContent>
    </Dialog>
  );
}

export function MemoryNotesCard(): React.JSX.Element {
  const notes = useCopilotMemoryNotes();
  const [announce, setAnnounce] = useState("");
  const [problem, setProblem] = useState("");

  return (
    <section aria-labelledby="private-notes-heading" className="flex flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2 id="private-notes-heading" className="text-lg font-semibold text-text">
          Private notes
        </h2>
        <p className="text-sm text-text-2">
          Notes Copilot may use when you ask. They can be out of date and never override your books.
          Forgetting stops Copilot using a note; a redacted record stays in the audit trail.
        </p>
      </div>

      <p role="status" className="sr-only">
        {announce}
      </p>
      {problem ? <InlineError message={problem} /> : null}

      {notes.isLoading ? (
        <div className="flex flex-col gap-2" aria-busy="true" aria-label="Loading notes">
          <Skeleton className="h-12" />
          <Skeleton className="h-12" />
        </div>
      ) : notes.error ? (
        <InlineError
          message="Could not load your notes."
          action={
            <Button variant="secondary" size="compact" onClick={() => void notes.refetch()}>
              Try again
            </Button>
          }
        />
      ) : notes.data && notes.data.length > 0 ? (
        <ul className="flex flex-col divide-y divide-border">
          {notes.data.map((note) => (
            <li
              key={note.evidence_id}
              className="flex flex-wrap items-start justify-between gap-3 py-3"
            >
              <div className="flex min-w-0 flex-col gap-1">
                <p className="text-base text-text">{note.summary}</p>
                <p className="flex flex-wrap items-center gap-2 text-sm text-text-2">
                  <Badge>{ORIGIN_LABEL[note.origin]}</Badge>
                  <span>{savedOn(note.saved_at)}</span>
                </p>
              </div>
              <ForgetButton
                note={note}
                onForgotten={() => {
                  setProblem("");
                  setAnnounce("Note forgotten");
                }}
                onProblem={(text) => {
                  setAnnounce("");
                  setProblem(text);
                }}
              />
            </li>
          ))}
        </ul>
      ) : (
        <EmptyState message="Copilot hasn’t saved any notes." />
      )}
    </section>
  );
}
