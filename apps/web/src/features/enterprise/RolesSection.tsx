//! Roles the workspace defines: a name and what it lets somebody do, in plain
//! words. Changing one changes it for everybody who holds it.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus } from "@finops/ui/icons";
import {
  EXTRA_SCOPE_LABELS,
  capabilityLabel,
  enterpriseApi,
  type CustomRole,
  type WorkspaceRoles,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  Select,
} from "@finops/ui/primitives";

import { useOpener } from "../../lib/opener";
import { useActiveTenant } from "../../lib/ui-hooks";
import { roleLabel } from "../settings/team-roles";
import { suiteKeys } from "../suite/api";
import { enterpriseKeys, enterpriseMessage } from "./api";
import { CapabilityChoices, Choice, LIST, LoadFailed, Loading, ROW, Section } from "./parts";

const NOTHING = "none";
type Held = CustomRole & { people: number };

export function useWorkspaceRoles(enabled: boolean) {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: enterpriseKeys.roles(tenant),
    queryFn: ({ signal }) => enterpriseApi.roles({ signal }),
    enabled,
    retry: false,
  });
}

const people = (count: number) =>
  count === 0 ? "Nobody has it" : `${count} ${count === 1 ? "person has" : "people have"} it`;

const scopeLabel = (scope: string) =>
  EXTRA_SCOPE_LABELS[scope as keyof typeof EXTRA_SCOPE_LABELS] ?? scope;

