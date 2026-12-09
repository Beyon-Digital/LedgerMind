// The workspaces this app can open, on this computer and on servers. Opening one
// restarts the app into it.

import { useState, type FormEvent } from "react";
import { X } from "@finops/ui/icons";
import { AreaTile, Badge, Button, Input } from "@finops/ui/primitives";

export interface Place {
  id: string;
  name: string;
  /** `null` is a workspace on this computer. */
  server: string | null;
}

export interface View {
  current: string;
  places: Place[];
  /** The current server did not answer when the app started. */
  unreachable: boolean;
}

/** What the shell does. Each rejects with words to show. */
export interface Shell {
  open: (id: string) => Promise<unknown>;
  addLocal: (name: string) => Promise<View>;
  addServer: (address: string) => Promise<View>;
  remove: (id: string) => Promise<View>;
}

function Add({
  title,
  label,
  placeholder,
  action,
  busy,
  onAdd,
}: {
  title: string;
  label: string;
  placeholder: string;
  action: string;
  busy: boolean;
  onAdd: (value: string) => Promise<boolean>;
}): React.JSX.Element {
  const [value, setValue] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!value.trim()) return;
    void onAdd(value.trim()).then((added) => {
      if (added) setValue("");
    });
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-2">
      <h2 className="text-sm font-semibold">{title}</h2>
      <div className="flex gap-2">
        <Input
          aria-label={label}
          placeholder={placeholder}
          autoComplete="off"
          className="min-w-0 flex-1"
          value={value}
          onChange={(event) => setValue(event.target.value)}
        />
        <Button type="submit" variant="primary" disabled={busy || !value.trim()}>
          {action}
        </Button>
      </div>
    </form>
  );
}

export function Workspaces({ view, shell }: { view: View; shell: Shell }): React.JSX.Element {
  const [list, setList] = useState(view);
  const [busy, setBusy] = useState(false);
  const open = list.places.find((place) => place.id === list.current);
  const [error, setError] = useState<string | null>(
    view.unreachable ? `Can’t reach ${open?.name}.` : null,
  );

  const attempt = async (work: () => Promise<unknown>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      const next = await work();
      if (next && typeof next === "object") setList(next as View);
      return true;
    } catch (cause) {
      setError(String(cause));
      return false;
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="flex h-full flex-col gap-5 overflow-y-auto p-4">
      <h1 className="text-lg font-semibold">Workspaces</h1>
      <ul className="flex flex-col gap-2">
        {list.places.map((place) => {
          const current = place.id === list.current;
          // A server that did not answer can be tried again.
          const reopen = !current || list.unreachable;
          return (
            <li
              key={place.id}
              className={`flex items-center gap-3 rounded-card border bg-surface p-3 ${current ? "border-accent" : "border-border"}`}
            >
              {place.server ? (
                <AreaTile icon="workspace" area="reports" />
              ) : (
                <AreaTile icon="home" area="accounting" />
              )}
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-sm font-semibold">{place.name}</span>
                <span className="truncate text-xs text-text-2">
                  {place.server ?? "On this computer"}
                </span>
              </span>
              {current ? <Badge>Current</Badge> : null}
              {reopen ? (
                <Button
                  size="compact"
                  aria-label={`Open ${place.name}`}
                  disabled={busy}
                  onClick={() => void attempt(() => shell.open(place.id))}
                >
                  Open
                </Button>
              ) : null}
              {place.server && !current ? (
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`Remove ${place.name}`}
                  title="Remove"
                  disabled={busy}
                  onClick={() => void attempt(() => shell.remove(place.id))}
                >
                  <X aria-hidden="true" />
                </Button>
              ) : null}
            </li>
          );
        })}
      </ul>
      {error ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
      <Add
        title="New workspace on this computer"
        label="Workspace name"
        placeholder="Name"
        action="Create"
        busy={busy}
        onAdd={(name) => attempt(() => shell.addLocal(name))}
      />
      <Add
        title="Add a LedgerMind server"
        label="Server address"
        placeholder="app.example.com"
        action="Connect"
        busy={busy}
        onAdd={(address) => attempt(() => shell.addServer(address))}
      />
      <p className="text-xs text-text-2">
        Each workspace keeps its own data. Opening one restarts the app.
      </p>
    </main>
  );
}
