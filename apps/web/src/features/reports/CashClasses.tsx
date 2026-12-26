//! Where each balance sheet account sits on the cash-flow statement. The ones
//! nobody chose are listed under the statement, each with a way to change it;
//! every account is a dialog away.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CASH_CLASSES,
  reports,
  type CashClass,
  type CashClassSource,
  type CashFlowStatement,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  SectionTitle,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { useOpener } from "../../lib/opener";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useMay } from "../payment-runs/parts";
import { CASH_CLASS_LABELS, CASH_SOURCE_WORDS, budgetRefusal } from "./words";

interface Placed {
  account_id: string;
  account_number: string;
  account_name: string;
  cash_class: CashClass;
  source: CashClassSource;
}

const OPTIONS = CASH_CLASSES.map((value) => ({ value, label: CASH_CLASS_LABELS[value] }));

function ChangeForm({
  account,
  onDone,
  onBack,
}: {
  account: Placed;
  onDone: () => void;
  onBack: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [value, setValue] = useState<CashClass>(account.cash_class);
  const attempt = useAttempt("reporting.cash_flow.classify");
  const save = useMutation({
    meta: { success: "Account moved" },
    mutationFn: async () => {
      const input = { account_id: account.account_id, cash_class: value };
      await attempt.hold(input, (key) => reports.setCashClass(input, key));
      await client.invalidateQueries({ queryKey: workspaceKeys.reports(tenant) });
    },
    onSuccess: onDone,
  });
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        save.mutate();
      }}
    >
      <Field label="Shown under">
        {(control) => (
          <Select
            id={control.id}
            value={value}
            onValueChange={(next) => setValue(next as CashClass)}
            options={OPTIONS}
            disabled={save.isPending}
          />
        )}
      </Field>
      <p className="text-sm text-text-2">This changes every period, past ones too.</p>
      {save.error ? <InlineError message={budgetRefusal(save.error)} /> : null}
      <div className="flex justify-end gap-2">
        <Button disabled={save.isPending} onClick={onBack}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" pending={save.isPending}>
          Save
        </Button>
      </div>
    </form>
  );
}

const nameOf = (account: Placed) => `${account.account_number} ${account.account_name}`;

function AccountRow({
  account,
  onChange,
}: {
  account: Placed;
  onChange?: () => void;
}): React.JSX.Element {
  return (
    <li className="flex items-center justify-between gap-3 py-3">
      <span className="flex min-w-0 flex-col gap-1">
        <span className="text-sm font-medium text-text">
          <span className="tabular-nums">{account.account_number}</span> {account.account_name}
        </span>
        <span className="text-sm text-text-2">
          {CASH_CLASS_LABELS[account.cash_class]} · {CASH_SOURCE_WORDS[account.source]}
        </span>
      </span>
      {onChange ? (
        <Button size="compact" aria-label={`Move ${nameOf(account)}`} onClick={onChange}>
          Change
        </Button>
      ) : null}
    </li>
  );
}

const LIST = "m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0";

function AllAccounts({ onChoose }: { onChoose: (account: Placed) => void }): React.JSX.Element {
  const tenant = useActiveTenant();
  const [search, setSearch] = useState("");
  const query = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "cash-classes"],
    queryFn: ({ signal }) => reports.cashClasses({ signal }),
    staleTime: stale.reports,
  });
  if (query.isPending) return <Skeleton className="h-16 w-full" />;
  if (query.error)
    return (
      <InlineError
        message="Couldn’t load the accounts."
        action={
          <Button size="compact" onClick={() => void query.refetch()}>
            Try again
          </Button>
        }
      />
    );
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const found = query.data.filter((account) =>
    words.every((word) => nameOf(account).toLowerCase().includes(word)),
  );
  return (
    <div className="flex flex-col gap-3">
      <Input
        type="search"
        aria-label="Search accounts"
        placeholder="Search accounts"
        value={search}
        onChange={(event) => setSearch(event.target.value)}
      />
      {found.length === 0 ? (
        <p className="text-sm text-text-2">No matches</p>
      ) : (
        <ul aria-label="All accounts" className={LIST}>
          {found.map((account) => (
            <AccountRow
              key={account.account_id}
              account={account}
              onChange={() => onChoose(account)}
            />
          ))}
        </ul>
      )}
    </div>
  );
}

export function CashClasses({ statement }: { statement: CashFlowStatement }): React.JSX.Element {
  const may = useMay()("period:close");
  const opener = useOpener();
  const [open, setOpen] = useState<"all" | Placed | null>(null);
  /** Came from the full list, so Cancel goes back to it. */
  const [fromAll, setFromAll] = useState(false);
  const defaulted = statement.defaulted_accounts;
  const show = (next: "all" | Placed) => {
    if (open === null) opener.remember();
    setFromAll(open === "all");
    setOpen(next);
  };
  const back = () => setOpen(fromAll ? "all" : null);
  return (
    <section
      aria-labelledby="cash-classes"
      className="reports-no-print flex max-w-reading flex-col gap-3"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SectionTitle id="cash-classes" icon="accounting">
          Where accounts are shown
        </SectionTitle>
        {may ? (
          <Button size="compact" onClick={() => show("all")}>
            All accounts
          </Button>
        ) : null}
      </div>
      {defaulted.length === 0 ? (
        <p className="text-sm text-text-2">Every account here was placed by someone.</p>
      ) : (
        <>
          <p className="text-sm text-text-2">Nobody has chosen a place for these</p>
          <ul aria-label="Accounts nobody placed" className={LIST}>
            {defaulted.map((account) => (
              <AccountRow
                key={account.account_id}
                account={account}
                onChange={may ? () => show(account) : undefined}
              />
            ))}
          </ul>
        </>
      )}
      <Dialog open={open !== null} onOpenChange={(next) => !next && setOpen(null)}>
        {open === "all" ? (
          <DialogContent
            title="Where accounts are shown"
            size="lg"
            onCloseAutoFocus={opener.restore}
            footer={
              <DialogClose asChild>
                <Button variant="primary">Done</Button>
              </DialogClose>
            }
          >
            <AllAccounts onChoose={show} />
          </DialogContent>
        ) : open ? (
          <DialogContent title={nameOf(open)} size="sm" onCloseAutoFocus={opener.restore}>
            <ChangeForm key={open.account_id} account={open} onDone={back} onBack={back} />
          </DialogContent>
        ) : null}
      </Dialog>
    </section>
  );
}
