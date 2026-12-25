//! Categorize one bank line (`banking.line.categorize`): the account it belongs
//! to, optionally who it was with, and a memo. One line says what posting will
//! do. The key is the content's own, so a retry never posts twice; it moves only
//! after the server records a refusal.

import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { formatAmount, purchaseCredit, taxV2Api, type JsonRecord } from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Select,
  type PickerItem,
} from "@finops/ui/primitives";

import { wasRefused } from "../../lib/attempt";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import type { ReviewLine } from "../lists/api";
import { searchAccounts, searchParties } from "../suite/api";
import { GstToCostNotice } from "../india/GstToCostNotice";
import {
  NOTHING_SAID,
  overrideError,
  PurchaseCredit,
  purchaseFacts,
  type PurchaseChoice,
} from "../india/PurchaseCredit";
import { useIndia } from "../india/useIndia";
import { fetchSession } from "./bankingLib";
import { EntryRefused } from "./entryWords";
import { send } from "./send";

const NO_TAX = "none";

/** The entity's tax codes, offered only once there is someone to charge or be
 * charged by: the server refuses a tax code without a contact. */
export function useTaxCodes(enabled: boolean): Array<{ value: string; label: string }> {
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: [...workspaceKeys.taxCodes(tenant), "profile"],
    staleTime: stale.tax,
    enabled,
    queryFn: ({ signal }) => taxV2Api.profile({ signal }),
  });
  return (profile.data?.codes ?? [])
    .filter((code) => code.is_active)
    .map((code) => ({ value: code.code, label: `${code.code} · ${code.name}` }));
}

/** The books a line posts in: its open reconciliation's, else the primary. */
export function useLineBook(line: ReviewLine) {
  const book = usePrimaryBook();
  const session = useQuery({
    queryKey: workspaceKeys.reconSession(line.open_session_id ?? "none"),
    staleTime: stale.feed,
    enabled: line.open_session_id != null,
    queryFn: ({ signal }) => fetchSession(line.open_session_id!, { signal }),
  });
  const bookId = line.open_session_id ? (session.data?.book_id ?? null) : (book.data ?? null);
  return { bookId, session };
}

