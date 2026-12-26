//! Every keyboard shortcut, and the switch that turns them off.

import { Fragment } from "react";
import { Label, Switch } from "@finops/ui/primitives";

import { useShortcutsOn, type ShortcutGroup } from "./shortcuts";

const KEY =
  "inline-flex h-6 min-w-6 items-center justify-center rounded-md border border-border-strong bg-surface-2 px-2 font-sans text-xs font-medium text-text";

function Group({ group }: { group: ShortcutGroup }): React.JSX.Element {
  return (
    <section aria-label={group.label}>
      <h3 className="m-0 text-sm font-semibold text-text">{group.label}</h3>
      <dl className="m-0 mt-2 flex flex-col gap-1">
        {group.shortcuts.map((shortcut) => (
          <div
            key={shortcut.keys.join(" ")}
            className="flex min-h-8 items-center justify-between gap-3"
          >
            <dt className="text-sm text-text-2">{shortcut.label}</dt>
            <dd className="m-0 flex shrink-0 items-center gap-1 text-xs text-text-3">
              {shortcut.keys.map((key, at) => (
                <Fragment key={key}>
                  {at > 0 ? "then" : null}
                  <kbd className={KEY}>{/^[a-z]$/.test(key) ? key.toUpperCase() : key}</kbd>
                </Fragment>
              ))}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

export function ShortcutsHelp({ groups }: { groups: readonly ShortcutGroup[] }): React.JSX.Element {
  const [on, setOn] = useShortcutsOn();
  const [sections, ...others] = groups;
  return (
    <div className="flex flex-col gap-6">
      <div className="flex items-center justify-between gap-3">
        <Label htmlFor="shortcuts-on">Use shortcuts</Label>
        <Switch id="shortcuts-on" checked={on} onCheckedChange={setOn} />
      </div>
      {/* The sections are the long list; the rest stack beside it. */}
      <div className="grid grid-cols-1 items-start gap-6 sm:grid-cols-2">
        {sections ? <Group group={sections} /> : null}
        <div className="flex flex-col gap-6">
          {others.map((group) => (
            <Group key={group.label} group={group} />
          ))}
        </div>
      </div>
    </div>
  );
}
