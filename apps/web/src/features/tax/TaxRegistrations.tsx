//! Tax registrations: which rule packs this workspace has turned on, with one
//! confirmed action each to enable, turn off, or move to a newer version. Every
//! action states what it creates or switches off before it runs.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  commandIdempotencyKey,
  taxV2Api,
  type TaxAccountRole,
  type TaxPack,
  type TaxRegistration,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  Field,
  InlineError,
  Input,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { countryName } from "./tax-model";

type Action =
  | { kind: "enable" }
  | { kind: "disable"; registration: TaxRegistration }
  | { kind: "upgrade"; registration: TaxRegistration };

const label = (r: TaxRegistration) => r.display_name ?? r.pack_id;

/** Jurisdictions of `country` that have a pack and no active registration yet. */
export function enableOptions(
  packs: readonly TaxPack[],
  registrations: readonly TaxRegistration[],
  country: string,
): Array<{ value: string; label: string; pack: TaxPack; jurisdiction: string; codes: number }> {
  const taken = new Set(
    registrations.filter((r) => r.is_active).map((r) => r.pack_id + ":" + r.jurisdiction),
  );
  const prefix = country.toUpperCase();
  const out = [];
  for (const pack of packs) {
    for (const j of pack.jurisdictions) {
      if (j.id !== prefix && !j.id.startsWith(prefix + "-")) continue;
      if (taken.has(pack.pack_id + ":" + j.id)) continue;
      out.push({
        value: pack.pack_id + ":" + j.id,
        label: `${pack.display_name} · ${j.name}`,
        pack,
        jurisdiction: j.id,
        codes: j.code_count,
      });
    }
  }
  return out;
}

/**
 * The accounts an update would add to the chart: the roles the newer version
 * posts to that the registration was never given an account for. An update
 * creates each one only where the chart does not already have its number.
 */
export function accountsAdded(
  pack: TaxPack | undefined,
  registration: TaxRegistration,
): TaxAccountRole[] {
  if (!pack) return [];
  return pack.account_roles.filter((role) => !(role.role in registration.account_map));
}

