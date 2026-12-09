// Where LedgerMind runs. Saving the choice restarts the app, so nothing changes
// until the person presses the button.

import { useState, type FormEvent } from "react";
import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import { AreaTile, Button, Input } from "@finops/ui/primitives";

export interface View {
  server: string | null;
  /** The saved server did not answer when the app started. */
  unreachable: boolean;
}

function Option({
  checked,
  onPick,
  icon,
  area,
  title,
  caption,
  children,
}: {
  checked: boolean;
  onPick: () => void;
  icon: IconName;
  area: AreaName;
  title: string;
  caption: string;
  children?: React.ReactNode;
}): React.JSX.Element {
  return (
    <div
      className={`flex flex-col gap-3 rounded-card border bg-surface p-4 ${checked ? "border-accent" : "border-border"}`}
    >
      <label className="flex cursor-pointer items-center gap-3">
        <AreaTile icon={icon} area={area} />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="text-sm font-semibold">{title}</span>
          <span className="text-sm text-text-2">{caption}</span>
        </span>
        <input
          type="radio"
          name="runs"
          className="size-4 shrink-0 accent-accent"
          checked={checked}
          onChange={onPick}
        />
      </label>
      {children}
    </div>
  );
}

export function ConnectionChoice({
  view,
  onChoose,
}: {
  view: View;
  /** `null` is this computer. Rejects with words to show. */
  onChoose: (server: string | null) => Promise<unknown>;
}): React.JSX.Element {
  const [server, setServer] = useState(view.server !== null);
  const [address, setAddress] = useState(view.server ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(
    view.unreachable ? `Can’t reach ${view.server}.` : null,
  );
  const unchanged = server
    ? address.trim() === view.server && !view.unreachable
    : view.server === null;
  const ready = !busy && !unchanged && (!server || address.trim().length > 0);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!ready) return;
    setBusy(true);
    setError(null);
    onChoose(server ? address : null).catch((cause: unknown) => {
      setError(String(cause));
      setBusy(false);
    });
  };
  return (
    <form onSubmit={submit} className="flex h-full flex-col gap-3 overflow-y-auto p-4">
      <h1 className="text-lg font-semibold">Where LedgerMind runs</h1>
      <Option
        checked={!server}
        onPick={() => setServer(false)}
        icon="home"
        area="accounting"
        title="This computer"
        caption="Data stays here. AI uses your own key."
      />
      <Option
        checked={server}
        onPick={() => setServer(true)}
        icon="workspace"
        area="reports"
        title="LedgerMind server"
        caption="Data and AI run there. You sign in."
      >
        {server ? (
          <Input
            aria-label="Server address"
            placeholder="app.example.com"
            autoComplete="off"
            value={address}
            onChange={(event) => setAddress(event.target.value)}
          />
        ) : null}
      </Option>
      {error ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
      <p className="text-sm text-text-2">
        Data is not moved between the two. The app restarts to switch.
      </p>
      <Button type="submit" variant="primary" disabled={!ready}>
        {server ? "Connect" : "Use this computer"}
      </Button>
    </form>
  );
}
