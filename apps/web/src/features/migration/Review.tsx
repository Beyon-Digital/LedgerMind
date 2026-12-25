//! What posting would do, before anything is written: what is created, the
//! totals, everything that does not add up, and where each account and contact
//! goes. All figures are the server's.

import { useState } from "react";
import { useInfiniteQuery, type UseQueryResult } from "@tanstack/react-query";
import { CircleAlert } from "@finops/ui/icons";
import {
  formatAmount,
  migrationApi,
  type ImportReview,
  type ReviewedAccount,
  type ReviewedContact,
  type ReviewedItem,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Disclosure,
  InlineError,
  Label,
  PaginationLoadMore,
  SectionTitle,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@finops/ui/primitives";

import { useBaseCurrency } from "../../lib/base-currency";
import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { useActiveTenant } from "../../lib/ui-hooks";
import { LoadFailed, Loading, counted } from "../setup/parts";
import { AccountDialog, ContactDialog } from "./ChoiceDialogs";
import { importKeys, importMessage } from "./api";

const LIST = "m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0";
const PAGE_SIZE = 100;
const day = (iso: string): string => formatDate(iso, { dateStyle: "medium" }) ?? iso;

type ListName = "accounts" | "contacts" | "invoices" | "bills";

/** One of the review's long lists, a page at a time. The digest is in the key,
 * so a changed plan is never shown from the pages of an old one. */
function useReviewList<L extends ListName>(
  importId: string,
  list: L,
  digest: string,
  onlyNew: boolean,
) {
  const tenant = useActiveTenant();
  return useInfiniteQuery({
    queryKey: [...importKeys.review(tenant, importId), list, digest, onlyNew],
    initialPageParam: 0,
    queryFn: ({ pageParam, signal }) =>
      migrationApi.reviewList(
        importId,
        list,
        { offset: pageParam, limit: PAGE_SIZE, ...(onlyNew ? { new: true } : {}) },
        { signal },
      ),
    getNextPageParam: (last) => {
      const next = last.offset + last.items.length;
      return last.items.length > 0 && next < last.total ? next : undefined;
    },
  });
}

function NewOnly({
  what,
  checked,
  onChange,
}: {
  what: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}): React.JSX.Element {
  const id = `import-new-${what}`;
  return (
    <div className="flex items-center justify-end gap-3">
      <Label htmlFor={id} className="font-normal">
        New {what} only
      </Label>
      <Switch id={id} checked={checked} onCheckedChange={onChange} />
    </div>
  );
}

function ReviewList<L extends ListName, Row>({
  importId,
  list,
  digest,
  onlyNew = false,
  empty,
  label,
  rowKey,
  children,
}: {
  importId: string;
  list: L;
  digest: string;
  onlyNew?: boolean;
  empty: string;
  label: string;
  rowKey: (row: Row, index: number) => string;
  children: (row: Row) => React.ReactNode;
}): React.JSX.Element {
  const query = useReviewList(importId, list, digest, onlyNew);
  if (query.isPending) return <Loading label={`Loading ${label.toLowerCase()}`} />;
  const rows = (query.data?.pages.flatMap((page) => page.items) ?? []) as unknown as Row[];
  if (query.isError && rows.length === 0)
    return <LoadFailed message={importMessage(query.error)} onRetry={() => void query.refetch()} />;
  if (rows.length === 0) return <p className="text-sm text-text-2">{empty}</p>;
  return (
    <>
      <ul aria-label={label} className={LIST}>
        {rows.map((row, index) => (
          <li
            key={rowKey(row, index)}
            className="flex min-h-11 items-center justify-between gap-3 py-3"
          >
            {children(row)}
          </li>
        ))}
      </ul>
      {query.isError ? <InlineError message={importMessage(query.error)} /> : null}
      <PaginationLoadMore
        hasMore={query.hasNextPage}
        pending={query.isFetchingNextPage}
        onLoadMore={() => void query.fetchNextPage()}
        label="Show more"
      />
    </>
  );
}

function Goes({
  to,
  created,
  chosen,
}: {
  to: string | null;
  created: boolean;
  chosen: boolean;
}): React.JSX.Element {
  return (
    <span className="flex flex-wrap items-center gap-2 text-sm text-text-2">
      {to === null ? (
        <span className="flex items-center gap-2 font-medium text-text">
          <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
          Choose where it goes
        </span>
      ) : (
        <span>
          {created ? "New: " : "Goes to "}
          {to}
        </span>
      )}
      {chosen ? <Badge>Your choice</Badge> : null}
    </span>
  );
}

function OpenItems({
  importId,
  list,
  digest,
  currency,
}: {
  importId: string;
  list: "invoices" | "bills";
  digest: string;
  currency: string | null;
}): React.JSX.Element {
  return (
    <ReviewList<typeof list, ReviewedItem>
      importId={importId}
      list={list}
      digest={digest}
      empty="None still open"
      label={list === "invoices" ? "Unpaid invoices" : "Unpaid bills"}
      rowKey={(row, index) => `${row.contact ?? ""}:${row.reference}:${index}`}
    >
      {(row) => (
        <>
          <span className="flex min-w-0 flex-col gap-1">
            <span className="text-sm font-medium text-text">{row.reference || "No number"}</span>
            <span className="text-sm text-text-2">
              {row.contact ?? "No contact"} · {day(row.date)}, due {day(row.due_date)}
            </span>
          </span>
          <span className="whitespace-nowrap text-sm tabular-nums text-text">
            {formatAmount(row.amount, currency)}
          </span>
        </>
      )}
    </ReviewList>
  );
}

function Totals({
  review,
  currency,
}: {
  review: ImportReview;
  currency: string | null;
}): React.JSX.Element {
  const { totals } = review;
  const same = (a: string, b: string) => a === b;
  const rows: Array<[label: string, value: string, note: string | null]> = [
    ["Debits", totals.debit, null],
    ["Credits", totals.credit, null],
    [
      "Difference",
      totals.difference,
      /^-?0+(\.0+)?$/.test(totals.difference) ? "Balanced" : "Must be nothing",
    ],
    [
      "Unpaid invoices",
      totals.receivables,
      same(totals.receivables, totals.receivable_control)
        ? "Matches the customers’ balance"
        : `The customers’ balance is ${formatAmount(totals.receivable_control, currency)}`,
    ],
    [
      "Unpaid bills",
      totals.payables,
      same(totals.payables, totals.payable_control)
        ? "Matches the suppliers’ balance"
        : `The suppliers’ balance is ${formatAmount(totals.payable_control, currency)}`,
    ],
  ];
  return (
    <dl className="flex flex-col divide-y divide-border border-y border-border">
      {rows.map(([label, value, note]) => (
        <div key={label} className="flex items-baseline justify-between gap-4 py-2">
          <dt className="flex flex-col text-sm text-text">
            {label}
            {note ? <span className="text-xs text-text-2">{note}</span> : null}
          </dt>
          <dd className="m-0 whitespace-nowrap text-sm tabular-nums text-text">
            {formatAmount(value, currency)}
          </dd>
        </div>
      ))}
    </dl>
  );
}

const roles = (contact: ReviewedContact): string =>
  [contact.customer ? "Customer" : null, contact.vendor ? "Supplier" : null]
    .filter(Boolean)
    .join(" and ");

export function Review({
  importId,
  query,
  onChosen,
}: {
  importId: string;
  query: UseQueryResult<ImportReview>;
  /** The review as a changed choice leaves it. */
  onChosen: (review: ImportReview) => void;
}): React.JSX.Element {
  const currency = useBaseCurrency();
  const opener = useOpener();
  const [newAccounts, setNewAccounts] = useState(false);
  const [newContacts, setNewContacts] = useState(false);
  const [open, setOpen] = useState<
    { kind: "account"; row: ReviewedAccount } | { kind: "contact"; row: ReviewedContact } | null
  >(null);
  const show = (next: NonNullable<typeof open>) => {
    opener.remember();
    setOpen(next);
  };
  if (query.isPending) return <Loading label="Working out the review" />;
  if (query.error || !query.data)
    return <LoadFailed message={importMessage(query.error)} onRetry={() => void query.refetch()} />;
  const review = query.data;
  const hidden = review.problem_count - review.problems.length;
  const shared = {
    importId,
    onSaved: onChosen,
    onClose: () => setOpen(null),
    onCloseFocus: opener.restore,
  };
  return (
    <div className="flex flex-col gap-6" aria-busy={query.isFetching}>
      {review.problems.length > 0 ? (
        <section aria-labelledby="import-problems" className="flex flex-col gap-3">
          <SectionTitle id="import-problems" icon="warning">
            {counted(review.problem_count, "thing")} to fix first
          </SectionTitle>
          <ul aria-label="To fix first" className={LIST}>
            {review.problems.map((problem, index) => (
              <li key={index} className="flex items-start gap-2 py-2 text-sm text-text">
                <CircleAlert aria-hidden="true" className="mt-px size-4 shrink-0 stroke-icon" />
                <span>{problem}</span>
              </li>
            ))}
          </ul>
          {hidden > 0 ? <p className="text-sm text-text-2">And {hidden} more</p> : null}
        </section>
      ) : null}

      <section aria-labelledby="import-creates" className="flex flex-col gap-3">
        <SectionTitle id="import-creates" icon="check">
          What posting creates
        </SectionTitle>
        <ul aria-label="What posting creates" className={LIST}>
          {[
            `${counted(review.accounts.new, "new account")} of ${review.accounts.all}`,
            `${counted(review.contacts.new, "new contact")} of ${review.contacts.all}`,
            counted(review.open_invoices, "unpaid invoice"),
            counted(review.open_bills, "unpaid bill"),
            "1 opening journal",
          ].map((line) => (
            <li key={line} className="py-2 text-sm tabular-nums text-text">
              {line}
            </li>
          ))}
        </ul>
        <Totals review={review} currency={currency} />
        {review.notes.map((note, index) => (
          <p key={index} className="text-sm text-text-2">
            {note}
          </p>
        ))}
        {review.advance_count > 0 ? (
          <Disclosure
            summary={`${counted(review.advance_count, "contact")} in credit, moved to an advance account`}
          >
            <ul aria-label="Contacts in credit" className={LIST}>
              {review.advances.map((advance, index) => (
                <li key={index} className="flex items-baseline justify-between gap-4 py-2 text-sm">
                  <span className="text-text">
                    {advance.contact}
                    <span className="text-text-2">
                      {" "}
                      · {advance.reference} · account {advance.account_number}
                    </span>
                  </span>
                  <span className="whitespace-nowrap tabular-nums text-text">
                    {formatAmount(advance.amount, currency)}
                  </span>
                </li>
              ))}
            </ul>
          </Disclosure>
        ) : null}
      </section>

      <section aria-label="Everything in the import">
        <Tabs defaultValue="accounts" className="flex flex-col gap-4">
          <TabsList aria-label="Everything in the import">
            <TabsTrigger value="accounts">Accounts</TabsTrigger>
            <TabsTrigger value="contacts">Contacts</TabsTrigger>
            <TabsTrigger value="invoices">Invoices</TabsTrigger>
            <TabsTrigger value="bills">Bills</TabsTrigger>
          </TabsList>
          <TabsContent value="accounts" className="flex flex-col gap-3">
            <NewOnly what="accounts" checked={newAccounts} onChange={setNewAccounts} />
            <ReviewList<"accounts", ReviewedAccount>
              importId={importId}
              list="accounts"
              digest={review.digest}
              onlyNew={newAccounts}
              empty={newAccounts ? "No new accounts" : "No accounts in these files"}
              label="Accounts"
              rowKey={(row) => row.key}
            >
              {(row) => (
                <>
                  <span className="flex min-w-0 flex-col gap-1">
                    <span className="text-sm font-medium text-text">
                      {row.source_number ? (
                        <span className="tabular-nums text-text-3">{row.source_number} </span>
                      ) : null}
                      {row.source_name}
                    </span>
                    <Goes
                      to={
                        row.account_number === null
                          ? null
                          : `${row.account_number} ${row.account_name}`
                      }
                      created={row.new}
                      chosen={row.chosen}
                    />
                  </span>
                  <span className="flex items-center gap-3">
                    <span className="whitespace-nowrap text-sm tabular-nums text-text">
                      {formatAmount(row.balance, currency)}
                    </span>
                    <Button
                      size="compact"
                      aria-label={`Change where ${row.source_name} goes`}
                      onClick={() => show({ kind: "account", row })}
                    >
                      Change
                    </Button>
                  </span>
                </>
              )}
            </ReviewList>
          </TabsContent>
          <TabsContent value="contacts" className="flex flex-col gap-3">
            <NewOnly what="contacts" checked={newContacts} onChange={setNewContacts} />
            <ReviewList<"contacts", ReviewedContact>
              importId={importId}
              list="contacts"
              digest={review.digest}
              onlyNew={newContacts}
              empty={newContacts ? "No new contacts" : "No contacts in these files"}
              label="Contacts"
              rowKey={(row) => row.key}
            >
              {(row) => (
                <>
                  <span className="flex min-w-0 flex-col gap-1">
                    <span className="text-sm font-medium text-text">{row.name}</span>
                    <span className="flex flex-wrap items-center gap-2 text-sm text-text-2">
                      {[roles(row), row.new ? "New" : "Already here", row.notes]
                        .filter(Boolean)
                        .join(" · ")}
                      {row.chosen ? <Badge>Your choice</Badge> : null}
                    </span>
                  </span>
                  <Button
                    size="compact"
                    aria-label={`Change where ${row.name} goes`}
                    onClick={() => show({ kind: "contact", row })}
                  >
                    Change
                  </Button>
                </>
              )}
            </ReviewList>
          </TabsContent>
          <TabsContent value="invoices">
            <OpenItems
              importId={importId}
              list="invoices"
              digest={review.digest}
              currency={currency}
            />
          </TabsContent>
          <TabsContent value="bills">
            <OpenItems
              importId={importId}
              list="bills"
              digest={review.digest}
              currency={currency}
            />
          </TabsContent>
        </Tabs>
      </section>
      {open?.kind === "account" ? (
        <AccountDialog key={open.row.key} account={open.row} {...shared} />
      ) : open?.kind === "contact" ? (
        <ContactDialog key={open.row.key} contact={open.row} {...shared} />
      ) : null}
    </div>
  );
}