/** What an update changes, in the newer version's own words, and the accounts it adds. */
function UpdateDetails({
  pack,
  registration,
}: {
  pack: TaxPack | undefined;
  registration: TaxRegistration;
}): React.JSX.Element | null {
  const added = accountsAdded(pack, registration);
  if (!pack?.notes && added.length === 0) return null;
  return (
    <div className="flex flex-col gap-4">
      {pack?.notes ? <p className="text-sm text-text">{pack.notes}</p> : null}
      {added.length > 0 ? (
        <div className="flex flex-col gap-2">
          <p className="text-sm font-medium text-text">
            Accounts added to your chart if it does not have them
          </p>
          <ul aria-label="Accounts added" className="flex flex-col gap-1">
            {added.map((account) => (
              <li key={account.role} className="text-sm text-text-2">
                <span className="tabular-nums">{account.suggested_number}</span>{" "}
                {account.suggested_name}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  );
}

export function TaxRegistrations({
  tenant,
  country,
  notice,
}: {
  tenant: string;
  country: string;
  /** Shown once above the list, for example after a profile save enabled one. */
  notice?: string;
}): React.JSX.Element {
  const client = useQueryClient();
  const base = [...workspaceKeys.tax(tenant)];
  const registrations = useQuery({
    queryKey: [...base, "registrations"],
    queryFn: ({ signal }) => taxV2Api.registrations({ include_inactive: true }, { signal }),
    staleTime: stale.tax,
  });
  const packs = useQuery({
    queryKey: [...base, "packs"],
    queryFn: ({ signal }) => taxV2Api.packs({ signal }),
    staleTime: stale.taxPacks,
  });
  const [action, setAction] = useState<Action | null>(null);
  const [picked, setPicked] = useState("");
  const [number, setNumber] = useState("");
  const [done, setDone] = useState<string | null>(null);
  const attempt = useRef("");

  const list = registrations.data?.registrations ?? [];
  const canConfigure = registrations.data?.can_configure ?? false;
  const options = enableOptions(packs.data?.packs ?? [], list, country);
  const chosen = options.find((o) => o.value === picked);

  const run = useMutation({
    mutationFn: async (a: Action) => {
      const key = (op: string, input: unknown) =>
        commandIdempotencyKey(`${op}:${tenant}:${attempt.current}`, input);
      let result;
      if (a.kind === "enable") {
        if (!chosen) throw new Error("Choose a registration to enable.");
        const input = {
          pack_id: chosen.pack.pack_id,
          jurisdiction: chosen.jurisdiction,
          ...(number.trim() ? { registration_number: number.trim() } : {}),
        };
        result = await taxV2Api.enableRegistration(input, key("tax.registration.enable", input));
      } else if (a.kind === "disable") {
        result = await taxV2Api.disableRegistration(
          a.registration.id,
          key("tax.registration.disable", a.registration.id),
        );
      } else {
        result = await taxV2Api.upgradeRegistration(
          a.registration.id,
          key("tax.registration.upgrade", a.registration.id),
        );
      }
      if (result.receipt.state !== "SUCCEEDED")
        throw new Error(
          result.receipt.error_reason || "The change was not confirmed. Try again to recover it.",
        );
      return a;
    },
    onSuccess: async (a) => {
      setDone(
        a.kind === "enable"
          ? `${chosen?.label ?? "Registration"} is on. Its tax codes are ready to use.`
          : a.kind === "disable"
            ? `${label(a.registration)} is turned off. Posted entries keep their tax details.`
            : `${label(a.registration)} now uses the newest version.`,
      );
      setAction(null);
      setPicked("");
      setNumber("");
      await client.invalidateQueries({ queryKey: base });
    },
  });

  function begin(next: Action) {
    run.reset();
    attempt.current = `${Date.now()}-${Math.random().toString(36).slice(2)}`;
    setDone(null);
    setAction(next);
  }
  function onOpenChange(open: boolean) {
    if (run.isPending) return;
    if (!open) setAction(null);
  }

  const dialog = (() => {
    if (!action) return null;
    if (action.kind === "enable")
      return {
        title: "Enable a registration",
        description: chosen
          ? `Creates ${chosen.codes} tax codes for ${chosen.label} and any tax accounts your chart is missing. Nothing is posted.`
          : "Choose the tax system you are registered under.",
        confirm: "Enable",
        variant: "primary" as const,
        disabled: !chosen,
      };
    if (action.kind === "disable")
      return {
        title: `Turn off ${label(action.registration)}?`,
        description: `Turns off ${action.registration.active_code_count} tax codes. Entries already posted keep their tax details, and you can turn this on again.`,
        confirm: "Turn off",
        variant: "destructive-confirm" as const,
        disabled: false,
      };
    const newest = packs.data?.packs.find((p) => p.pack_id === action.registration.pack_id);
    return {
      title: `Update ${label(action.registration)}`,
      description: `Moves this registration from version ${action.registration.pack_version} to ${newest ? `version ${newest.version}` : "the newest version"}. Codes the new version no longer includes are turned off. Posted entries are unchanged.`,
      confirm: "Update",
      variant: "primary" as const,
      disabled: false,
    };
  })();

  return (
    <section aria-labelledby="tax-registrations-heading" className="mt-8 flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 id="tax-registrations-heading" className="text-xl font-semibold text-text">
          Tax registrations
        </h2>
        {canConfigure && options.length > 0 && list.length > 0 ? (
          <Button variant="secondary" onClick={() => begin({ kind: "enable" })}>
            Enable a registration
          </Button>
        ) : null}
      </div>

      {notice ? (
        <p role="status" className="text-sm text-text">
          {notice}
        </p>
      ) : null}
      {done ? (
        <p role="status" className="text-sm text-text">
          {done}
        </p>
      ) : null}

      {registrations.isPending ? (
        <div role="status" aria-label="Loading registrations" className="flex flex-col gap-2">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : registrations.error ? (
        <InlineError
          message={queryError(registrations.error)}
          action={
            <Button size="compact" onClick={() => void registrations.refetch()}>
              Try again
            </Button>
          }
        />
      ) : list.length === 0 ? (
        <EmptyState
          message={`No tax registrations are on for ${countryName(country) || "this workspace"} yet.`}
          action={
            canConfigure && options.length > 0 ? (
              <Button variant="primary" onClick={() => begin({ kind: "enable" })}>
                Enable a registration
              </Button>
            ) : undefined
          }
        />
      ) : (
        <ul className="flex flex-col">
          {list.map((r) => (
            <li
              key={r.id}
              className="flex min-h-11 flex-wrap items-center justify-between gap-3 border-b border-border py-3 last:border-b-0"
            >
              <div className="flex min-w-0 flex-col gap-1">
                <span className="text-sm font-medium text-text">
                  {label(r)} · {r.jurisdiction}
                </span>
                <span className="text-xs text-text-3">
                  {r.registration_number
                    ? `${r.registration_label ?? "Registration number"}: ${r.registration_number} · `
                    : ""}
                  Version <span className="tabular-nums">{r.pack_version}</span> ·{" "}
                  <span className="tabular-nums">{r.active_code_count}</span> active tax codes
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Badge tone={r.is_active ? "success" : "neutral"}>
                  {r.is_active ? "On" : "Off"}
                </Badge>
                {r.update_available ? <Badge tone="neutral">Update available</Badge> : null}
                {canConfigure && r.is_active && r.update_available ? (
                  <Button
                    size="compact"
                    variant="secondary"
                    onClick={() => begin({ kind: "upgrade", registration: r })}
                  >
                    Update
                  </Button>
                ) : null}
                {canConfigure && r.is_active ? (
                  <Button
                    size="compact"
                    variant="destructive"
                    onClick={() => begin({ kind: "disable", registration: r })}
                  >
                    Turn off
                  </Button>
                ) : null}
              </div>
            </li>
          ))}
        </ul>
      )}
      {!canConfigure && registrations.data ? (
        <p className="text-sm text-text-2">A workspace owner can change tax registrations.</p>
      ) : null}

      <Dialog open={action !== null} onOpenChange={onOpenChange}>
        {dialog ? (
          <DialogContent
            title={dialog.title}
            description={dialog.description}
            footer={
              <>
                <DialogClose asChild>
                  <Button variant="secondary" disabled={run.isPending}>
                    Cancel
                  </Button>
                </DialogClose>
                <Button
                  variant={dialog.variant}
                  disabled={run.isPending || dialog.disabled}
                  onClick={() => action && run.mutate(action)}
                >
                  {run.isPending ? "Working…" : dialog.confirm}
                </Button>
              </>
            }
          >
            {action?.kind === "enable" ? (
              <div className="flex flex-col gap-4">
                <Field label="Tax system">
                  {(control) => (
                    <Select
                      id={control.id}
                      aria-describedby={control["aria-describedby"]}
                      value={picked}
                      onValueChange={setPicked}
                      options={options.map((o) => ({ value: o.value, label: o.label }))}
                      placeholder="Choose a tax system"
                    />
                  )}
                </Field>
                <Field
                  label={chosen?.pack.registration_label ?? "Registration number"}
                  help="Optional. You can add it later."
                >
                  {(control) => (
                    <Input
                      {...control}
                      value={number}
                      maxLength={63}
                      onChange={(event) => setNumber(event.target.value)}
                    />
                  )}
                </Field>
                {chosen?.pack.approximate ? (
                  <p className="text-sm text-text-2">
                    These rates are bundled defaults. Check them against current law before you rely
                    on them, because local or combined rates may differ.
                  </p>
                ) : null}
              </div>
            ) : null}
            {action?.kind === "upgrade" ? (
              <UpdateDetails
                pack={packs.data?.packs.find((p) => p.pack_id === action.registration.pack_id)}
                registration={action.registration}
              />
            ) : null}
            {run.isError ? <InlineError message={queryError(run.error)} /> : null}
          </DialogContent>
        ) : null}
      </Dialog>
    </section>
  );
}
