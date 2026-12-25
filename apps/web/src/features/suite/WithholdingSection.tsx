//! Income tax withheld from a bill (TDS), or collected on an invoice (TCS), for
//! a draft. Nothing shows until the workspace has sections set up. The person
//! names the section; the rate, the base and the amount are the server's.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { CircleAlert } from "@finops/ui/icons";
import {
  formatAmount,
  hasWithholdingProblem,
  indiaTaxApi,
  indiaTaxRefusal,
  ratePercent,
  rateSourceWords,
  statedReasonError,
  type CollectionAmounts,
  type DocumentTaxInputs,
  type DraftTaxPreview,
  type WithholdingAmounts,
  type WithholdingSection as Section,
} from "@finops/api-client";
import { Button, Field, SectionTitle, Select } from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { useIndia } from "../india/useIndia";
import { DraftTaxDialog, StatedReason } from "./DraftTaxDialog";
import { saveDraftTax, type DraftTarget } from "./lineTaxApi";

type Kind = "bill" | "invoice";
const NONE = "none";

const ZERO = /^-?0*(\.0*)?$/;

/** The sections that apply to one event on a date; empty when none are set up. */
export function useWithholdingSections(
  event: Section["events"][number],
  date: string,
): { sections: Section[]; approximate: boolean; loading: boolean } {
  const tenant = useActiveTenant();
  const { withholding, settled } = useIndia();
  const query = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "withholding-sections", date],
    queryFn: ({ signal }) => indiaTaxApi.withholdingSections(date, { signal }),
    staleTime: stale.tax,
    enabled: withholding && date !== "",
  });
  const data = query.data;
  const loading = !settled || (withholding && query.isPending);
  if (!data?.enabled) return { sections: [], approximate: false, loading };
  return {
    sections: data.sections.filter((s) => s.events.includes(event)),
    approximate: data.approximate,
    loading,
  };
}

export const sectionOptions = (sections: readonly Section[]) =>
  sections.map((s) => ({ value: s.section, label: `${s.section} · ${s.name}` }));

function Line({
  label,
  value,
  strong = false,
}: {
  label: string;
  value: string;
  strong?: boolean;
}): React.JSX.Element {
  return (
    <div className="flex items-baseline justify-between gap-4 py-2">
      <dt className={strong ? "text-base font-medium text-text" : "text-sm text-text-2"}>
        {label}
      </dt>
      <dd
        className={`m-0 whitespace-nowrap text-right text-base tabular-nums text-text ${strong ? "font-medium" : ""}`}
      >
        {value}
      </dd>
    </div>
  );
}

function Amounts({
  kind,
  amounts,
  currency,
}: {
  kind: Kind;
  amounts: WithholdingAmounts | CollectionAmounts;
  currency: string;
}): React.JSX.Element {
  const bill = "net_payable" in amounts ? amounts : null;
  const notes = [
    amounts.below_threshold
      ? `Below the threshold: nothing is ${kind === "bill" ? "withheld" : "collected"}`
      : null,
    amounts.rate_source === "DEDUCTEE_KIND"
      ? null
      : rateSourceWords(amounts.rate_source, bill?.certificate_number ?? null),
    bill && !ZERO.test(bill.catch_up_base)
      ? `Includes ${formatAmount(bill.catch_up_base, currency)} of earlier bills`
      : null,
    bill && !ZERO.test(bill.advance_offset)
      ? `${formatAmount(bill.advance_offset, currency)} was withheld on advances`
      : null,
    amounts.approximate ? "Rate not checked against current law" : null,
  ].filter((note): note is string => note !== null);
  return (
    <>
      <dl className="flex flex-col divide-y divide-border">
        <Line
          label={`Section ${amounts.section} · ${ratePercent(amounts.rate)} of ${formatAmount(amounts.base, currency)}`}
          value={formatAmount(amounts.amount, currency)}
        />
        <Line
          strong
          label={bill ? "To pay the vendor" : "Total due"}
          value={formatAmount(
            "net_payable" in amounts ? amounts.net_payable : amounts.total_due,
            currency,
          )}
        />
      </dl>
      {notes.length > 0 ? (
        <ul className="flex flex-col gap-1">
          {notes.map((note) => (
            <li key={note} className="text-sm text-text-2">
              {note}
            </li>
          ))}
        </ul>
      ) : null}
    </>
  );
}

