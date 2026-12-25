//! Shared pieces of the enterprise screens: a section with its action, a list
//! that failed, a choice of capabilities in plain words, and a secret that is
//! shown once.

import { useId, useRef, useState } from "react";
import { Copy } from "@finops/ui/icons";
import { capabilityLabel } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import {
  Button,
  Checkbox,
  DialogClose,
  Field,
  InlineError,
  Input,
  Label,
  SectionTitle,
  Skeleton,
} from "@finops/ui/primitives";

export function Section({
  title,
  icon,
  action,
  children,
}: {
  title: string;
  icon: IconName;
  action?: React.ReactNode;
  children: React.ReactNode;
}): React.JSX.Element {
  const id = useId();
  return (
    <section aria-labelledby={id} className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SectionTitle id={id} icon={icon}>
          {title}
        </SectionTitle>
        {action}
      </div>
      {children}
    </section>
  );
}

export function Loading({ label }: { label: string }): React.JSX.Element {
  return (
    <div role="status" aria-label={label} className="flex flex-col gap-2">
      <Skeleton className="h-12 w-full" />
      <Skeleton className="h-12 w-full" />
    </div>
  );
}

export function LoadFailed({
  what,
  onRetry,
}: {
  what: string;
  onRetry: () => void;
}): React.JSX.Element {
  return (
    <InlineError
      message={`Couldn’t load ${what}.`}
      action={
        <Button size="compact" onClick={onRetry}>
          Try again
        </Button>
      }
    />
  );
}

const GROUPS: ReadonlyArray<readonly [string, readonly string[]]> = [
  ["Customers and vendors", ["party"]],
  ["Sales", ["invoice"]],
  ["Purchases", ["bill"]],
  ["Payments", ["payment"]],
  ["Banking", ["bank"]],
  ["Books", ["journal", "period"]],
  ["Documents", ["evidence"]],
  ["Reports and control", ["report", "audit", "policy", "entity"]],
];

/** Capabilities under the area of work they belong to; one a newer server
 * added is kept under "Other". */
export function groupCapabilities(
  capabilities: readonly string[],
): Array<{ title: string; items: string[] }> {
  const area = (capability: string) => capability.split(":")[0] ?? "";
  const known = new Set(GROUPS.flatMap(([, areas]) => areas));
  return [
    ...GROUPS.map(([title, areas]) => ({
      title,
      items: capabilities.filter((c) => areas.includes(area(c))),
    })),
    { title: "Other", items: capabilities.filter((c) => !known.has(area(c))) },
  ].filter((group) => group.items.length > 0);
}

export function Choice({
  label,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}): React.JSX.Element {
  const id = useId();
  return (
    <div className="flex items-center gap-1">
      <Checkbox
        id={id}
        checked={checked}
        disabled={disabled}
        onCheckedChange={(next) => onChange(next === true)}
      />
      <Label htmlFor={id} className="font-normal">
        {label}
      </Label>
    </div>
  );
}

export function CapabilityChoices({
  capabilities,
  value,
  onChange,
  disabled,
}: {
  capabilities: readonly string[];
  value: readonly string[];
  onChange: (value: string[]) => void;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-4">
      {groupCapabilities(capabilities).map((group) => (
        <fieldset key={group.title} className="m-0 min-w-0 border-0 p-0">
          <legend className="p-0 text-sm font-medium text-text">{group.title}</legend>
          <div className="grid grid-cols-1 sm:grid-cols-2">
            {group.items.map((capability) => (
              <Choice
                key={capability}
                label={capabilityLabel(capability)}
                checked={value.includes(capability)}
                disabled={disabled}
                onChange={(checked) =>
                  onChange(
                    checked ? [...value, capability] : value.filter((held) => held !== capability),
                  )
                }
              />
            ))}
          </div>
        </fieldset>
      ))}
    </div>
  );
}

/** A secret the server gives once. It lives in the dialog that asked for it and
 * goes with it: never in the query cache, storage or logs. */
export function ShownOnce({ label, value }: { label: string; value: string }): React.JSX.Element {
  const input = useRef<HTMLInputElement>(null);
  const [note, setNote] = useState("");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(value);
      setNote("Copied");
    } catch {
      input.current?.focus();
      input.current?.select();
      setNote("It is selected. Copy it with your keyboard.");
    }
  };
  return (
    <div className="flex flex-col gap-4">
      <Field label={label}>
        {(control) => (
          <div className="flex flex-col gap-2 sm:flex-row">
            <Input
              {...control}
              ref={input}
              readOnly
              value={value}
              className="font-mono"
              onFocus={(event) => event.currentTarget.select()}
            />
            <Button onClick={() => void copy()}>
              <Copy aria-hidden="true" />
              Copy
            </Button>
          </div>
        )}
      </Field>
      <p className="text-sm font-medium text-text">Copy it now. It can’t be shown again.</p>
      <div className="flex items-center justify-between gap-3">
        <p role="status" aria-live="polite" className="text-sm text-text-2">
          {note}
        </p>
        <DialogClose asChild>
          <Button variant="primary">Done</Button>
        </DialogClose>
      </div>
    </div>
  );
}

export const LIST = "m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0";
export const ROW = "flex flex-wrap items-center justify-between gap-3 py-3";
