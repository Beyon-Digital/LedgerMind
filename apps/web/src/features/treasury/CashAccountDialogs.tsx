//! Which accounts a forecast starts from (`treasury.cash_accounts.declare`).
//! Counting is one step for all of a workspace's bank accounts; changing one
//! sets what is held back in it, or stops counting it.

import { useId, useRef, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { isMoneyString, type UncountedAccount } from "@finops/api-client";
import {
  Button,
  Checkbox,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  Label,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import {
  declareCashAccount,
  type CashAccountInput,
  type TreasuryAccountRow,
} from "../../lib/workbench";
import { inWords } from "../common/list";

const DECLARE = "treasury.cash_accounts.declare";

function refusal(error: unknown): string {
  const text = error instanceof Error ? error.message : "";
  return text.includes("account_double_declared")
    ? "Another account with the same ledger account is already counted."
    : inWords(error);
}

export function CountAccountsDialog({
  bookId,
  accounts,
  onClose,
  onDone,
}: {
  bookId: string;
  accounts: readonly UncountedAccount[];
  onClose: () => void;
  onDone: () => void;
}): React.JSX.Element {
  const id = useId();
  const [left, setLeft] = useState<ReadonlySet<string>>(new Set());
  const chosen = accounts.filter((a) => !left.has(a.bank_account_id));
  const attempt = useAttempt(DECLARE);
  // Trying again after a refusal sends only what has not been recorded.
  const recorded = useRef(new Set<string>());
  const save = useMutation({
    mutationFn: async () => {
      for (const account of chosen) {
        if (recorded.current.has(account.bank_account_id)) continue;
        const input: CashAccountInput = {
          cash_key: account.cash_key,
          account_id: account.account_id,
          bank_account_id: account.bank_account_id,
          role: "OPERATING_CASH",
          currency: account.currency,
          restricted_amount: "0.0000",
          restricted_reason: null,
          status: "ACTIVE",
        };
        await attempt.run(input, (key) => declareCashAccount(bookId, input, key));
        recorded.current.add(account.bank_account_id);
      }
    },
    meta: { success: "Accounts counted" },
    onSuccess: onClose,
    onSettled: onDone,
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title="Count as cash"
        size="sm"
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={save.isPending}
              disabled={chosen.length === 0}
              onClick={() => save.mutate()}
            >
              Count
            </Button>
          </>
        }
      >
        <ul aria-label="Bank accounts" className="m-0 flex list-none flex-col p-0">
          {accounts.map((account) => (
            <li key={account.bank_account_id} className="flex items-center gap-1">
              <Checkbox
                id={`${id}-${account.bank_account_id}`}
                checked={!left.has(account.bank_account_id)}
                disabled={save.isPending}
                onCheckedChange={(on) =>
                  setLeft((now) => {
                    const next = new Set(now);
                    if (on === true) next.delete(account.bank_account_id);
                    else next.add(account.bank_account_id);
                    return next;
                  })
                }
              />
              <Label
                htmlFor={`${id}-${account.bank_account_id}`}
                className="min-w-0 flex-1 truncate font-normal"
              >
                {account.name}
              </Label>
              <span className="text-sm text-text-2">{account.currency}</span>
            </li>
          ))}
        </ul>
        {save.isError ? <InlineError message={refusal(save.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

export function CashAccountDialog({
  bookId,
  account,
  onClose,
  onDone,
}: {
  bookId: string;
  account: TreasuryAccountRow;
  onClose: () => void;
  onDone: () => void;
}): React.JSX.Element {
  const counted = account.status === "ACTIVE";
  const [held, setHeld] = useState(
    /[1-9]/.test(account.restricted_amount) ? account.restricted_amount : "",
  );
  const [reason, setReason] = useState(account.restricted_reason ?? "");
  const [submitted, setSubmitted] = useState(false);
  const attempt = useAttempt(DECLARE);
  const amount = held.trim() || "0.0000";
  const problem =
    isMoneyString(amount) && !amount.startsWith("-") ? null : "Enter an amount, such as 1000.00.";
  const save = useMutation({
    mutationFn: (status: CashAccountInput["status"]) => {
      const input: CashAccountInput = {
        cash_key: account.cash_key,
        account_id: account.account_id,
        bank_account_id: account.bank_account_id,
        role: account.role,
        currency: account.currency,
        // Stopping changes nothing else, whatever is half typed here.
        restricted_amount: status === "ACTIVE" ? amount : account.restricted_amount,
        restricted_reason:
          status === "ACTIVE" ? reason.trim() || null : (account.restricted_reason ?? null),
        status,
      };
      return attempt.run(input, (key) => declareCashAccount(bookId, input, key));
    },
    meta: { success: "Cash account saved" },
    onSuccess: () => {
      onClose();
      onDone();
    },
  });
  const pending = (status: CashAccountInput["status"]) =>
    save.isPending && save.variables === status;
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title={account.cash_key}
        size="sm"
        footer={
          <>
            {counted ? (
              <Button
                pending={pending("SUSPENDED")}
                disabled={save.isPending}
                onClick={() => save.mutate("SUSPENDED")}
              >
                Stop counting
              </Button>
            ) : (
              <DialogClose asChild>
                <Button disabled={save.isPending}>Cancel</Button>
              </DialogClose>
            )}
            <Button
              type="submit"
              form="cash-account-form"
              variant="primary"
              pending={pending("ACTIVE")}
              disabled={save.isPending}
            >
              {counted ? "Save" : "Count again"}
            </Button>
          </>
        }
      >
        <form
          id="cash-account-form"
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            setSubmitted(true);
            if (!problem && !save.isPending) save.mutate("ACTIVE");
          }}
        >
          <Field label={`Held back (${account.currency})`} error={submitted ? problem : null}>
            {(control) => (
              <Input
                {...control}
                inputMode="decimal"
                autoComplete="off"
                placeholder="0.00"
                value={held}
                onChange={(event) => setHeld(event.target.value)}
              />
            )}
          </Field>
          <Field label="Reason">
            {(control) => (
              <Input
                {...control}
                autoComplete="off"
                maxLength={255}
                value={reason}
                onChange={(event) => setReason(event.target.value)}
              />
            )}
          </Field>
          {save.isError ? <InlineError message={refusal(save.error)} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}