export function CategorizeDialog({
  line,
  separate = false,
  onClose,
  onDone,
}: {
  line: ReviewLine;
  /** The person has said this is not the payment already in the books. */
  separate?: boolean;
  onClose: () => void;
  onDone: () => void;
}): React.JSX.Element {
  const { bookId, session } = useLineBook(line);
  /** Said after an "already recorded" refusal: this is a separate payment. */
  const [secondEntry, setSecondEntry] = useState(false);

  const [account, setAccount] = useState<PickerItem | null>(null);
  const [contact, setContact] = useState<PickerItem | null>(null);
  const [taxCode, setTaxCode] = useState(NO_TAX);
  const [memo, setMemo] = useState(line.description ?? line.payee ?? line.reference ?? "");
  const [submitted, setSubmitted] = useState(false);
  // This dialog's own mark: a line whose entry was reversed can be posted again.
  const [attempt, setAttempt] = useState(() => globalThis.crypto.randomUUID());
  const codes = useTaxCodes(contact != null);
  const money = formatAmount(line.amount, line.currency);
  const incoming = line.direction === "IN";
  const india = useIndia();
  const [bought, setBought] = useState<PurchaseChoice>(NOTHING_SAID);
  const taxed = taxCode !== NO_TAX;
  // Only money out to a vendor makes a bill, which is where GST is claimed.
  const buys = !incoming && contact !== null && india.gst !== null;
  const facts = buys ? purchaseFacts(bought, taxed) : {};
  const creditError = buys ? overrideError(bought, taxed) : null;

  const post = useMutation({
    mutationFn: async () => {
      const payload: JsonRecord = {
        bank_line_id: line.bank_line_id,
        book_id: bookId!,
        account_id: account!.id,
        memo: memo.trim(),
      };
      if (contact) payload.party_id = contact.id;
      if (contact && taxed) payload.tax_code = taxCode;
      Object.assign(payload, facts);
      if (separate || secondEntry) payload.confirm_separate_entry = true;
      await send("banking.line.categorize", payload, bookId, attempt);
    },
    meta: { success: "Posted" },
    onSuccess: onDone,
    onError: (error) => {
      if (wasRefused(error)) setAttempt(globalThis.crypto.randomUUID());
    },
  });

  const refusal = post.error instanceof EntryRefused ? post.error : null;

  const submit = () => {
    setSubmitted(true);
    if (!account || !memo.trim() || !bookId || creditError || post.isPending) return;
    post.mutate();
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !post.isPending && onClose()}>
      <DialogContent
        title="Categorize"
        description={`${incoming ? "Money in" : "Money out"} · ${money} · ${line.bank_account_name}`}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={post.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={post.isPending} disabled={!bookId} onClick={submit}>
              {secondEntry ? "Post a second entry" : "Post"}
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
          <Field
            label="Account"
            required
            error={submitted && !account ? "Choose an account." : null}
          >
            {(control) => (
              <EntityPicker<PickerItem>
                {...control}
                value={account}
                onChange={setAccount}
                search={async (q, signal) => {
                  const page = await searchAccounts(
                    { q: q || undefined, limit: 25 },
                    { signal },
                    bookId,
                  );
                  return page.items
                    .filter((a) => a.is_active)
                    .map((a) => ({ id: a.id, label: a.account_name, detail: a.account_number }));
                }}
                placeholder="Choose an account"
                searchPlaceholder="Search accounts"
                emptyText="No accounts found"
              />
            )}
          </Field>
          <Field label={incoming ? "Customer" : "Vendor"}>
            {(control) => (
              <EntityPicker<PickerItem>
                {...control}
                value={contact}
                onChange={(next) => {
                  setContact(next);
                  if (!next) {
                    setTaxCode(NO_TAX);
                    setBought(NOTHING_SAID);
                  }
                }}
                search={async (q, signal) => {
                  const page = await searchParties(
                    { role: incoming ? "CUSTOMER" : "VENDOR", q: q || undefined, limit: 25 },
                    { signal },
                  );
                  return page.items.map((p) => ({ id: p.party_id, label: p.display_name }));
                }}
                placeholder="Optional"
                searchPlaceholder="Search contacts"
                emptyText="No contacts found"
                clearable
              />
            )}
          </Field>
          {contact && codes.length ? (
            <Field label="Tax code">
              {(control) => (
                <Select
                  {...control}
                  value={taxCode}
                  onValueChange={setTaxCode}
                  options={[{ value: NO_TAX, label: "No tax" }, ...codes]}
                />
              )}
            </Field>
          ) : null}
          {incoming ? null : contact && india.gst ? (
            <PurchaseCredit
              choice={bought}
              onChange={setBought}
              taxed={taxed}
              request={{
                bank_line_id: line.bank_line_id,
                party_id: contact.id,
                tax_code: taxCode,
                ...facts,
              }}
              ask={(request, signal) =>
                purchaseCredit.previewLine(
                  request as unknown as Parameters<typeof purchaseCredit.previewLine>[0],
                  { signal },
                )
              }
              touched={submitted}
              disabled={post.isPending}
            />
          ) : (
            <GstToCostNotice />
          )}
          <Field label="Memo" required error={submitted && !memo.trim() ? "Enter a memo." : null}>
            {(control) => (
              <Input
                {...control}
                value={memo}
                maxLength={255}
                autoComplete="off"
                onChange={(event) => setMemo(event.target.value)}
              />
            )}
          </Field>
        </form>
        {account ? (
          <p className="m-0 text-sm text-text-2">
            {separate || secondEntry
              ? `Posts a second entry of ${money} to ${account.label}.`
              : `Posts ${money} to ${account.label}.`}
          </p>
        ) : null}
        {session.isError ? (
          <InlineError message={`Couldn’t read the reconciliation. ${queryError(session.error)}`} />
        ) : null}
        {post.isError && !secondEntry ? (
          <InlineError
            message={queryError(post.error)}
            action={
              refusal?.journalId ? (
                <>
                  <Button
                    size="compact"
                    onClick={() => navigate(`/app/tools/journal/${refusal.journalId}`)}
                  >
                    View entry
                  </Button>
                  <Button
                    size="compact"
                    onClick={() => {
                      setSecondEntry(true);
                      post.reset();
                    }}
                  >
                    Not the same payment
                  </Button>
                </>
              ) : refusal?.asBill ? (
                <Button size="compact" onClick={() => navigate("/app/money/bills/new")}>
                  Enter a bill
                </Button>
              ) : undefined
            }
          />
        ) : post.isError ? (
          <InlineError message={queryError(post.error)} />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}
