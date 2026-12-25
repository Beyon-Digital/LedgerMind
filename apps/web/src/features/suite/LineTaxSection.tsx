//! The tax of each line of a draft invoice or bill: the code and its rates in
//! words, how it was settled as text with an icon (never colour alone), the
//! reason for a change, and a Change action that opens the choice dialog. In
//! an India workspace the place of supply and the tax date sit above the
//! lines, each with its own Change. Read-only once a bill is registered.

import { type UseQueryResult } from "@tanstack/react-query";
import { Ban, Check, CircleAlert, Minus, PencilLine, Undo2, UserCheck } from "@finops/ui/icons";
import { useEffect, useState } from "react";

import { Button, EmptyState, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";
import {
  creditSplit,
  creditView,
  formatAmount,
  lineGst,
  type CreditView,
  type DraftTaxPreview,
  type DraftTaxPreviewLine,
} from "@finops/api-client";

import { settingsHref } from "../../app/nav";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import type { DocumentLine } from "../money-in/api";
import { CreditDialog } from "./CreditDialog";
import { GstinRow } from "./GstinRow";
import { PlaceOfSupplyRow } from "./PlaceOfSupplyRow";
import { ReverseChargeRow } from "./ReverseChargeRow";
import { TaxChoiceDialog } from "./TaxChoiceDialog";
import { TaxDateRow } from "./TaxDateRow";
import {
  canChangeLineTax,
  codeWithRates,
  codeWordsOf,
  headerPlace,
  lineSetPayload,
  notTaxableWords,
  placeWords,
  ratesInWords,
  taxSourceView,
  unresolvedWords,
  type TaxSourceIcon,
} from "./lineTax";
import { saveDraftTax, TaxSaveError, type DraftTarget } from "./lineTaxApi";

const ICONS: Record<TaxSourceIcon, React.ComponentType<{ className?: string }>> = {
  check: Check,
  pencil: PencilLine,
  user: UserCheck,
  alert: CircleAlert,
  minus: Minus,
  undo: Undo2,
};

export interface LineTaxSectionProps {
  target: DraftTarget;
  currency: string;
  lines: readonly DocumentLine[];
  /** `commercial/preview_totals`, which carries what was settled for each line. */
  query: UseQueryResult<DraftTaxPreview>;
  /** `issue` for an invoice, `register` for a bill: what a refusal says to do first. */
  action: "issue" | "register";
  /** Show the tax without any Change action. */
  readOnly?: boolean;
  /** One sentence at the top of a read-only section saying why. */
  readOnlyNote?: string;
  /** A line's input credit can still change. Follows `readOnly` unless said. */
  creditEditable?: boolean;
  /** The page already reports and retries a failed read of this same preview
   * (the totals beside it), so the section stays out of the way. */
  errorShownElsewhere?: boolean;
  /** Refresh the draft (header, lines, preview) after a saved change. */
  onChanged: () => Promise<void> | void;
  /** Open the choice dialog for this line ordinal, once, when the data is in. */
  requestedOrdinal?: number | null;
  onRequestHandled?: () => void;
}

function SourceRow({ tax }: { tax: DraftTaxPreviewLine }): React.JSX.Element | null {
  const view = taxSourceView(tax.tax_source);
  if (!view) return null;
  const Icon = ICONS[view.icon];
  const detail =
    tax.tax_source === "NOT_TAXABLE"
      ? notTaxableWords(tax.outcome_reason)
      : tax.tax_source === "UNRESOLVED"
        ? unresolvedWords(tax.outcome_reason)
        : null;
  return (
    <div className="flex flex-col gap-1">
      <p className="flex items-center gap-2 text-sm text-text-2">
        <Icon aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
        <span>{view.label}</span>
      </p>
      {detail ? <p className="text-sm text-text-2">{detail}</p> : null}
      {tax.tax_reason ? <p className="text-sm text-text-2">Reason: {tax.tax_reason}</p> : null}
      {tax.tax_source === "OVERRIDE" &&
      tax.determined_tax_code &&
      tax.determined_tax_code !== tax.tax_code ? (
        <p className="text-xs text-text-3">The books suggested {tax.determined_tax_code}.</p>
      ) : null}
      {tax.tax_source === "UNRESOLVED" && tax.candidates.length > 0 ? (
        <p className="text-sm text-text-2">
          It could be {tax.candidates.map((c) => codeWithRates(c)).join(", or ")}.
        </p>
      ) : null}
    </div>
  );
}

const ZERO = /^-?0*(\.0*)?$/;

const CREDIT_ICONS: Record<CreditView["icon"], React.ComponentType<{ className?: string }>> = {
  check: Check,
  blocked: Ban,
  alert: CircleAlert,
};

/** What becomes of a purchase line's GST, and the way to change it. */
function CreditRow({
  line,
  tax,
  currency,
  onChange,
}: {
  line: DocumentLine;
  tax: DraftTaxPreviewLine;
  currency: string;
  onChange?: () => void;
}): React.JSX.Element | null {
  const view = creditView(tax.input_credit);
  const gst = lineGst(tax);
  if (!view || ZERO.test(gst)) return null;
  const Icon = CREDIT_ICONS[view.icon];
  return (
    <div className="flex items-start justify-between gap-3">
      <div className="flex min-w-0 flex-col gap-1">
        <p
          className={`flex items-start gap-2 text-sm ${view.toCost ? "font-medium text-text" : "text-text-2"}`}
        >
          <Icon aria-hidden="true" className="mt-px size-4 shrink-0 stroke-icon" />
          <span>
            {view.label}
            {view.toCost ? (
              <span className="tabular-nums">
                {" "}
                · {formatAmount(gst, currency)}
                {/* "Not reviewed: posted to cost" already says where it goes. */}
                {view.icon === "blocked" ? " to cost" : ""}
              </span>
            ) : null}
          </span>
        </p>
        {view.missing ? <p className="pl-6 text-sm text-text-2">{view.missing}</p> : null}
        {view.reason ? <p className="pl-6 text-sm text-text-2">Reason: {view.reason}</p> : null}
      </div>
      {onChange ? (
        <Button
          variant="ghost"
          size="compact"
          aria-label={`Change GST credit for line ${line.ordinal}`}
          onClick={onChange}
        >
          Change
        </Button>
      ) : null}
    </div>
  );
}

/** How the bill's GST divides between a credit and a cost. */
function CreditTotals({
  preview,
  currency,
}: {
  preview: DraftTaxPreview;
  currency: string;
}): React.JSX.Element | null {
  const split = creditSplit(preview);
  if (!split) return null;
  return (
    <dl className="grid grid-cols-2 gap-3 py-3">
      <div className="flex flex-col gap-1">
        <dt className="text-xs text-text-3">GST you can claim</dt>
        <dd className="m-0 text-base font-medium tabular-nums text-text">
          {formatAmount(split.credit, currency)}
        </dd>
      </div>
      <div className="flex flex-col gap-1">
        <dt className="text-xs text-text-3">GST added to cost</dt>
        <dd className="m-0 text-base font-medium tabular-nums text-text">
          {formatAmount(split.cost, currency)}
        </dd>
      </div>
    </dl>
  );
}

function LineRow({
  line,
  tax,
  currency,
  showPlace,
  readOnly,
  refreshing,
  onChange,
  onChangeCredit,
}: {
  line: DocumentLine;
  tax: DraftTaxPreviewLine;
  currency: string;
  showPlace: boolean;
  readOnly: boolean;
  refreshing: boolean;
  onChange: () => void;
  onChangeCredit?: () => void;
}): React.JSX.Element {
  const words = ratesInWords(tax.components);
  const place = showPlace && tax.place_of_supply ? placeWords(tax.place_of_supply) : null;
  const unresolved = tax.tax_source === "UNRESOLVED";
  return (
    <li className="flex flex-col gap-2 py-3">
      <div className="flex items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <p className="text-sm font-medium text-text">
            Line {line.ordinal}
            <span className="font-normal text-text-2"> · {line.description}</span>
          </p>
          <p className="text-sm tabular-nums text-text-2">
            {tax.tax_code ? (
              <>
                <span className="font-medium text-text">{tax.tax_code}</span>
                {words ? ` · ${words}` : ""}
                {tax.charge_basis === "REVERSE_CHARGE"
                  ? ` · Reverse charge ${formatAmount(tax.self_assessed ?? "0", currency)}`
                  : ` · Tax ${formatAmount(tax.tax, currency)}`}
              </>
            ) : unresolved ? (
              "No tax code yet"
            ) : (
              `Tax ${formatAmount(tax.tax, currency)}`
            )}
          </p>
        </div>
        {!readOnly && canChangeLineTax(tax) ? (
          <Button
            variant={unresolved ? "secondary" : "ghost"}
            size="compact"
            aria-label={
              unresolved
                ? `Choose a tax code for line ${line.ordinal}`
                : `Change tax for line ${line.ordinal}`
            }
            disabled={refreshing}
            onClick={onChange}
          >
            {unresolved ? "Choose" : "Change"}
          </Button>
        ) : null}
      </div>
      <SourceRow tax={tax} />
      <CreditRow
        line={line}
        tax={tax}
        currency={currency}
        // Nothing is claimed under the composition scheme, whatever anyone says.
        onChange={
          tax.input_credit?.reason === "composition_taxpayer" || refreshing
            ? undefined
            : onChangeCredit
        }
      />
      {place ? <p className="text-xs text-text-3">Place of supply: {place}</p> : null}
      {tax.stale ? (
        <p className="flex items-center gap-2 text-sm text-text-2">
          <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
          <span>Tax is out of date.</span>
        </p>
      ) : null}
    </li>
  );
}

export function LineTaxSection({
  target,
  currency,
  lines,
  query,
  action,
  readOnly = false,
  readOnlyNote,
  creditEditable = !readOnly,
  errorShownElsewhere = false,
  onChanged,
  requestedOrdinal = null,
  onRequestHandled,
}: LineTaxSectionProps): React.JSX.Element | null {
  const [ordinal, setOrdinal] = useState<number | null>(null);
  const [creditOrdinal, setCreditOrdinal] = useState<number | null>(null);
  const [recheckFailure, setRecheckFailure] = useState<string | null>(null);
  const [rechecking, setRechecking] = useState(false);
  const data = query.data;
  // The previous figures stay up while a saved change is worked out again;
  // nothing is built from them until the new ones land.
  const refreshing = query.isPlaceholderData;

  useEffect(() => {
    if (requestedOrdinal === null || !data || refreshing) return;
    const wanted = data.lines.find(
      (t) => lines.find((l) => l.line_id === t.line_key)?.ordinal === requestedOrdinal,
    );
    if (wanted && canChangeLineTax(wanted) && !readOnly) setOrdinal(requestedOrdinal);
    onRequestHandled?.();
  }, [requestedOrdinal, data, refreshing, lines, readOnly, onRequestHandled]);

  const heading = (
    <SectionTitle id="line-tax-heading" icon="tax">
      Tax by line
    </SectionTitle>
  );

  if (query.isPending) {
    return (
      <section aria-labelledby="line-tax-heading" className="flex flex-col gap-2">
        {heading}
        <div role="status" aria-label="Loading tax" className="flex flex-col gap-3 py-2">
          <Skeleton className="h-6 w-full" />
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      </section>
    );
  }
  if (query.isError) {
    if (errorShownElsewhere) return null;
    return (
      <section aria-labelledby="line-tax-heading" className="flex flex-col gap-2">
        {heading}
        <InlineError
          message={`Couldn’t load the tax for these lines. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      </section>
    );
  }
  if (!data) return null;

  const engaged = data.tax.engaged;
  if (!engaged && !data.lines.some((l) => l.tax_code)) return null;

  const onReload = async () => {
    await onChanged();
  };
  const place = headerPlace(data.tax, data.lines);
  const selected = ordinal === null ? null : (lines.find((l) => l.ordinal === ordinal) ?? null);
  const selectedTax = selected
    ? (data.lines.find((t) => t.line_key === selected.line_id) ?? null)
    : null;
  const creditLine = lines.find((l) => l.ordinal === creditOrdinal);
  const creditTax = data.lines.find((t) => t.line_key === creditLine?.line_id);
  const purchase = action === "register";
  const unchecked =
    purchase &&
    data.tax.input_credit_checked === false &&
    data.lines.some((l) => l.jurisdiction === "IN" && !ZERO.test(lineGst(l)));
  const stale = data.lines.some((l) => l.stale);

  const recheck = async () => {
    setRecheckFailure(null);
    setRechecking(true);
    try {
      await saveDraftTax(
        target,
        { lines: lineSetPayload(lines, data) },
        { action, codeWords: codeWordsOf(data) },
      );
      await onChanged();
    } catch (error) {
      setRecheckFailure(error instanceof TaxSaveError ? error.message : queryError(error));
    } finally {
      setRechecking(false);
    }
  };

  return (
    <section aria-labelledby="line-tax-heading" className="flex flex-col gap-2">
      {heading}
      {readOnly && readOnlyNote ? <p className="text-sm text-text-2">{readOnlyNote}</p> : null}
      {engaged ? (
        <div className="flex flex-col divide-y divide-border border-t border-border">
          <GstinRow
            header={data.tax}
            target={target}
            readOnly={readOnly}
            onSaved={onChanged}
            onReload={onReload}
          />
          <PlaceOfSupplyRow
            header={data.tax}
            lines={data.lines}
            target={target}
            readOnly={readOnly}
            onSaved={onChanged}
            onReload={onReload}
          />
          <TaxDateRow
            header={data.tax}
            target={target}
            readOnly={readOnly}
            onSaved={onChanged}
            onReload={onReload}
          />
          {purchase ? (
            <ReverseChargeRow
              header={data.tax}
              lines={data.lines}
              target={target}
              readOnly={readOnly}
              onSaved={onChanged}
              onReload={onReload}
            />
          ) : null}
          <CreditTotals preview={data} currency={currency} />
          {unchecked ? (
            <div className="flex flex-wrap items-center justify-between gap-3 py-3">
              <p className="flex items-center gap-2 text-sm text-text-2">
                <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
                <span>Input credit isn’t checked by these GST rules.</span>
              </p>
              <Button variant="ghost" size="compact" onClick={() => navigate(settingsHref("tax"))}>
                Update rules
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
      {stale && !readOnly ? (
        <div className="flex flex-wrap items-center gap-3 py-2">
          <p className="text-sm text-text-2">Tax inputs changed.</p>
          <Button size="compact" disabled={rechecking || refreshing} onClick={() => void recheck()}>
            {rechecking ? "Working" : "Work it out again"}
          </Button>
        </div>
      ) : null}
      {recheckFailure ? <InlineError message={recheckFailure} /> : null}
      {data.lines.length === 0 ? (
        <EmptyState icon="tax" message="Add a line to see its tax." />
      ) : (
        <ul className="flex flex-col divide-y divide-border border-y border-border">
          {data.lines.map((tax) => {
            const line = lines.find((l) => l.line_id === tax.line_key);
            if (!line) return null;
            return (
              <LineRow
                key={tax.line_key}
                line={line}
                tax={tax}
                currency={currency}
                showPlace={engaged && place.kind === "varies"}
                readOnly={readOnly}
                refreshing={refreshing}
                onChange={() => setOrdinal(line.ordinal)}
                onChangeCredit={
                  purchase && creditEditable ? () => setCreditOrdinal(line.ordinal) : undefined
                }
              />
            );
          })}
        </ul>
      )}
      {creditLine && creditTax ? (
        <CreditDialog
          key={`credit-${creditLine.line_id}`}
          line={creditLine}
          tax={creditTax}
          lines={lines}
          preview={data}
          target={target}
          onSaved={onChanged}
          onReload={onReload}
          onClose={() => setCreditOrdinal(null)}
        />
      ) : null}
      {selected && selectedTax ? (
        <TaxChoiceDialog
          key={selected.line_id}
          line={selected}
          tax={selectedTax}
          lines={lines}
          preview={data}
          target={target}
          action={action}
          onSaved={onChanged}
          onReload={onReload}
          onClose={() => setOrdinal(null)}
        />
      ) : null}
    </section>
  );
}
