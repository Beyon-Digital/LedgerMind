//! Add a payee's bank details.
//!
//! The account number is sealed server-side. It goes ONLY to
//! `commercial.bank_detail.store` (under a random attempt key, never one derived
//! from the number); the reference that comes back is what
//! `commercial.beneficiary.register` records, together with the masked display.
//! The number is cleared from state as soon as the store succeeds, on close and
//! on unmount, and is never logged, keyed on, or shown again.

import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  Select,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { getOperationAvailability } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import {
  newAttemptKey,
  registerBeneficiary,
  storeBankDetail,
  suiteKeys,
  type Beneficiary,
} from "./api";

const COMMON_CURRENCIES = [
  "INR",
  "USD",
  "EUR",
  "GBP",
  "AUD",
  "CAD",
  "SGD",
  "AED",
  "JPY",
  "CHF",
  "CNY",
  "HKD",
  "NZD",
  "ZAR",
] as const;

export const VAULT_UNAVAILABLE_MESSAGE =
  "Bank details can't be stored yet because this server has no encryption key. Ask your administrator to set FINANCE_SECRETS_KEY.";

export const VAULT_KEY_INVALID_MESSAGE =
  "Bank details can't be stored because this server's encryption key is not valid. Ask your administrator to check FINANCE_SECRETS_KEY.";

const STORE_OPERATION = "commercial.bank_detail.store";

/** The notice to show before submit, when the capability report says the vault
 * cannot take bank details. Any other state (including an unreadable report)
 * shows nothing and lets the server decide. */
export function vaultNotice(reason: string | null | undefined): string | null {
  if (reason === "vault_not_configured") return VAULT_UNAVAILABLE_MESSAGE;
  if (reason === "vault_key_invalid") return VAULT_KEY_INVALID_MESSAGE;
  return null;
}

/** Spaces and hyphens are formatting, not part of the number (the server strips them too). */
export function strip(value: string): string {
  return value.replace(/[\s-]/g, "");
}

/** Mirrors the server: 5 to 20 digits, or IBAN-shaped (2 letters, 2 digits, then
 * letters or digits, 15 to 34 in all). Shape only; the bank decides if it exists. */
export function accountNumberError(raw: string): string | null {
  const value = strip(raw);
  if (!value) return "Enter the account number.";
  if (!/^[A-Za-z0-9]+$/.test(value)) return "Use letters and digits only.";
  if (/^\d+$/.test(value)) {
    return value.length >= 5 && value.length <= 20 ? null : "Enter 5 to 20 digits.";
  }
  return /^[A-Za-z]{2}\d{2}[A-Za-z0-9]{11,30}$/.test(value)
    ? null
    : "Enter 5 to 20 digits, or an IBAN that starts with two letters and two digits.";
}

/** Optional: up to 16 letters or digits (IFSC, sort code, SWIFT). */
export function routingCodeError(raw: string): string | null {
  const value = strip(raw);
  if (!value) return null;
  return /^[A-Za-z0-9]{1,16}$/.test(value) ? null : "Use up to 16 letters or digits.";
}

export function isVaultUnavailable(message: string): boolean {
  const text = message.toLowerCase();
  return text.includes("bank_detail_vault") || text.includes("feature_unavailable");
}

export interface AddPayeeDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  partyId: string;
  /** The bill's currency, offered first. */
  defaultCurrency?: string;
  /** Called once with the recorded payee. */
  onAdded: (payee: Beneficiary) => void;
}

/** Mounted only while open, so every open is a fresh attempt: blank number and a
 * new attempt key. */
export function AddPayeeDialog({ open, onOpenChange, ...rest }: AddPayeeDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      {open ? <AddPayeeForm onOpenChange={onOpenChange} {...rest} /> : null}
    </Dialog>
  );
}

