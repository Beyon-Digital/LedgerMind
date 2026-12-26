//! Pick the bank account a vendor is paid into.
//!
//! Lists the selected vendor's active payees ("Main account, ****7890, INR"),
//! stays disabled until a vendor is chosen, and offers "Add bank details" under
//! the list. The full account number is never available here: only the masked
//! display the server returns.

import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button, EntityPicker, Field, type PickerItem } from "@finops/ui/primitives";

import { AddPayeeDialog } from "./AddPayeeDialog";
import { listBeneficiaries, suiteKeys, type Beneficiary } from "./api";

/** What the picker hands back. `id` is the payee's record id, for the bill's payee pin. */
export interface PayeeOption extends PickerItem {
  currency: string;
  /** False when no bank file can pay it: its number is not stored. */
  stored?: boolean;
}

export function payeeOption(payee: Beneficiary): PayeeOption {
  return {
    id: payee.beneficiary_id,
    label: `${payee.label}, ${payee.account_display}, ${payee.currency}`,
    currency: payee.currency,
    stored: payee.details_stored !== false,
    detail: payee.details_stored === false ? "Account number not stored" : undefined,
  };
}

export interface PayeePickerProps {
  /** The vendor the bill is from. Null until one is chosen. */
  partyId: string | null;
  /** The bill's currency: the default when adding bank details. */
  currency?: string;
  value: PayeeOption | null;
  onChange: (payee: PayeeOption | null) => void;
  disabled?: boolean;
  label?: string;
  error?: string | null;
}

export function PayeePicker({
  partyId,
  currency,
  value,
  onChange,
  disabled,
  label = "Payee bank account",
  error,
}: PayeePickerProps) {
  const queryClient = useQueryClient();
  const [adding, setAdding] = useState(false);

  const search = async (query: string, signal: AbortSignal): Promise<PayeeOption[]> => {
    if (!partyId) return [];
    const payees = await queryClient.fetchQuery({
      queryKey: suiteKeys.beneficiaries(partyId),
      queryFn: () => listBeneficiaries(partyId, { signal }),
      staleTime: 0,
    });
    const needle = query.toLowerCase();
    return payees.map(payeeOption).filter((p) => !needle || p.label.toLowerCase().includes(needle));
  };

  const locked = disabled || !partyId;

  return (
    <>
      <Field label={label} help={partyId ? undefined : "Choose a vendor first"} error={error}>
        {(c) => (
          <EntityPicker<PayeeOption>
            {...c}
            // Re-search when the vendor changes: the picker keys its results on open.
            key={partyId ?? "none"}
            value={value}
            onChange={onChange}
            search={search}
            disabled={locked}
            clearable
            placeholder="No payee chosen"
            searchPlaceholder="Search bank accounts"
            emptyText="No bank details on file."
            footer={
              <Button
                variant="ghost"
                size="compact"
                className="w-full justify-start"
                onClick={() => setAdding(true)}
              >
                Add bank details
              </Button>
            }
          />
        )}
      </Field>
      {partyId ? (
        <AddPayeeDialog
          open={adding}
          onOpenChange={setAdding}
          partyId={partyId}
          defaultCurrency={currency}
          onAdded={(payee) => onChange(payeeOption(payee))}
        />
      ) : null}
    </>
  );
}