function SectionDialog({
  kind,
  sections,
  stated,
  noneReason,
  partyId,
  target,
  onSaved,
  onReload,
  onClose,
}: {
  kind: Kind;
  sections: readonly Section[];
  stated: string | null;
  noneReason: string;
  partyId: string | null;
  target: DraftTarget;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
  onClose: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  // The section the vendor usually has, offered first.
  const profile = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "withholding-party", partyId],
    queryFn: ({ signal }) => indiaTaxApi.partyWithholding(partyId ?? "", { signal }),
    staleTime: stale.tax,
    enabled: kind === "bill" && partyId !== null && stated === null && !noneReason,
  });
  const usual = profile.data?.default_section;
  const [picked, setPicked] = useState<string | null>(stated ?? (noneReason ? NONE : null));
  const section =
    picked ??
    (usual && sections.some((s) => s.section === usual) ? usual : (null as string | null));
  const [reason, setReason] = useState(noneReason);
  const none = section === NONE;
  const inputs = (): DocumentTaxInputs => {
    if (kind === "invoice") return { collection: none ? null : { section: section ?? "" } };
    return {
      withholding: none ? { none_reason: reason.trim() } : { section: section ?? "" },
    };
  };
  const needsReason = none && kind === "bill";
  return (
    <DraftTaxDialog
      title={kind === "bill" ? "Tax to withhold" : "Tax to collect"}
      success={kind === "bill" ? "Tax to withhold saved" : "Tax to collect saved"}
      ready={section !== null && (!needsReason || statedReasonError(reason) === null)}
      save={async () => {
        await saveDraftTax(
          target,
          { tax_inputs: inputs() },
          { action: kind === "bill" ? "register" : "issue" },
        );
        await onSaved();
      }}
      onReload={onReload}
      onClose={onClose}
    >
      {({ touched, busy }) => (
        <>
          <Field
            label="Section"
            required
            error={touched && section === null ? "Choose a section." : null}
          >
            {(control) => (
              <Select
                id={control.id}
                aria-describedby={control["aria-describedby"]}
                invalid={control.invalid}
                value={section}
                onValueChange={setPicked}
                disabled={busy}
                placeholder="Choose a section"
                options={[
                  ...sectionOptions(sections),
                  {
                    value: NONE,
                    label: kind === "bill" ? "Nothing withheld" : "Nothing collected",
                  },
                ]}
              />
            )}
          </Field>
          {needsReason ? (
            <StatedReason value={reason} onChange={setReason} touched={touched} busy={busy} />
          ) : null}
        </>
      )}
    </DraftTaxDialog>
  );
}