function AddPayeeForm({
  onOpenChange,
  partyId,
  defaultCurrency,
  onAdded,
}: Omit<AddPayeeDialogProps, "open">) {
  const queryClient = useQueryClient();
  const [label, setLabel] = useState("Main account");
  const [currency, setCurrency] = useState(defaultCurrency || "INR");
  const [holder, setHolder] = useState("");
  const [accountNumber, setAccountNumber] = useState("");
  const [routing, setRouting] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Set once the vault has the number; from then on only the register step can fail. */
  const [stored, setStored] = useState<{ secret_ref: string; account_display: string } | null>(
    null,
  );

  // One random key per attempt. A retry of the same details reuses it; editing
  // any sealed field after a failed try starts a new attempt.
  const attemptKey = useRef(newAttemptKey("bank-detail"));
  const attempted = useRef(false);
  const register = useAttempt("commercial.beneficiary.register");
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      setAccountNumber("");
    };
  }, []);

  const touchSealed = () => {
    if (!attempted.current) return;
    attempted.current = false;
    attemptKey.current = newAttemptKey("bank-detail");
  };

  // Asked once per dialog. A failed or missing report never blocks the form.
  const availability = useQuery({
    queryKey: [...workspaceKeys.tenant(), "capabilities", STORE_OPERATION],
    queryFn: ({ signal }) => getOperationAvailability(STORE_OPERATION, { signal }),
    staleTime: stale.feed,
    retry: false,
  });
  const vaultBlock = vaultNotice(availability.data?.reason);

  const labelError = label.trim() ? null : "Enter a name for this account.";
  const numberError = stored ? null : accountNumberError(accountNumber);
  const routingError = routingCodeError(routing);
  const holderError = holder.trim().length > 120 ? "Use up to 120 characters." : null;
  const invalid = Boolean(labelError || numberError || routingError || holderError);

  const common: readonly string[] = COMMON_CURRENCIES;
  const currencies = common.includes(currency) ? common : [currency, ...common];

  const save = async () => {
    setSubmitted(true);
    if (invalid || busy) return;
    setBusy(true);
    setError(null);
    let sealed = stored;
    try {
      if (!sealed) {
        sealed = await storeBankDetail(
          {
            account_number: strip(accountNumber),
            routing_code: strip(routing) || undefined,
            account_holder: holder.trim() || undefined,
          },
          attemptKey.current,
        );
        attempted.current = true;
        // The vault has it. Never keep the number in state past this point.
        if (alive.current) {
          setAccountNumber("");
          setStored(sealed);
        }
      }
      const details = {
        party_id: partyId,
        label: label.trim(),
        currency,
        account_display: sealed.account_display,
        secret_ref: sealed.secret_ref,
      };
      const payee = await register.hold(details, (key) => registerBeneficiary(details, key));
      await queryClient.invalidateQueries({ queryKey: suiteKeys.beneficiaries(partyId) });
      if (alive.current) {
        setAccountNumber("");
        onAdded(payee);
        onOpenChange(false);
      }
    } catch (reason) {
      attempted.current = true;
      const message = reason instanceof Error ? reason.message : "";
      // What is stored is not what the payee would show: only storing it again helps.
      const mismatched = /payee_account_mismatch|payee_details_not_in_vault/.test(message);
      if (alive.current && mismatched) {
        attemptKey.current = newAttemptKey("bank-detail");
        attempted.current = false;
        setStored(null);
        setSubmitted(false);
        setError("The stored account doesn’t match this payee. Enter the account number again.");
      } else if (alive.current) {
        setError(
          isVaultUnavailable(message)
            ? VAULT_UNAVAILABLE_MESSAGE
            : sealed
              ? `The bank details are stored, but the payee was not recorded. ${message}`.trim()
              : message || "The bank details were not saved. Check them and try again.",
        );
      }
    } finally {
      if (alive.current) setBusy(false);
    }
  };

  return (
    <DialogContent
      title="Add bank details"
      size="md"
      footer={
        <>
          <DialogClose asChild>
            <Button variant="secondary">Cancel</Button>
          </DialogClose>
          <Button
            variant="primary"
            type="submit"
            form="add-payee-form"
            disabled={busy || vaultBlock !== null}
          >
            {busy ? "Saving" : "Save payee"}
          </Button>
        </>
      }
    >
      <form
        id="add-payee-form"
        className="flex flex-col gap-4"
        noValidate
        autoComplete="off"
        onSubmit={(event) => {
          event.preventDefault();
          event.stopPropagation();
          void save();
        }}
      >
        {vaultBlock ? <InlineError message={vaultBlock} /> : null}
        <Field label="Label" error={submitted ? labelError : null}>
          {(c) => <Input {...c} value={label} onChange={(e) => setLabel(e.target.value)} />}
        </Field>
        <Field label="Currency">
          {(c) => (
            <Select
              {...c}
              value={currency}
              onValueChange={setCurrency}
              options={currencies.map((code) => ({ value: code, label: code }))}
            />
          )}
        </Field>
        <Field label="Account holder" help="Optional" error={submitted ? holderError : null}>
          {(c) => (
            <Input
              {...c}
              value={holder}
              onChange={(e) => {
                touchSealed();
                setHolder(e.target.value);
              }}
            />
          )}
        </Field>
        {stored ? (
          <div className="flex flex-col gap-2">
            <p className="text-sm font-medium text-text">Account number</p>
            <p className="text-base text-text">{stored.account_display}</p>
          </div>
        ) : (
          <Field label="Account number" required error={submitted ? numberError : null}>
            {(c) => (
              <Input
                {...c}
                value={accountNumber}
                autoComplete="off"
                spellCheck={false}
                autoCapitalize="characters"
                onChange={(e) => {
                  touchSealed();
                  setAccountNumber(e.target.value);
                }}
              />
            )}
          </Field>
        )}
        <Field label="Routing code" help="Optional" error={submitted ? routingError : null}>
          {(c) => (
            <Input
              {...c}
              value={routing}
              autoComplete="off"
              spellCheck={false}
              autoCapitalize="characters"
              onChange={(e) => {
                touchSealed();
                setRouting(e.target.value);
              }}
            />
          )}
        </Field>
        {error ? <InlineError message={error} /> : null}
      </form>
    </DialogContent>
  );
}