function RoleDialog({
  role,
  roles,
  onClose,
  onCloseFocus,
}: {
  role: Held | null;
  roles: WorkspaceRoles;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [name, setName] = useState(role?.name ?? "");
  const [description, setDescription] = useState(role?.description ?? "");
  const [chosen, setChosen] = useState<string[]>(role?.capabilities ?? []);
  const [extra, setExtra] = useState<string[]>(role?.extra_scopes ?? []);
  const [from, setFrom] = useState(NOTHING);
  const [touched, setTouched] = useState(false);
  const save = useMutation({
    meta: { success: role ? "Role saved" : "Role created" },
    mutationFn: async () => {
      const input = {
        name: name.trim(),
        description: description.trim() || null,
        capabilities: chosen,
        extra_scopes: extra,
      };
      if (role) await enterpriseApi.updateRole(role.id, role.version, input);
      else await enterpriseApi.createRole(input);
      await Promise.all([
        client.invalidateQueries({ queryKey: enterpriseKeys.all(tenant) }),
        client.invalidateQueries({ queryKey: suiteKeys.members() }),
      ]);
    },
    onSuccess: onClose,
  });
  const submit = () => {
    setTouched(true);
    if (name.trim() && chosen.length > 0) save.mutate();
  };
  const busy = save.isPending;
  return (
    <Dialog open onOpenChange={(open) => (!open && !busy ? onClose() : undefined)}>
      <DialogContent
        title={role ? "Edit role" : "New role"}
        description={
          role && role.people > 0
            ? `${people(role.people)}. A change applies to them at once.`
            : undefined
        }
        size="lg"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={busy}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={busy} onClick={submit}>
              {role ? "Save" : "Create role"}
            </Button>
          </>
        }
      >
        <form
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <Field label="Name" required error={touched && !name.trim() ? "Enter a name." : null}>
            {(control) => (
              <Input
                {...control}
                value={name}
                maxLength={60}
                autoComplete="off"
                disabled={busy}
                onChange={(event) => setName(event.target.value)}
              />
            )}
          </Field>
          <Field label="Description">
            {(control) => (
              <Input
                {...control}
                value={description}
                maxLength={200}
                autoComplete="off"
                disabled={busy}
                onChange={(event) => setDescription(event.target.value)}
              />
            )}
          </Field>
          {role ? null : (
            <Field label="Start from">
              {(control) => (
                <Select
                  id={control.id}
                  value={from}
                  disabled={busy}
                  onValueChange={(next) => {
                    setFrom(next);
                    const base = roles.built_in.find((r) => r.role === next);
                    setChosen(
                      base ? roles.capabilities.filter((c) => base.capabilities.includes(c)) : [],
                    );
                  }}
                  options={[
                    { value: NOTHING, label: "Nothing" },
                    ...roles.built_in.map((r) => ({ value: r.role, label: roleLabel(r.role) })),
                  ]}
                />
              )}
            </Field>
          )}
          <CapabilityChoices
            capabilities={roles.capabilities}
            value={chosen}
            onChange={setChosen}
            disabled={busy}
          />
          {roles.extra_scopes.length > 0 ? (
            <fieldset className="m-0 min-w-0 border-0 p-0">
              <legend className="p-0 text-sm font-medium text-text">Tax and Copilot</legend>
              <div className="grid grid-cols-1 sm:grid-cols-2">
                {roles.extra_scopes.map((scope) => (
                  <Choice
                    key={scope}
                    label={scopeLabel(scope)}
                    checked={extra.includes(scope)}
                    disabled={busy}
                    onChange={(checked) =>
                      setExtra((prev) =>
                        checked ? [...prev, scope] : prev.filter((held) => held !== scope),
                      )
                    }
                  />
                ))}
              </div>
            </fieldset>
          ) : null}
          {touched && chosen.length === 0 ? (
            <InlineError message="Choose at least one thing this role can do." />
          ) : null}
          {save.error ? <InlineError message={enterpriseMessage(save.error)} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}

function ArchiveDialog({
  role,
  onClose,
  onCloseFocus,
}: {
  role: Held;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const archive = useMutation({
    meta: { success: "Role archived" },
    mutationFn: async () => {
      await enterpriseApi.archiveRole(role.id, role.version);
      await client.invalidateQueries({ queryKey: enterpriseKeys.roles(tenant) });
    },
    onSuccess: onClose,
  });
  return (
    <Dialog open onOpenChange={(open) => (!open && !archive.isPending ? onClose() : undefined)}>
      <DialogContent
        title={`Archive ${role.name}?`}
        description="It can no longer be given to anyone."
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={archive.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="destructive-confirm"
              pending={archive.isPending}
              onClick={() => archive.mutate()}
            >
              Archive
            </Button>
          </>
        }
      >
        {archive.error ? <InlineError message={enterpriseMessage(archive.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

export function RolesSection(): React.JSX.Element {
  const query = useWorkspaceRoles(true);
  const opener = useOpener();
  const [open, setOpen] = useState<
    { kind: "edit"; role: Held | null } | { kind: "archive"; role: Held } | null
  >(null);
  const show = (next: NonNullable<typeof open>) => {
    opener.remember();
    setOpen(next);
  };
  const roles = query.data;
  return (
    <Section
      title="Your own roles"
      icon="shield"
      action={
        <Button disabled={!roles} onClick={() => show({ kind: "edit", role: null })}>
          <Plus aria-hidden="true" />
          New role
        </Button>
      }
    >
      {query.isPending ? (
        <Loading label="Loading roles" />
      ) : !roles ? (
        <LoadFailed what="your roles" onRetry={() => void query.refetch()} />
      ) : roles.custom.length === 0 ? (
        <p className="text-sm text-text-2">None yet</p>
      ) : (
        <ul aria-label="Your own roles" className={LIST}>
          {roles.custom.map((role) => (
            <li key={role.id} className={ROW}>
              <div className="flex min-w-0 grow basis-1/2 flex-col gap-1">
                <span className="text-base font-medium text-text">{role.name}</span>
                <span className="text-sm text-text-2">
                  {[role.description, people(role.people)].filter(Boolean).join(" · ")}
                </span>
                <span className="text-sm text-text-3">
                  {[
                    ...role.capabilities.map(capabilityLabel),
                    ...role.extra_scopes.map(scopeLabel),
                  ].join(", ")}
                </span>
              </div>
              <div className="flex gap-2">
                <Button
                  size="compact"
                  aria-label={`Edit ${role.name}`}
                  onClick={() => show({ kind: "edit", role })}
                >
                  Edit
                </Button>
                <Button
                  size="compact"
                  variant="ghost"
                  aria-label={`Archive ${role.name}`}
                  onClick={() => show({ kind: "archive", role })}
                >
                  Archive
                </Button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {roles && open?.kind === "edit" ? (
        <RoleDialog
          role={open.role}
          roles={roles}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : open?.kind === "archive" ? (
        <ArchiveDialog
          role={open.role}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </Section>
  );
}
