// The workspaces this app can open, on this computer and on servers, and the
// books of the ones here. Opening one restarts the app into it.

import { useEffect, useRef, useState, type FormEvent } from "react";
import { ArrowLeft, LoaderCircle, MoreHorizontal, Plus, X } from "@finops/ui/icons";
import { AreaTile, Badge, Button, Input } from "@finops/ui/primitives";
import { Books, RestoreCard } from "./Books";
import { SetupForm } from "./SetupForm";
import { said, type About, type Shell, type Step, type View } from "./shell";

export type { Place, Shell, View } from "./shell";

/** Run something the shell does; false when it failed, with its words shown. */
export type Attempt = (work: () => Promise<unknown>) => Promise<boolean>;

const STEP_WORDS: Record<Step, string> = {
  books: "Reading the books…",
  files: "Copying the documents…",
  checking: "Checking everything…",
};

type Screen = { on: "list" } | { on: "new" } | { on: "books"; id: string };

/** The part of the window its address asks for (the shell sets `#books`). */
function asked(view: View): Screen {
  const open = view.places.find((place) => place.id === view.current);
  return window.location.hash === "#books" && open && !open.server
    ? { on: "books", id: open.id }
    : { on: "list" };
}

function AddServer({
  busy,
  onAdd,
}: {
  busy: boolean;
  onAdd: (address: string) => Promise<boolean>;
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
      <h2 className="text-sm font-semibold">Add a LedgerMind server</h2>
      <div className="flex gap-2">
        <Input
          aria-label="Server address"
          placeholder="app.example.com"
          autoComplete="off"
          className="min-w-0 flex-1"
          value={value}
          onChange={(event) => setValue(event.target.value)}
        />
        <Button type="submit" disabled={busy || !value.trim()}>
          Connect
        </Button>
      </div>
    </form>
  );
}

