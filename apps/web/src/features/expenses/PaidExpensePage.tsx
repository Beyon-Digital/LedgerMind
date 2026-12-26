//! Purchases → New expense: money already paid, recorded in one step
//! (`purchases.expense.record`). A receipt is stored and registered the same way
//! a document upload is, then linked. Keys belong to the open form, so a retry
//! never records twice and a second, identical expense is a new one.

import { useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Paperclip } from "@finops/ui/icons";
import {
  ApiError,
  commandIdempotencyKey,
  formatAmount,
  purchaseCredit,
  type JsonRecord,
  type MediaObject,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import {
  Button,
  CompletionHero,
  Disclosure,
  EmptyState,
  EntityPicker,
  Field,
  FilePicker,
  InlineError,
  Input,
  Select,
  Skeleton,
  type PickerItem,
} from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { getPreferences } from "../../lib/preferences";
import {
  invalidateLedgerWrites,
  invalidateMoneyInWrites,
  stale,
  workspaceKeys,
} from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { useTaxCodes } from "../banking/CategorizeDialog";
import { EntryRefused } from "../banking/entryWords";
import { GstToCostNotice } from "../india/GstToCostNotice";
import {
  NOTHING_SAID,
  overrideError,
  PurchaseCredit,
  purchaseFacts,
  type PurchaseChoice,
} from "../india/PurchaseCredit";
import { useIndia } from "../india/useIndia";
import { registerEvidence } from "../money-out/api";
import { startBillWith } from "../money-out/billHandoff";
import {
  isCalendarDate,
  positiveDecimalError,
  searchExpenseAccounts,
  searchVendors,
} from "../money-out/billEntry";
import {
  command,
  failureMessage,
  listBankAccounts,
  resultOf,
  succeeded,
  suiteKeys,
} from "../suite/api";

const NO_TAX = "none";
const today = () => new Date().toISOString().slice(0, 10);

interface Recorded {
  journalId: string;
  money: string;
}

function ExpenseForm({ onRecorded }: { onRecorded: (done: Recorded) => void }) {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.accounts,
  });
  const bankAccounts = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    queryFn: ({ signal }) => listBankAccounts({ signal }),
    staleTime: stale.accounts,
  });

  const [chosenBank, setBank] = useState("");
  const [date, setDate] = useState(today);
  const [amount, setAmount] = useState("");
  const [account, setAccount] = useState<PickerItem | null>(null);
  const [vendor, setVendor] = useState<PickerItem | null>(null);
  const [taxCode, setTaxCode] = useState(NO_TAX);
  const [bought, setBought] = useState<PurchaseChoice>(NOTHING_SAID);
  const india = useIndia();
  const [reference, setReference] = useState("");
  const [memo, setMemo] = useState("");
  const [file, setFile] = useState<File | null>(null);
  const [submitted, setSubmitted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  /** Someone else has to approve it, so it goes in as a bill. */
  const [asBill, setAsBill] = useState(false);
  const [formKey] = useState(() => globalThis.crypto.randomUUID());
  const refusals = useRef(0);
  const media = useRef<MediaObject | null>(null);
  const evidence = useRef<string | null>(null);
  const codes = useTaxCodes(vendor != null);
  const asBillInstead = () => {
    startBillWith({ vendor, account, amount: amount.trim(), date, memo: memo.trim() });
    navigate("/app/money/bills/new");
  };

  const active = (bankAccounts.data ?? []).filter((a) => a.status === "ACTIVE");
  // Only the books' currency can be recorded here.
  const base = prefs.data?.base_currency;
  const own = active.filter((a) => !base || a.currency === base);
  const accounts = own.length ? own : active;
  const bank =
    accounts.find((a) => a.bank_account_id === chosenBank) ??
    (accounts.length === 1 ? accounts[0] : undefined);

  const taxed = taxCode !== NO_TAX;
  const facts = india.gst && vendor ? purchaseFacts(bought, taxed) : {};
  const errors = {
    credit: india.gst && vendor ? overrideError(bought, taxed) : null,
    bank: bank ? null : "Choose the account it was paid from.",
    date: isCalendarDate(date) ? null : "Enter a valid date.",
    amount: positiveDecimalError(amount, "amount"),
    account: account ? null : "Choose an expense account.",
    memo: memo.trim() ? null : "Say what it was for.",
  };

  const refuse = (refusal: EntryRefused) => {
    setError(refusal.message);
    setAsBill(refusal.asBill);
  };

  const save = async () => {
    setSubmitted(true);
    setError("");
    setAsBill(false);
    if (Object.values(errors).some(Boolean) || !bookId || !bank || !account) return;
    setBusy(true);
    try {
      if (file && !evidence.current) {
        media.current ??= await accountingApi.uploadMedia(file);
        const object = media.current;
        const registered = await registerEvidence(
          {
            document_type: "RECEIPT",
            source_media_object_id: object.id,
            source_bucket: object.bucket,
            source_object_key: object.object_key,
            checksum_sha256: object.checksum_sha256,
            size_bytes: object.size_bytes,
            book_id: bookId,
            detail: { original_filename: object.original_filename ?? file.name },
          },
          commandIdempotencyKey("document.evidence.register", {
            media: object.id,
            checksum: object.checksum_sha256,
            documentType: "RECEIPT",
          }),
        );
        const id = (registered.receipt.result as { evidence_id?: string } | null)?.evidence_id;
        if (!succeeded(registered) || !id) {
          setError(`The receipt wasn’t saved. ${failureMessage(registered)}`);
          return;
        }
        evidence.current = id;
      }
      const payload: JsonRecord = {
        book_id: bookId,
        bank_account_id: bank.bank_account_id,
        expense_date: date,
        currency: bank.currency,
        amount: amount.trim(),
        account_id: account.id,
        memo: memo.trim(),
      };
      if (vendor) payload.vendor_party_id = vendor.id;
      if (vendor && taxed) payload.tax_code = taxCode;
      Object.assign(payload, facts);
      if (reference.trim()) payload.reference = reference.trim();
      if (evidence.current) payload.evidence_id = evidence.current;
      const result = await command(
        "purchases.expense.record",
        payload,
        commandIdempotencyKey("purchases.expense.record", {
          payload,
          form: formKey,
          epoch: refusals.current,
        }),
        {},
        bookId,
      );
      if (!succeeded(result)) {
        refusals.current += 1;
        const reason = failureMessage(result);
        refuse(new EntryRefused(`${result.receipt?.error_code ?? ""} ${reason}`, reason));
        return;
      }
      await Promise.all([
        invalidateLedgerWrites(queryClient, tenant),
        invalidateMoneyInWrites(queryClient, tenant),
        queryClient.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        queryClient.invalidateQueries({ queryKey: [...workspaceKeys.tenant(tenant), "money-out"] }),
      ]);
      onRecorded({
        journalId: String(resultOf(result).journal_id ?? ""),
        money: formatAmount(amount.trim(), bank.currency),
      });
    } catch (reason) {
      if (reason instanceof ApiError && reason.status >= 400 && reason.status < 500) {
        refusals.current += 1;
        refuse(new EntryRefused(`${reason.code ?? ""} ${reason.message}`, reason.message));
      } else {
        setError(queryError(reason));
      }
    } finally {
      setBusy(false);
    }
  };

  if (bankAccounts.isLoading) {
    return (
      <div role="status" aria-label="Loading" className="flex max-w-reading flex-col gap-4">
        <Skeleton className="h-10 w-full" />
        <Skeleton className="h-10 w-full" />
      </div>
    );
  }
  if (bankAccounts.isError) {
    return (
      <InlineError
        message={`Couldn’t load your bank accounts. ${queryError(bankAccounts.error)}`}
        action={
          <Button size="compact" onClick={() => void bankAccounts.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  if (accounts.length === 0) {
    return (
      <EmptyState
        icon="bank"
        message="No bank accounts yet."
        action={
          <Button variant="primary" onClick={() => navigate("/app/money/bank")}>
            Add bank account
          </Button>
        }
      />
    );
  }

  const show = (message: string | null) => (submitted ? message : null);
  const taxField =
    vendor && codes.length ? (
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
    ) : null;
  return (
    <form
      noValidate
      className="flex max-w-reading flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <Field
          label={`Amount${bank ? ` (${bank.currency})` : ""}`}
          required
          error={show(errors.amount)}
        >
          {(control) => (
            <Input
              {...control}
              inputMode="decimal"
              className="tabular-nums"
              value={amount}
              autoComplete="off"
              onChange={(event) => setAmount(event.target.value)}
            />
          )}
        </Field>
        <Field label="Date" required error={show(errors.date)}>
          {(control) => (
            <Input
              {...control}
              type="date"
              value={date}
              onChange={(event) => setDate(event.target.value)}
            />
          )}
        </Field>
      </div>
      <Field label="Paid from" required error={show(errors.bank)}>
        {(control) => (
          <Select
            {...control}
            value={bank?.bank_account_id ?? null}
            onValueChange={setBank}
            options={accounts.map((a) => ({
              value: a.bank_account_id,
              label: `${a.display_name} · ${a.currency}`,
            }))}
            placeholder="Choose an account"
          />
        )}
      </Field>
      <Field label="Expense account" required error={show(errors.account)}>
        {(control) => (
          <EntityPicker<PickerItem>
            {...control}
            value={account}
            onChange={setAccount}
            search={(q, signal) => searchExpenseAccounts(q, bookId, { signal })}
            placeholder="Choose an account"
            searchPlaceholder="Search accounts"
            emptyText="No expense accounts found"
          />
        )}
      </Field>
      <Field label="What for" required error={show(errors.memo)}>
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
      <Field label="Vendor">
        {(control) => (
          <EntityPicker<PickerItem>
            {...control}
            value={vendor}
            onChange={(next) => {
              setVendor(next);
              if (!next) {
                setTaxCode(NO_TAX);
                setBought(NOTHING_SAID);
              }
            }}
            search={(q, signal) => searchVendors(q, { signal })}
            placeholder="Optional"
            searchPlaceholder="Search vendors"
            emptyText="No vendors found"
            clearable
          />
        )}
      </Field>
      <div className="flex flex-wrap items-center gap-3">
        <FilePicker
          label={file ? "Change receipt" : "Attach receipt"}
          icon={Paperclip}
          accept=".pdf,image/*"
          disabled={busy}
          onFiles={(files) => {
            setFile(files[0] ?? null);
            media.current = null;
            evidence.current = null;
          }}
        />
        {file ? <span className="text-sm text-text-2">{file.name}</span> : null}
      </div>
      <Disclosure summary="More details">
        <Field label="Reference">
          {(control) => (
            <Input
              {...control}
              value={reference}
              maxLength={80}
              autoComplete="off"
              onChange={(event) => setReference(event.target.value)}
            />
          )}
        </Field>
        {india.gst ? null : taxField}
      </Disclosure>
      {india.gst && vendor ? (
        <>
          {taxField}
          <PurchaseCredit
            choice={bought}
            onChange={setBought}
            taxed={taxed}
            request={
              errors.date || errors.amount || !bank
                ? null
                : {
                    expense_date: date,
                    currency: bank.currency,
                    amount: amount.trim(),
                    vendor_party_id: vendor.id,
                    tax_code: taxCode,
                    ...facts,
                  }
            }
            ask={(request, signal) =>
              purchaseCredit.previewExpense(
                request as unknown as Parameters<typeof purchaseCredit.previewExpense>[0],
                { signal },
              )
            }
            touched={submitted}
            disabled={busy}
          />
        </>
      ) : (
        <GstToCostNotice />
      )}
      {error ? (
        <InlineError
          message={error}
          action={
            asBill ? (
              <Button size="compact" onClick={asBillInstead}>
                Enter a bill
              </Button>
            ) : undefined
          }
        />
      ) : null}
      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" variant="primary" pending={busy} disabled={bookId == null}>
          Save expense
        </Button>
        <Button variant="ghost" disabled={busy} onClick={() => navigate("/app/tools/expenses")}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

export function PaidExpensePage(): React.JSX.Element {
  const [done, setDone] = useState<Recorded | null>(null);
  return (
    <div className="lm-page">
      <PageHeader title="New expense" />
      {done ? (
        <CompletionHero
          title="Expense recorded"
          amount={done.money}
          primary={
            <Button variant="primary" onClick={() => setDone(null)}>
              Add another
            </Button>
          }
          secondary={
            done.journalId ? (
              <Button onClick={() => navigate(`/app/tools/journal/${done.journalId}`)}>
                View entry
              </Button>
            ) : undefined
          }
        />
      ) : (
        <ExpenseForm onRecorded={setDone} />
      )}
    </div>
  );
}
