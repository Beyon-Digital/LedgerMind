//! GST on money already paid. Before it is saved the person says what was bought
//! (an item, or its HSN or SAC code), sees how much will be claimed and how much
//! goes to cost, and may decide otherwise with a reason. The amounts are the
//! server's, for the same rules saving will use.

import { useEffect, useState } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import {
  creditView,
  creditWhyWords,
  formatAmount,
  statedReasonError,
  type CreditWhy,
  type LineInputCredit,
  type PurchaseFacts,
  type PurchasePreview,
} from "@finops/api-client";
import {
  Button,
  EntityPicker,
  Field,
  InlineError,
  RadioGroup,
  RadioOption,
  Skeleton,
  Textarea,
  type PickerItem,
} from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { refusalWords } from "../banking/entryWords";
import { HsnField } from "../items/HsnField";
import { listCatalogItems } from "../suite/api";

/** What was bought: an item says its own code, so never both. */
export interface Bought {
  item: PickerItem | null;
  code: string;
}

type Outcome = "ELIGIBLE" | "INELIGIBLE";

export interface PurchaseChoice extends Bought {
  override: { outcome: Outcome; reason: string } | null;
}

export const NOTHING_SAID: PurchaseChoice = { item: null, code: "", override: null };

/** The fields a command takes, with nothing that was left empty. */
export function purchaseFacts(choice: PurchaseChoice, taxed: boolean): PurchaseFacts {
  return {
    ...(choice.item ? { catalog_item_id: choice.item.id } : {}),
    ...(!choice.item && choice.code ? { hsn_sac: choice.code } : {}),
    ...(taxed && choice.override
      ? {
          itc_override: {
            outcome: choice.override.outcome,
            reason: choice.override.reason.trim(),
          },
        }
      : {}),
  };
}

/** Why the person's own answer cannot be sent yet. */
export const overrideError = (choice: PurchaseChoice, taxed: boolean): string | null =>
  taxed && choice.override ? statedReasonError(choice.override.reason) : null;

const inWords = (error: unknown): string => {
  const words = queryError(error);
  return refusalWords(words, /\s/.test(words) ? words : NOT_KNOWN);
};
const NOT_KNOWN = "What happens to the GST could not be worked out. Try again.";

export function BoughtFields({
  value,
  onChange,
  disabled = false,
  error,
}: {
  value: Bought;
  onChange: (value: Bought) => void;
  disabled?: boolean;
  error?: string | null;
}): React.JSX.Element {
  return (
    <>
      <Field label="What was bought" error={error}>
        {(control) => (
          <EntityPicker<PickerItem>
            {...control}
            value={value.item}
            onChange={(item) => onChange({ item, code: item ? "" : value.code })}
            search={async (q, signal) => {
              const page = await listCatalogItems(
                { q: q || undefined, status: "ACTIVE", limit: 25 },
                { signal },
              );
              return page.items.map((item) => ({
                id: item.catalog_item_id,
                label: item.label,
                detail: item.hsn_sac ?? item.sku,
              }));
            }}
            placeholder="Choose an item"
            searchPlaceholder="Search items"
            emptyText="No items found"
            disabled={disabled}
            clearable
          />
        )}
      </Field>
      {value.item ? null : (
        <HsnField
          kind="ANY"
          value={value.code}
          onChange={(code) => onChange({ item: null, code })}
          disabled={disabled}
        />
      )}
    </>
  );
}

/** Why the tax is claimed or not. A rule that blocks it says which one. */
export function whyWords(why: CreditWhy, credit?: LineInputCredit | null): string {
  const rule = why === "RULE" && !credit?.overridden ? creditView(credit)?.label : null;
  return rule ? `${rule}.` : creditWhyWords(why, credit);
}

function Figures({ preview }: { preview: PurchasePreview }): React.JSX.Element {
  const money = (amount: string) => formatAmount(amount, preview.currency);
  const owed = !/^0*(\.0*)?$/.test(preview.self_assessed);
  const rows = [
    ["GST charged", money(preview.tax)],
    ...(owed ? [["GST you owe on it yourself", money(preview.self_assessed)]] : []),
    ["Claimed as credit", money(preview.claimed ?? "0.0000")],
    ["Added to the cost", money(preview.to_cost ?? "0.0000")],
    ["Cost in the account", money(preview.cost ?? preview.net)],
  ] as Array<[string, string]>;
  return (
    <dl className="m-0 flex flex-col">
      {rows.map(([label, amount]) => (
        <div key={label} className="flex items-baseline justify-between gap-3 py-1 text-sm">
          <dt className="text-text-2">{label}</dt>
          <dd className="m-0 font-medium tabular-nums text-text">{amount}</dd>
        </div>
      ))}
    </dl>
  );
}