export function Workspaces({
  view,
  shell,
  step = null,
  onStart,
}: {
  view: View;
  shell: Shell;
  /** What a backup or a restore is doing now. */
  step?: Step | null;
  /** New work begins: what `step` says is about the last one. */
  onStart?: () => void;
}): React.JSX.Element {
  const [list, setList] = useState(view);
  const [busy, setBusy] = useState(false);
  const [screen, setScreen] = useState<Screen>(() => asked(view));
  const [picked, setPicked] = useState<About | null>(null);
  const [setupOver, setSetupOver] = useState(false);
  const open = list.places.find((place) => place.id === list.current);
  const first = view.notice ? said(view.notice) : null;
  const [good, setGood] = useState<string | null>(first?.good ? first.text : null);
  const [error, setError] = useState<string | null>(
    first && !first.good
      ? first.text
      : view.unreachable
        ? `Can’t reach ${open?.name ?? "the server"}.`
        : null,
  );

  useEffect(() => {
    const move = () => setScreen(asked(list));
    window.addEventListener("hashchange", move);
    return () => window.removeEventListener("hashchange", move);
  }, [list]);

  // A new screen starts at its heading, for the keyboard and a screen reader.
  const heading = useRef<HTMLHeadingElement>(null);
  const shown = screen.on === "books" ? screen.id : screen.on;
  const before = useRef(shown);
  useEffect(() => {
    if (before.current !== shown) heading.current?.focus();
    before.current = shown;
  }, [shown]);

  const attempt: Attempt = async (work) => {
    onStart?.();
    setBusy(true);
    setError(null);
    setGood(null);
    try {
      const next = await work();
      if (next && typeof next === "object" && "places" in next) setList(next as View);
      return true;
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const back = () => {
    window.history.replaceState(null, "", window.location.pathname);
    setScreen({ on: "list" });
  };

  const news = (
    <>
      {busy && step ? (
        <p role="status" className="flex items-center gap-2 text-sm text-text-2">
          <LoaderCircle
            aria-hidden="true"
            className="size-4 animate-spin stroke-icon motion-reduce:animate-none"
          />
          {STEP_WORDS[step]}
        </p>
      ) : null}
      {good ? (
        <p role="status" className="text-sm text-success">
          {good}
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
    </>
  );
  const frame = "mx-auto flex h-full w-full max-w-reading flex-col gap-5 overflow-y-auto p-4";

  if (view.asks_setup && !setupOver) {
    return (
      <main className={frame}>
        <h1 className="text-lg font-semibold">Set up your books</h1>
        {news}
        {picked ? (
          <RestoreCard
            about={picked}
            replaces={false}
            busy={busy}
            onCancel={() => setPicked(null)}
            onRestore={() => void attempt(() => shell.restore(list.current))}
          />
        ) : (
          <>
            <SetupForm
              action="Start"
              busy={busy}
              onSubmit={(name, setup) => void attempt(() => shell.begin(name, setup))}
            />
            <div className="flex flex-wrap gap-2">
              <Button
                variant="ghost"
                disabled={busy}
                onClick={() => void attempt(async () => setPicked(await shell.pickBackup()))}
              >
                Restore a backup
              </Button>
              <Button variant="ghost" disabled={busy} onClick={() => setSetupOver(true)}>
                Use a LedgerMind server
              </Button>
            </div>
          </>
        )}
      </main>
    );
  }

  if (screen.on !== "list") {
    const place =
      screen.on === "books" ? list.places.find((entry) => entry.id === screen.id) : undefined;
    return (
      <main className={frame}>
        <header className="flex items-center gap-2">
          <Button variant="ghost" size="icon" aria-label="Back" disabled={busy} onClick={back}>
            <ArrowLeft aria-hidden="true" />
          </Button>
          <h1 ref={heading} tabIndex={-1} className="min-w-0 truncate text-lg font-semibold">
            {place?.name ?? "New workspace"}
          </h1>
        </header>
        {news}
        {place ? (
          <Books
            key={place.id}
            place={place}
            busy={busy}
            shell={shell}
            attempt={attempt}
            onDone={(words, gone) => {
              setGood(words);
              if (gone) back();
              void shell.reload().then(setList, () => undefined);
            }}
          />
        ) : (
          <SetupForm
            action="Create"
            busy={busy}
            onSubmit={(name, setup) =>
              void attempt(() => shell.addLocal(name, setup)).then((made) => made && back())
            }
          />
        )}
      </main>
    );
  }

  return (
    <main className={frame}>
      <header className="flex items-center justify-between gap-2">
        <h1 ref={heading} tabIndex={-1} className="text-lg font-semibold">
          Workspaces
        </h1>
        <Button
          variant="ghost"
          size="icon"
          aria-label="New workspace on this computer"
          title="New workspace"
          disabled={busy}
          onClick={() => setScreen({ on: "new" })}
        >
          <Plus aria-hidden="true" />
        </Button>
      </header>
      {news}
      <ul className="flex flex-col gap-2">
        {list.places.map((place) => {
          const current = place.id === list.current;
          // A server that did not answer can be tried again.
          const reopen = !current || list.unreachable;
          // One that was never set up goes back to that instead.
          const unset = current && view.asks_setup;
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
              {reopen || unset ? (
                <Button
                  size="compact"
                  aria-label={`Open ${place.name}`}
                  disabled={busy}
                  onClick={() =>
                    unset ? setSetupOver(false) : void attempt(() => shell.open(place.id))
                  }
                >
                  Open
                </Button>
              ) : null}
              {!place.server && !unset ? (
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`Backup and removal of ${place.name}`}
                  title="Backup and removal"
                  disabled={busy}
                  onClick={() => {
                    setGood(null);
                    setError(null);
                    setScreen({ on: "books", id: place.id });
                  }}
                >
                  <MoreHorizontal aria-hidden="true" />
                </Button>
              ) : place.server && !current ? (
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
      <AddServer busy={busy} onAdd={(address) => attempt(() => shell.addServer(address))} />
    </main>
  );
}
