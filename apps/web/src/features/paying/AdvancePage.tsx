//! Pay a vendor before there is a bill, with tax withheld on it. The amount is
//! the cash that leaves the bank; the server works out the tax on top and a
//! later bill uses it. A person only: nothing here is offered to Copilot.

import { useState } from "react";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  formatAmount,
  indiaTaxApi,
  indiaTaxRefusal,
  purchaseCredit,
  ratePercent,
  rateSourceWords,
  type JsonRecord,
  type WithholdingRateSource,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import {
  Button,
  CompletionHero,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Select,
  Skeleton,
  type PickerItem,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { usePrimaryBook } from "../../lib/finance";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { useSettled } from "../india/PurchaseCredit";
import { isCalendarDate, positiveDecimalError, searchVendors } from "../money-out/billEntry";
import { command, failureMessage, resultOf, succeeded } from "../suite/api";
import { sectionOptions, useWithholdingSections } from "../suite/WithholdingSection";
import { listCashAccounts } from "../payments/paymentsLib";

const today = () => new Date().toISOString().slice(0, 10);

interface Withheld {
  section: string;
  amount: string;
  base: string;
  rate_source?: WithholdingRateSource;
}
interface Paid {
  vendor: string;
  cash: string;
  withheld: Withheld | null;
  currency: string;
}

function AdvanceForm({ onPaid }: { onPaid: (paid: Paid) => void }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    staleTime: stale.feed,
  });
  const [vendor, setVendor] = useState<PickerItem | null>(null);
  const [amount, setAmount] = useState("");
  const [date, setDate] = useState(today);
  const [chosen, setChosen] = useState<string | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [reference, setReference] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("payments.payment.record");
  const { sections } = useWithholdingSections(
    "VENDOR_PAYMENT",
    isCalendarDate(date) ? date : today(),
  );
  // The section this vendor usually has, offered first.
  const profile = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "withholding-party", vendor?.id],
    queryFn: ({ signal }) => indiaTaxApi.partyWithholding(vendor?.id ?? "", { signal }),
    staleTime: stale.tax,
    enabled: vendor !== null && sections.length > 0,
  });
  const usual = profile.data?.default_section;
  const section =
    picked ??
    (usual && sections.some((s) => s.section === usual) ? usual : (null as string | null));
  const own = (accounts.data ?? []).filter((a) => a.currency === "INR");
  const account =
    own.find((a) => a.account_id === chosen) ?? (own.length === 1 ? own[0] : undefined);

  const errors = {
    vendor: vendor ? null : "Choose a vendor.",
    amount: positiveDecimalError(amount, "amount"),
    date: isCalendarDate(date) ? null : "Enter a valid date.",
    account: account ? null : "Choose the account it is paid from.",
    section: section ? null : "Choose a section.",
    reference: reference.trim() ? null : "Enter the bank’s reference.",
  };
  const show = (message: string | null) => (submitted ? message : null);
  // What the server would withhold, before anything is recorded.
  const asked = useSettled(
    vendor && section && account && !errors.amount && !errors.date
      ? JSON.stringify({
          party_id: vendor.id,
          section,
          currency: account.currency,
          amount: amount.trim(),
          accounting_date: date,
        })
      : null,
  );
  const preview = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "advance-preview", asked],
    queryFn: ({ signal }) =>
      purchaseCredit.previewVendorAdvance(
        JSON.parse(asked!) as Parameters<typeof purchaseCredit.previewVendorAdvance>[0],
        { signal },
      ),
    enabled: asked !== null,
    placeholderData: keepPreviousData,
    staleTime: 0,
    retry: false,
  });

  const submit = async () => {
    setSubmitted(true);
    setError(null);
    if (Object.values(errors).some(Boolean) || !vendor || !account || !bookId || !section) return;
    setBusy(true);
    const payload: JsonRecord = {
      source_ref: reference.trim(),
      amount: amount.trim(),
      currency: account.currency,
      party_id: vendor.id,
      book_id: bookId,
      funding_account_id: account.account_id,
      accounting_date: date,
      channel: "MANUAL",
      evidence_id: null,
      provider_source: null,
      beneficiary_id: null,
      targets: [],
      withholding: { section },
    };
    try {
      const result = await attempt.hold(payload, (key) =>
        command("payments.payment.record", payload, key, {}, bookId),
      );
      if (!succeeded(result)) {
        const text = failureMessage(result);
        setError(indiaTaxRefusal(text) ?? text);
        return;
      }
      await invalidateLedgerWrites(client, tenant);
      onPaid({
        vendor: vendor.label,
        cash: amount.trim(),
        currency: account.currency,
        withheld: (resultOf(result).withholding as Withheld | undefined) ?? null,
      });
    } catch (reason) {
      setError(
        indiaTaxRefusal(reason instanceof Error ? reason.message : null) ?? queryError(reason),
      );
    } finally {
      setBusy(false);
    }
  };

  if (accounts.isPending)
    return (
      <div role="status" aria-label="Loading" className="flex flex-col gap-4">
        <Skeleton className="h-10 w-full" />
        <Skeleton className="h-10 w-full" />
      </div>
    );
  if (accounts.isError)
    return (
      <InlineError
        message={`Couldn’t load your accounts. ${queryError(accounts.error)}`}
        action={
          <Button size="compact" onClick={() => void accounts.refetch()}>
            Try again
          </Button>
        }
      />
    );
  if (own.length === 0)
    return (
      <EmptyState
        icon="bank"
        message="No rupee bank account yet."
        action={
          <Button variant="primary" onClick={() => navigate("/app/money/bank")}>
            Add bank account
          </Button>
        }
      />
    );
  return (
    <form
      noValidate
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <Field label="Vendor" required error={show(errors.vendor)}>
        {(control) => (
          <EntityPicker<PickerItem>
            {...control}
            value={vendor}
            onChange={(next) => {
              setVendor(next);
              setPicked(null);
            }}
            search={(q, signal) => searchVendors(q, { signal })}
            placeholder="Choose a vendor"
            searchPlaceholder="Search vendors"
            emptyText="No vendors found"
          />
        )}
      </Field>
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <Field label="Amount paid (INR)" required error={show(errors.amount)}>
          {(control) => (
            <Input
              {...control}
              inputMode="decimal"
              autoComplete="off"
              className="tabular-nums"
              value={amount}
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
      <Field label="Tax withheld under" required error={show(errors.section)}>
        {(control) => (
          <Select
            id={control.id}
            aria-describedby={control["aria-describedby"]}
            invalid={control.invalid}
            value={section}
            onValueChange={setPicked}
            options={sectionOptions(sections)}
            placeholder="Choose a section"
          />
        )}
      </Field>
      <Field label="Paid from" required error={show(errors.account)}>
        {(control) => (
          <Select
            id={control.id}
            aria-describedby={control["aria-describedby"]}
            invalid={control.invalid}
            value={account?.account_id ?? null}
            onValueChange={setChosen}
            options={own.map((a) => ({
              value: a.account_id,
              label: `${a.cash_key} · ${a.currency}`,
            }))}
            placeholder="Choose an account"
          />
        )}
      </Field>
      <Field label="Bank reference" required error={show(errors.reference)}>
        {(control) => (
          <Input
            {...control}
            autoComplete="off"
            maxLength={120}
            value={reference}
            onChange={(event) => setReference(event.target.value)}
          />
        )}
      </Field>
      {asked && preview.isError ? (
        <InlineError
          message={
            indiaTaxRefusal(preview.error.message) ??
            "What is withheld could not be worked out. Try again."
          }
          action={
            <Button size="compact" onClick={() => void preview.refetch()}>
              Try again
            </Button>
          }
        />
      ) : asked && preview.data ? (
        <div
          role="status"
          aria-busy={preview.isPlaceholderData || undefined}
          className="flex flex-col gap-1 border-y border-border py-3"
        >
          {preview.data.below_threshold ? (
            <p className="m-0 text-sm text-text">
              Nothing is withheld yet: this is below the section’s limit.
            </p>
          ) : (
            <dl className="m-0 flex flex-col">
              {[
                ["The vendor gets", formatAmount(preview.data.cash, preview.data.currency)],
                [
                  `Tax withheld at ${ratePercent(preview.data.rate)}`,
                  formatAmount(preview.data.amount, preview.data.currency),
                ],
                ["Advance in the books", formatAmount(preview.data.advance, preview.data.currency)],
              ].map(([label, words]) => (
                <div key={label} className="flex items-baseline justify-between gap-3 py-1 text-sm">
                  <dt className="text-text-2">{label}</dt>
                  <dd className="m-0 font-medium tabular-nums text-text">{words}</dd>
                </div>
              ))}
            </dl>
          )}
          {!preview.data.below_threshold && preview.data.rate_source !== "DEDUCTEE_KIND" ? (
            <p className="m-0 text-sm text-text">
              {rateSourceWords(preview.data.rate_source, preview.data.certificate_number)}
            </p>
          ) : null}
        </div>
      ) : null}
      {error ? <InlineError message={error} /> : null}
      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" variant="primary" pending={busy} disabled={bookId === null}>
          Record advance
        </Button>
        <Button variant="ghost" disabled={busy} onClick={() => navigate("/app/money/payments")}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

export function AdvancePage(): React.JSX.Element {
  const [paid, setPaid] = useState<Paid | null>(null);
  const { sections, loading } = useWithholdingSections("VENDOR_PAYMENT", today());
  return (
    <div className="lm-page">
      <PageHeader title="Vendor advance" />
      <div className="mt-4 max-w-reading">
        {paid ? (
          <CompletionHero
            title="Advance recorded"
            amount={formatAmount(paid.cash, paid.currency)}
            detail={
              paid.withheld
                ? `${formatAmount(paid.withheld.amount, paid.currency)} withheld under section ${paid.withheld.section} · ${paid.vendor}`
                : paid.vendor
            }
            primary={
              <Button variant="primary" onClick={() => setPaid(null)}>
                Record another
              </Button>
            }
            secondary={<Button onClick={() => navigate("/app/money/payments")}>Done</Button>}
          />
        ) : loading ? (
          <Skeleton className="h-24 w-full" />
        ) : sections.length === 0 ? (
          <EmptyState icon="tax" message="No withholding sections are set up." />
        ) : (
          <AdvanceForm onPaid={setPaid} />
        )}
      </div>
    </div>
  );
}