/** The earlier bills whose amounts would be withheld on now. */
function CatchUpDialog({
  amounts,
  currency,
  target,
  onSaved,
  onReload,
  onClose,
}: {
  amounts: WithholdingAmounts;
  currency: string;
  target: DraftTarget;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
  onClose: () => void;
}): React.JSX.Element {
  const suggestion = amounts.catch_up_suggestion ?? "0";
  return (
    <DraftTaxDialog
      title="Withhold on earlier bills"
      success="Earlier bills included"
      action={`Include ${formatAmount(suggestion, currency)}`}
      ready
      save={async () => {
        await saveDraftTax(
          target,
          {
            tax_inputs: {
              withholding: { section: amounts.section, catch_up_base: suggestion },
            },
          },
          { action: "register" },
        );
        await onSaved();
      }}
      onReload={onReload}
      onClose={onClose}
    >
      {() => (
        <ul className="flex flex-col divide-y divide-border">
          {amounts.not_withheld_documents.map((doc) => (
            <li key={doc.header_id} className="flex items-baseline justify-between gap-4 py-2">
              <span className="min-w-0 text-sm text-text">
                {doc.document_number ?? "Bill"}
                <span className="text-text-3"> · {shortDate(doc.accounting_date)}</span>
              </span>
              <span className="whitespace-nowrap text-sm tabular-nums text-text">
                {formatAmount(doc.base, currency)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </DraftTaxDialog>
  );
}

export function WithholdingSection({
  kind,
  preview,
  partyId,
  currency,
  target,
  readOnly = false,
  onChanged,
}: {
  kind: Kind;
  preview: DraftTaxPreview;
  partyId: string | null;
  currency: string;
  target: DraftTarget;
  readOnly?: boolean;
  onChanged: () => Promise<void> | void;
}): React.JSX.Element | null {
  const [open, setOpen] = useState<"section" | "catch-up" | null>(null);
  const { sections } = useWithholdingSections(
    kind === "bill" ? "BILL" : "INVOICE",
    preview.tax.tax_date,
  );
  const value = (kind === "bill" ? preview.tax.withholding : preview.tax.collection) ?? null;
  if (sections.length === 0 && value === null) return null;
  if (readOnly && value === null) return null;

  const none = value !== null && "none_reason" in value ? value : null;
  const problem = hasWithholdingProblem(value) ? value : null;
  const amounts =
    value !== null && "amount" in value ? (value as WithholdingAmounts | CollectionAmounts) : null;
  const bill = amounts && "net_payable" in amounts ? amounts : null;
  const heading = `${kind}-withholding-heading`;
  const word = kind === "bill" ? "withheld" : "collected";
  return (
    <section aria-labelledby={heading} className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-3">
        <SectionTitle id={heading} icon="tax">
          {kind === "bill" ? "Tax withheld (TDS)" : "Tax collected (TCS)"}
        </SectionTitle>
        {readOnly || sections.length === 0 ? null : (
          <Button
            variant={value === null ? "secondary" : "ghost"}
            size="compact"
            aria-label={value === null ? `Choose the tax ${word}` : `Change the tax ${word}`}
            onClick={() => setOpen("section")}
          >
            {value === null ? "Choose" : "Change"}
          </Button>
        )}
      </div>
      <div className="flex flex-col gap-2 border-t border-border py-3">
        {value === null ? <p className="text-sm text-text-2">No section chosen</p> : null}
        {none ? (
          <>
            <p className="text-sm font-medium text-text">Nothing withheld</p>
            <p className="text-sm text-text-2">Reason: {none.none_reason}</p>
          </>
        ) : null}
        {problem ? (
          <p className="flex items-start gap-2 text-sm text-text">
            <CircleAlert aria-hidden="true" className="mt-px size-4 shrink-0 stroke-icon" />
            <span>
              {indiaTaxRefusal(problem.problem) ??
                `Section ${problem.section} can’t be worked out for this document.`}
            </span>
          </p>
        ) : null}
        {amounts ? <Amounts kind={kind} amounts={amounts} currency={currency} /> : null}
        {bill?.catch_up_suggestion && !ZERO.test(bill.catch_up_suggestion) ? (
          <div className="flex flex-wrap items-center justify-between gap-3">
            <p className="flex items-center gap-2 text-sm text-text">
              <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
              <span>
                <span className="tabular-nums">
                  {formatAmount(bill.catch_up_suggestion, currency)}
                </span>{" "}
                of earlier bills had nothing withheld
              </span>
            </p>
            {readOnly ? null : (
              <Button size="compact" onClick={() => setOpen("catch-up")}>
                Review
              </Button>
            )}
          </div>
        ) : null}
        {bill && bill.not_assessed.length > 0 ? (
          <p className="text-sm text-text-2">
            Withholding not chosen on{" "}
            {bill.not_assessed.map((doc) => doc.document_number ?? "a bill").join(", ")}
          </p>
        ) : null}
      </div>
      {open === "section" ? (
        <SectionDialog
          kind={kind}
          sections={sections}
          stated={value && "section" in value ? value.section : null}
          noneReason={none?.none_reason ?? ""}
          partyId={partyId}
          target={target}
          onSaved={onChanged}
          onReload={onChanged}
          onClose={() => setOpen(null)}
        />
      ) : null}
      {open === "catch-up" && bill ? (
        <CatchUpDialog
          amounts={bill}
          currency={currency}
          target={target}
          onSaved={onChanged}
          onReload={onChanged}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </section>
  );
}
