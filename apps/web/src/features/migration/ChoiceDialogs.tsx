//! Change where one account or contact of the old books goes: to one that is
//! here already, or to a new one.

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import {
  migrationApi,
  type AccountChoice,
  type ImportChoices,
  type ImportReview,
  type ReviewedAccount,
  type ReviewedContact,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EntityPicker,
  Field,
  InlineError,
  Input,
  RadioGroup,
  RadioOption,
  Select,
  type PickerItem,
} from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { searchAccounts, searchParties } from "../suite/api";
import { importMessage } from "./api";

type Kind = NonNullable<Extract<AccountChoice, { action: "create" }>["kind"]>;
const KINDS: ReadonlyArray<{ value: Kind; label: string }> = [
  { value: "ASSET", label: "Asset" },
  { value: "LIABILITY", label: "Liability" },
  { value: "EQUITY", label: "Equity" },
  { value: "REVENUE", label: "Income" },
  { value: "EXPENSE", label: "Expense" },
];

/** Cancel, Save, and "Use the suggestion" for a choice made earlier. */
function Frame({
  importId,
  title,
  ready,
  choices,
  forget,
  onSaved,
  onClose,
  onCloseFocus,
  children,
}: {
  importId: string;
  title: string;
  ready: boolean;
  choices: () => ImportChoices;
  /** Set when a person chose before: hands the row back. */
  forget?: ImportChoices;
  onSaved: (review: ImportReview) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
  children: (state: { submitted: boolean; busy: boolean }) => React.ReactNode;
}): React.JSX.Element {
  const [submitted, setSubmitted] = useState(false);
  const save = useMutation({
    mutationFn: (chosen: ImportChoices) => migrationApi.choose(importId, chosen),
    onSuccess: (review) => {
      onSaved(review);
      onClose();
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title={title}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            {forget ? (
              <Button variant="ghost" disabled={save.isPending} onClick={() => save.mutate(forget)}>
                Use the suggestion
              </Button>
            ) : null}
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={save.isPending}
              onClick={() => {
                setSubmitted(true);
                if (ready) save.mutate(choices());
              }}
            >
              Save
            </Button>
          </>
        }
      >
        {children({ submitted, busy: save.isPending })}
        {save.error ? <InlineError message={importMessage(save.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

interface Shared {
  importId: string;
  onSaved: (review: ImportReview) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}

export function AccountDialog({
  account,
  ...frame
}: Shared & { account: ReviewedAccount }): React.JSX.Element {
  const book = usePrimaryBook();
  const [action, setAction] = useState<"use" | "create">(account.new ? "create" : "use");
  const [existing, setExisting] = useState<PickerItem | null>(
    !account.new && account.account_number
      ? {
          id: account.account_number,
          label: account.account_name,
          detail: account.account_number,
        }
      : null,
  );
  const [number, setNumber] = useState(account.new ? (account.account_number ?? "") : "");
  const [name, setName] = useState(account.new ? account.account_name : account.source_name);
  const [kind, setKind] = useState<Kind | null>(null);
  const use = action === "use";
  return (
    <Frame
      {...frame}
      title={`Where ${account.source_name} goes`}
      ready={use ? existing !== null : name.trim() !== ""}
      choices={() => ({
        accounts: {
          [account.key]: use
            ? { action: "use", number: existing?.detail ?? existing?.id ?? "" }
            : {
                action: "create",
                name: name.trim(),
                ...(number.trim() ? { number: number.trim() } : {}),
                ...(kind ? { kind } : {}),
              },
        },
      })}
      forget={account.chosen ? { accounts: { [account.key]: null } } : undefined}
    >
      {({ submitted, busy }) => (
        <>
          <RadioGroup
            aria-label="Goes to"
            value={action}
            onValueChange={(next) => setAction(next as "use" | "create")}
            disabled={busy}
          >
            <RadioOption value="use" title="An account here" />
            <RadioOption value="create" title="A new account" />
          </RadioGroup>
          {use ? (
            <Field
              label="Account"
              required
              error={submitted && !existing ? "Choose an account." : null}
            >
              {(control) => (
                <EntityPicker<PickerItem>
                  {...control}
                  value={existing}
                  onChange={setExisting}
                  disabled={busy}
                  search={async (q, signal) =>
                    (
                      await searchAccounts({ q: q || undefined, limit: 25 }, { signal }, book.data)
                    ).items
                      .filter((a) => a.is_active)
                      .map((a) => ({
                        id: a.id,
                        label: a.account_name,
                        detail: a.account_number,
                      }))
                  }
                  placeholder="Choose an account"
                  searchPlaceholder="Search accounts"
                  emptyText="No accounts found"
                />
              )}
            </Field>
          ) : (
            <>
              <Field
                label="Name"
                required
                error={submitted && !name.trim() ? "Enter a name." : null}
              >
                {(control) => (
                  <Input
                    {...control}
                    value={name}
                    autoComplete="off"
                    disabled={busy}
                    onChange={(event) => setName(event.target.value)}
                  />
                )}
              </Field>
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <Field label="Number">
                  {(control) => (
                    <Input
                      {...control}
                      value={number}
                      autoComplete="off"
                      placeholder="Next free number"
                      className="tabular-nums"
                      disabled={busy}
                      onChange={(event) => setNumber(event.target.value)}
                    />
                  )}
                </Field>
                <Field label="Type">
                  {(control) => (
                    <Select
                      id={control.id}
                      value={kind}
                      onValueChange={(next) => setKind(next as Kind)}
                      options={KINDS}
                      placeholder={account.source_type || "As in the file"}
                      disabled={busy}
                    />
                  )}
                </Field>
              </div>
            </>
          )}
        </>
      )}
    </Frame>
  );
}

export function ContactDialog({
  contact,
  ...frame
}: Shared & { contact: ReviewedContact }): React.JSX.Element {
  const [action, setAction] = useState<"use" | "create">(contact.new ? "create" : "use");
  const [party, setParty] = useState<PickerItem | null>(
    contact.party_id ? { id: contact.party_id, label: contact.name } : null,
  );
  const use = action === "use";
  return (
    <Frame
      {...frame}
      title={`Where ${contact.name} goes`}
      ready={!use || party !== null}
      choices={() => ({
        contacts: {
          [contact.key]: use ? { action: "use", party_id: party?.id ?? "" } : { action: "create" },
        },
      })}
      forget={contact.chosen ? { contacts: { [contact.key]: null } } : undefined}
    >
      {({ submitted, busy }) => (
        <>
          <RadioGroup
            aria-label="Goes to"
            value={action}
            onValueChange={(next) => setAction(next as "use" | "create")}
            disabled={busy}
          >
            <RadioOption value="use" title="A contact here" />
            <RadioOption value="create" title="A new contact" />
          </RadioGroup>
          {use ? (
            <Field
              label="Contact"
              required
              error={submitted && !party ? "Choose a contact." : null}
            >
              {(control) => (
                <EntityPicker<PickerItem>
                  {...control}
                  value={party}
                  onChange={setParty}
                  disabled={busy}
                  search={async (q, signal) =>
                    (await searchParties({ q: q || undefined, limit: 25 }, { signal })).items.map(
                      (p) => ({
                        id: p.party_id,
                        label: p.display_name,
                        detail: p.email ?? undefined,
                      }),
                    )
                  }
                  placeholder="Choose a contact"
                  searchPlaceholder="Search contacts"
                  emptyText="No contacts found"
                />
              )}
            </Field>
          ) : null}
        </>
      )}
    </Frame>
  );
}