const PAUSE_MS = 300;
/** `value` once it has stopped changing, so typing asks the server once. */
export function useSettled<T>(value: T): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), PAUSE_MS);
    return () => clearTimeout(timer);
  }, [value]);
  return settled;
}

/** The purchase's facts and what becomes of its GST. Show it once there is a
 * vendor: without one no bill is made and no GST can be claimed. */
export function PurchaseCredit({
  choice,
  onChange,
  taxed,
  request,
  ask,
  needs = "Fill in the amount, the date and where it was paid from to see what is claimed.",
  touched,
  disabled = false,
}: {
  choice: PurchaseChoice;
  onChange: (choice: PurchaseChoice) => void;
  /** A tax code is chosen: only then is there GST to claim. */
  taxed: boolean;
  /** Everything the answer depends on, or null while it says too little. */
  request: Record<string, unknown> | null;
  ask: (request: Record<string, unknown>, signal: AbortSignal) => Promise<PurchasePreview>;
  /** Said while `request` is null. */
  needs?: string;
  /** Saving was tried, so what is missing is said. */
  touched: boolean;
  disabled?: boolean;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const [deciding, setDeciding] = useState(choice.override !== null);
  // A reason half typed is no question yet.
  const asked = taxed && request && !overrideError(choice, taxed) ? JSON.stringify(request) : null;
  const settled = useSettled(asked);
  const preview = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "purchase-credit", settled],
    enabled: settled !== null,
    placeholderData: keepPreviousData,
    staleTime: 0,
    queryFn: ({ signal }) => ask(JSON.parse(settled!) as Record<string, unknown>, signal),
  });
  const shown = asked && preview.data && !preview.isError ? preview.data : null;
  const changing = asked !== settled || preview.isPlaceholderData;
  const reason = choice.override?.reason ?? "";
  const reasonError = overrideError(choice, taxed);
  return (
    <section aria-label="GST on this purchase" className="flex min-w-0 flex-col gap-4">
      <BoughtFields
        value={choice}
        onChange={(bought) => onChange({ ...choice, ...bought })}
        disabled={disabled}
      />
      {!taxed ? (
        <p className="text-sm text-text-2">No tax code is chosen, so no GST is claimed.</p>
      ) : preview.isError && asked ? (
        <InlineError
          message={inWords(preview.error)}
          action={
            <Button size="compact" onClick={() => void preview.refetch()}>
              Try again
            </Button>
          }
        />
      ) : shown ? (
        <div
          aria-busy={changing || undefined}
          className="flex flex-col gap-2 border-y border-border py-3"
        >
          <Figures preview={shown} />
          {shown.why ? (
            <p role="status" className="text-sm text-text">
              {whyWords(shown.why, shown.input_credit)}
            </p>
          ) : null}
        </div>
      ) : !request ? (
        <p className="text-sm text-text-2">{needs}</p>
      ) : asked ? (
        <div role="status" aria-label="Working out the GST" className="flex flex-col gap-2">
          <Skeleton className="h-6 w-full" />
          <Skeleton className="h-6 w-full" />
        </div>
      ) : null}
      {taxed && !deciding ? (
        <Button
          size="compact"
          className="self-start"
          disabled={disabled}
          onClick={() => {
            const claimed = shown?.input_credit?.eligibility === "ELIGIBLE";
            setDeciding(true);
            // Opening it is asking for the other answer.
            onChange({
              ...choice,
              override: { outcome: claimed ? "INELIGIBLE" : "ELIGIBLE", reason: "" },
            });
          }}
        >
          Decide it myself
        </Button>
      ) : null}
      {taxed && deciding ? (
        <div className="flex flex-col gap-3">
          <RadioGroup
            aria-label="What happens to its GST"
            value={choice.override?.outcome ?? "RULES"}
            onValueChange={(value) => {
              if (value === "RULES") {
                setDeciding(false);
                onChange({ ...choice, override: null });
              } else onChange({ ...choice, override: { outcome: value as Outcome, reason } });
            }}
            disabled={disabled}
          >
            <RadioOption value="ELIGIBLE" title="Claim the credit" />
            <RadioOption value="INELIGIBLE" title="Add it to the cost" />
            <RadioOption value="RULES" title="Use the rules" />
          </RadioGroup>
          <Field label="Reason" required error={touched ? reasonError : null}>
            {(control) => (
              <Textarea
                {...control}
                value={reason}
                disabled={disabled}
                onChange={(event) =>
                  onChange({
                    ...choice,
                    override: {
                      outcome: choice.override?.outcome ?? "ELIGIBLE",
                      reason: event.target.value,
                    },
                  })
                }
              />
            )}
          </Field>
        </div>
      ) : null}
    </section>
  );
}
