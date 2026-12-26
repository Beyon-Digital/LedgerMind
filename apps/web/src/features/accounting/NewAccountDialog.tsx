//! A new account in the chart (`core.accounts.upsert`): its type, number and
//! name. The server saves by number, so a number already in use would change that
//! account instead of adding one: it is refused here first.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  ChoiceTiles,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
} from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { activeTenantId } from "../../lib/active-workspace";
import { useAttempt } from "../../lib/attempt";
import { invalidateLedgerWrites } from "../../lib/query";
import { inWords } from "../common/list";
import { ACCOUNT_TYPES } from "./accountTypes";

export function NewAccountDialog({
  taken,
  onClose,
  returnFocusRef,
}: {
  /** The numbers already in the chart. */
  taken: readonly string[];
  onClose: () => void;
  returnFocusRef?: React.RefObject<HTMLElement | null>;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [number, setNumber] = useState("");
  const [name, setName] = useState("");
  const [type, setType] = useState<string>("ASSET");
  const [submitted, setSubmitted] = useState(false);
  const attempt = useAttempt("core.accounts.upsert");
  const save = useMutation({
    mutationFn: () => {
      const account = {
        account_number: number.trim(),
        account_name: name.trim(),
        account_type: type,
      };
      return attempt.run(account, (key) => accountingApi.upsertAccount(account, key));
    },
    meta: { success: "Account created" },
    onSuccess: async () => {
      onClose();
      await invalidateLedgerWrites(queryClient, activeTenantId() ?? "default");
    },
  });
  const errors = {
    number: !number.trim()
      ? "Enter a number."
      : taken.includes(number.trim())
        ? "Another account has this number."
        : null,
    name: name.trim() ? null : "Enter a name.",
  };
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title="New account"
        onCloseAutoFocus={(event) => {
          if (!returnFocusRef?.current?.isConnected) return;
          event.preventDefault();
          returnFocusRef.current.focus();
        }}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              type="submit"
              form="new-account-form"
              variant="primary"
              pending={save.isPending}
            >
              Create account
            </Button>
          </>
        }
      >
        <form
          id="new-account-form"
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            setSubmitted(true);
            if (!errors.number && !errors.name && !save.isPending) save.mutate();
          }}
        >
          <ChoiceTiles<string>
            label="Type"
            value={type}
            options={ACCOUNT_TYPES}
            onChange={setType}
            className="md:grid-cols-3 lg:grid-cols-3"
          />
          <Field label="Account number" required error={submitted ? errors.number : null}>
            {(control) => (
              <Input
                {...control}
                value={number}
                autoComplete="off"
                onChange={(event) => setNumber(event.target.value)}
              />
            )}
          </Field>
          <Field label="Account name" required error={submitted ? errors.name : null}>
            {(control) => (
              <Input
                {...control}
                value={name}
                autoComplete="off"
                onChange={(event) => setName(event.target.value)}
              />
            )}
          </Field>
          {save.isError ? <InlineError message={inWords(save.error)} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}
