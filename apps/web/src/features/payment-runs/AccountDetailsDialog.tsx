//! Our own account's number, which payment files are paid from
//! (`banking.account.store_details`). The server seals it: it is sent once from
//! here, goes into no key and no cache, and can never be read back. The field is
//! emptied as soon as the server answers.

import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { paymentRuns } from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { getOperationAvailability } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { accountNumberError, routingCodeError, strip, vaultNotice } from "../suite/AddPayeeDialog";
import { suiteKeys } from "../suite/api";
import { runKeys } from "./parts";
import { runRefusal } from "./words";

const STORE = "banking.account.store_details";

export function AccountDetailsDialog({
  account,
  onClose,
  onCloseFocus,
}: {
  account: { bank_account_id: string; name: string };
  onClose: () => void;
  onCloseFocus?: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [number, setNumber] = useState("");
  const [routing, setRouting] = useState("");
  const [holder, setHolder] = useState("");
  const [submitted, setSubmitted] = useState(false);
  // The key names the edit, never the number: a key made from the number would
  // carry a trace of it.
  const edit = useRef(0);
  const attempt = useAttempt(STORE);
  useEffect(() => () => setNumber(""), []);

  const availability = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "capabilities", STORE],
    queryFn: ({ signal }) => getOperationAvailability(STORE, { signal }),
    staleTime: stale.feed,
    retry: false,
  });
  const blocked = vaultNotice(availability.data?.reason);
  const errors = {
    number: accountNumberError(number),
    routing: routingCodeError(routing),
    holder: holder.trim().length > 120 ? "Use up to 120 characters." : null,
  };
  const save = useMutation({
    mutationFn: () =>
      attempt.hold([account.bank_account_id, edit.current], (key) =>
        paymentRuns.storeBankAccountDetails(
          {
            bank_account_id: account.bank_account_id,
            account_number: strip(number),
            routing_code: strip(routing) || undefined,
            account_holder: holder.trim() || undefined,
          },
          key,
        ),
      ),
    meta: { success: "Account details stored" },
    onSuccess: () => {
      setNumber("");
      onClose();
      void client.invalidateQueries({ queryKey: runKeys.all(tenant) });
      void client.invalidateQueries({ queryKey: suiteKeys.bankAccounts() });
    },
  });
  const change = (set: (value: string) => void) => (event: React.ChangeEvent<HTMLInputElement>) => {
    edit.current += 1;
    if (save.isError) save.reset();
    set(event.target.value);
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title="Account details"
        description={account.name}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              type="submit"
              form="account-details-form"
              variant="primary"
              pending={save.isPending}
              disabled={blocked !== null}
            >
              Save
            </Button>
          </>
        }
      >
        <form
          id="account-details-form"
          noValidate
          autoComplete="off"
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            setSubmitted(true);
            if (errors.number || errors.routing || errors.holder || blocked || save.isPending)
              return;
            save.mutate();
          }}
        >
          {blocked ? <InlineError message={blocked} /> : null}
          <Field label="Account number" required error={submitted ? errors.number : null}>
            {(control) => (
              <Input
                {...control}
                value={number}
                autoComplete="off"
                spellCheck={false}
                autoCapitalize="characters"
                onChange={change(setNumber)}
              />
            )}
          </Field>
          <Field label="IFSC or SWIFT code" error={submitted ? errors.routing : null}>
            {(control) => (
              <Input
                {...control}
                value={routing}
                autoComplete="off"
                spellCheck={false}
                autoCapitalize="characters"
                onChange={change(setRouting)}
              />
            )}
          </Field>
          <Field label="Account holder" error={submitted ? errors.holder : null}>
            {(control) => (
              <Input {...control} value={holder} autoComplete="off" onChange={change(setHolder)} />
            )}
          </Field>
          {save.isError ? <InlineError message={runRefusal(save.error)} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}
