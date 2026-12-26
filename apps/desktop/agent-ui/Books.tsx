// One workspace on this computer: its backups, its export and its removal.

import { useState } from "react";
import { Archive, FileUp, Files, History, Trash2 } from "@finops/ui/icons";
import { Button, Checkbox, Field, Input } from "@finops/ui/primitives";
import { said, when, type About, type Place, type Shell } from "./shell";
import type { Attempt } from "./Workspaces";

const KEY_WORDS: Record<About["ai_records_key"], string> = {
  included: "It includes the key to your AI records.",
  left_out:
    "It does not include the key to your AI records: on another computer they can’t be opened. The books can.",
  none: "There are no AI records in it.",
};

function Row({
  icon,
  title,
  children,
}: {
  icon: React.ReactNode;
  title: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <li className="flex items-center gap-3 px-4 py-3">
      <span aria-hidden="true" className="flex text-text-2">
        {icon}
      </span>
      <span className="min-w-0 flex-1 text-sm font-medium">{title}</span>
      {children}
    </li>
  );
}

/** A backup that was picked, before anything is done with it. */
export function RestoreCard({
  about,
  replaces,
  busy,
  onRestore,
  onCancel,
}: {
  about: About;
  /** The workspace has books, which this replaces. */
  replaces: boolean;
  busy: boolean;
  onRestore: () => void;
  onCancel: () => void;
}): React.JSX.Element {
  return (
    <section
      aria-label="Backup to restore"
      className="flex flex-col gap-4 rounded-card border border-border bg-surface p-4"
    >
      <div className="flex flex-col gap-1">
        <h2 className="text-base font-semibold">{about.workspace}</h2>
        <p className="text-sm text-text-2">{when(about.made_at)}</p>
      </div>
      <p className="text-sm text-text-2">
        {KEY_WORDS[about.ai_records_key]} Only restore a file you or your accountant made.
      </p>
      {replaces ? (
        <p className="text-sm text-text-2">
          Your books stay open until these are ready, and are kept afterwards.
        </p>
      ) : null}
      <div className="flex gap-2">
        <Button variant="primary" disabled={busy} onClick={onRestore}>
          Restore
        </Button>
        <Button variant="ghost" disabled={busy} onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </section>
  );
}

export function Books({
  place,
  busy,
  shell,
  attempt,
  onDone,
}: {
  place: Place;
  busy: boolean;
  shell: Shell;
  attempt: Attempt;
  /** Something the list shows may have changed; `gone`: the workspace has. */
  onDone: (words: string | null, gone?: boolean) => void;
}): React.JSX.Element {
  const [includeKey, setIncludeKey] = useState(true);
  const [picked, setPicked] = useState<About | null>(null);
  const [removing, setRemoving] = useState(false);
  const [forgetting, setForgetting] = useState(false);
  const [typed, setTyped] = useState("");

  const backup = () =>
    void attempt(async () => {
      const made = await shell.backup(place.id, includeKey);
      if (made)
        onDone(
          `Saved “${made.file}”. ${KEY_WORDS[made.about.ai_records_key]} Anyone with the file can read your books.`,
        );
    });

  if (picked)
    return (
      <RestoreCard
        about={picked}
        replaces
        busy={busy}
        onCancel={() => setPicked(null)}
        onRestore={() =>
          void attempt(async () => {
            const notice = await shell.restore(place.id);
            setPicked(null);
            onDone(said(notice).text);
          })
        }
      />
    );

  return (
    <>
      <section
        aria-label="Backup"
        className="flex flex-col gap-4 rounded-card border border-border bg-surface p-4"
      >
        <label className="flex items-center gap-3 text-sm">
          <Checkbox
            checked={includeKey}
            disabled={busy}
            onCheckedChange={(value) => setIncludeKey(value === true)}
          />
          Include the key to AI records
        </label>
        <Button variant="primary" disabled={busy} onClick={backup}>
          <Archive aria-hidden="true" />
          Back up
        </Button>
      </section>
      <ul className="flex flex-col divide-y divide-border rounded-card border border-border bg-surface">
        <Row icon={<FileUp className="size-5" />} title="Restore a backup">
          <Button
            size="compact"
            disabled={busy}
            aria-label="Pick a backup to restore"
            onClick={() => void attempt(async () => setPicked(await shell.pickBackup()))}
          >
            Pick
          </Button>
        </Row>
        <Row icon={<Files className="size-5" />} title="Export as files">
          <Button
            size="compact"
            disabled={busy}
            onClick={() =>
              void attempt(async () => {
                const made = await shell.exportBooks(place.id);
                if (made) onDone(`Exported to “${made.folder}”.`);
              })
            }
          >
            Export
          </Button>
        </Row>
        {place.earlier ? (
          <Row
            icon={<History className="size-5" />}
            title={
              forgetting ? "Delete the earlier books for good?" : "Books before the last restore"
            }
          >
            {forgetting ? (
              <>
                <Button
                  size="compact"
                  variant="destructive"
                  disabled={busy}
                  onClick={() =>
                    void attempt(async () => {
                      await shell.forgetEarlier(place.id);
                      onDone("The earlier books are deleted.");
                    })
                  }
                >
                  Delete
                </Button>
                <Button
                  size="compact"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => setForgetting(false)}
                >
                  Keep
                </Button>
              </>
            ) : (
              <>
                <Button
                  size="compact"
                  disabled={busy}
                  onClick={() =>
                    void attempt(async () => onDone(said(await shell.putBack(place.id)).text))
                  }
                >
                  Put back
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label="Delete the earlier books"
                  title="Delete"
                  disabled={busy}
                  onClick={() => setForgetting(true)}
                >
                  <Trash2 aria-hidden="true" />
                </Button>
              </>
            )}
          </Row>
        ) : null}
      </ul>
      {removing ? (
        <form
          aria-label="Remove workspace"
          className="flex flex-col gap-4 rounded-card border border-border bg-surface p-4"
          onSubmit={(event) => {
            event.preventDefault();
            if (typed.trim() !== place.name) return;
            void attempt(async () =>
              onDone(said(await shell.removeBooks(place.id, typed.trim())).text, true),
            );
          }}
        >
          <p className="text-sm">
            This deletes the books and documents of <strong>{place.name}</strong> from this
            computer. Only a backup can bring them back.
          </p>
          <Field label={`Type “${place.name}” to remove it`}>
            {(control) => (
              <Input
                id={control.id}
                autoComplete="off"
                value={typed}
                onChange={(event) => setTyped(event.target.value)}
              />
            )}
          </Field>
          <div className="flex flex-wrap gap-2">
            <Button disabled={busy} onClick={backup}>
              Back up first
            </Button>
            <Button
              type="submit"
              variant="destructive-confirm"
              disabled={busy || typed.trim() !== place.name}
            >
              Remove
            </Button>
            <Button variant="ghost" disabled={busy} onClick={() => setRemoving(false)}>
              Cancel
            </Button>
          </div>
        </form>
      ) : (
        <Button
          variant="destructive"
          className="self-start"
          disabled={busy}
          onClick={() => setRemoving(true)}
        >
          Remove workspace
        </Button>
      )}
    </>
  );
}
