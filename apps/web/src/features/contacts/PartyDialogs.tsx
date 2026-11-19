//! Editors for one party's record: details (name, notes, roles, terms),
//! addresses, contact channels and tax identities. Each is a dialog over
//! `commercial.party.update`, gated by the party's `row_version`; an existing
//! address or channel is changed in place by id, never re-added.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  Select,
  Textarea,
} from "@finops/ui/primitives";

import {
  newAttemptKey,
  suiteKeys,
  updateParty,
  upsertPaymentTerms,
  type ChannelKind,
  type PartyAddress,
  type PartyChannel,
  type PartyPatch,
  type PartyRecord,
  type PartyRole,
  type PartyTaxIdentity,
  type PaymentTerms,
  type TaxTreatment,
} from "../suite/api";
import { workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  ADDRESS_KINDS,
  COUNTRIES,
  CURRENCIES,
  ROLES,
  ROLE_LABEL,
  TAX_IDENTITY_TYPES,
  TAX_TREATMENTS,
  addressChange,
  addressErrors,
  addressToForm,
  creditLimitError,
  emailError,
  identityReasonText,
  mergeReasonText,
  emptyAddressForm,
  phoneError,
  roleDiff,
  termsCodeError,
  termsLabel,
  type AddressForm,
} from "./partyModel";

/** Runs a party update once per submit with a stable attempt key, then
 * refreshes the record, the contacts list and the terms. Throws the server's
 * message on a refusal (a stale version, for example). */
export function usePartyUpdate(party: PartyRecord) {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const attempt = useRef(newAttemptKey("party-update"));
  const mutation = useMutation({
    mutationFn: (patch: PartyPatch) => updateParty(party, patch, attempt.current),
    onSuccess: async () => {
      attempt.current = newAttemptKey("party-update");
      await Promise.all([
        client.invalidateQueries({ queryKey: suiteKeys.party(party.party_id) }),
        client.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) }),
      ]);
    },
  });
  return mutation;
}

function FormDialog({
  open,
  onOpenChange,
  title,
  description,
  formId,
  submitLabel,
  pending,
  error,
  children,
  onSubmit,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  formId: string;
  submitLabel: string;
  pending: boolean;
  error: string | null;
  children: React.ReactNode;
  onSubmit: () => void;
}) {
  return (
    <Dialog open={open} onOpenChange={(next) => (pending ? undefined : onOpenChange(next))}>
      {open ? (
        <DialogContent
          title={title}
          description={description}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={pending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button variant="primary" type="submit" form={formId} disabled={pending}>
                {pending ? "Saving…" : submitLabel}
              </Button>
            </>
          }
        >
          <form
            id={formId}
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              event.stopPropagation();
              onSubmit();
            }}
          >
            {children}
            {error ? <InlineError message={error} /> : null}
          </form>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}

/** Select values cannot be empty, so "nothing chosen" is this sentinel. */
const NONE = "__none";

const message = (reason: unknown) =>
  reason instanceof Error
    ? (identityReasonText(reason.message) ?? mergeReasonText(reason.message) ?? reason.message)
    : "The change could not be saved. Try again.";

// ---------------------------------------------------------------------------
// Details: name, notes, roles, default payment terms
// ---------------------------------------------------------------------------

export function DetailsDialog({
  party,
  open,
  onOpenChange,
  terms,
}: {
  party: PartyRecord;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  terms: readonly PaymentTerms[];
}) {
  const update = usePartyUpdate(party);
  const client = useQueryClient();
  const [name, setName] = useState(party.display_name);
  const [notes, setNotes] = useState(party.notes);
  const [roles, setRoles] = useState<PartyRole[]>(party.roles);
  const [termsId, setTermsId] = useState(party.default_payment_terms_id ?? "");
  const [treatment, setTreatment] = useState<string>(party.tax_treatment ?? "");
  const [currency, setCurrency] = useState(party.default_currency ?? "");
  const [limit, setLimit] = useState(party.credit_limit ? trimLimit(party.credit_limit) : "");
  const [creating, setCreating] = useState(false);
  const [newCode, setNewCode] = useState("");
  const [newLabel, setNewLabel] = useState("");
  const [newDays, setNewDays] = useState("30");
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const termsKey = useRef(newAttemptKey("terms-upsert"));

  const nameError = name.trim()
    ? name.trim().length > 255
      ? "Use up to 255 characters."
      : null
    : "Enter a name.";
  const rolesError = roles.length === 0 ? "Choose at least one role." : null;
  const codeError = creating ? termsCodeError(newCode) : null;
  const labelError = creating && !newLabel.trim() ? "Enter a label." : null;
  const daysNumber = Number(newDays);
  const daysError =
    creating && !(Number.isInteger(daysNumber) && daysNumber >= 0 && daysNumber <= 999)
      ? "Enter a whole number of days, 0 or more."
      : null;
  const limitError = creditLimitError(limit);
  const invalid = Boolean(
    nameError || rolesError || codeError || labelError || daysError || limitError,
  );

  const submit = async () => {
    setSubmitted(true);
    setError(null);
    if (invalid) return;
    try {
      let chosenTerms = termsId;
      if (creating) {
        const created = await upsertPaymentTerms(
          { code: newCode.trim(), label: newLabel.trim(), due_days: daysNumber },
          termsKey.current,
        );
        chosenTerms = created.payment_terms_id;
        await client.invalidateQueries({ queryKey: suiteKeys.paymentTerms() });
      }
      const { open: openRoles, close: closeRoles } = roleDiff(party.roles, roles);
      const patch: PartyPatch = {
        open_roles: openRoles,
        close_roles: closeRoles,
        ...(name.trim() !== party.display_name ? { display_name: name.trim() } : {}),
        ...(notes !== party.notes ? { notes } : {}),
        ...(chosenTerms && chosenTerms !== (party.default_payment_terms_id ?? "")
          ? { default_payment_terms_id: chosenTerms }
          : {}),
        ...(treatment && treatment !== party.tax_treatment
          ? { tax_treatment: treatment as TaxTreatment }
          : {}),
        ...(currency && currency !== party.default_currency ? { default_currency: currency } : {}),
        ...(limit.trim() && limit.trim() !== trimLimit(party.credit_limit ?? "")
          ? { credit_limit: limit.trim() }
          : {}),
        clear_fields: [
          ...(!treatment && party.tax_treatment ? (["tax_treatment"] as const) : []),
          ...(!currency && party.default_currency ? (["default_currency"] as const) : []),
          ...(!limit.trim() && party.credit_limit ? (["credit_limit"] as const) : []),
          ...(!termsId && party.default_payment_terms_id
            ? (["default_payment_terms"] as const)
            : []),
        ],
      };
      await update.mutateAsync(patch);
      onOpenChange(false);
    } catch (reason) {
      setError(message(reason));
    }
  };

  return (
    <FormDialog
      open={open}
      onOpenChange={onOpenChange}
      title="Edit details"
      description={`Changes how ${party.display_name} appears and which terms new documents start with.`}
      formId="party-details-form"
      submitLabel="Save"
      pending={update.isPending}
      error={error}
      onSubmit={() => void submit()}
    >
      <Field label="Name" required error={submitted ? nameError : null}>
        {(c) => (
          <Input {...c} value={name} maxLength={255} onChange={(e) => setName(e.target.value)} />
        )}
      </Field>
      <fieldset className="flex flex-col gap-2">
        <legend className="text-sm font-medium text-text">Roles</legend>
        <div className="flex flex-wrap gap-4">
          {ROLES.map((role) => (
            <label key={role} className="flex min-h-10 items-center gap-2 text-base text-text">
              <input
                type="checkbox"
                className="size-4 accent-accent"
                checked={roles.includes(role)}
                onChange={(e) =>
                  setRoles((prev) =>
                    e.target.checked ? [...prev, role] : prev.filter((r) => r !== role),
                  )
                }
              />
              {ROLE_LABEL[role]}
            </label>
          ))}
        </div>
        {submitted && rolesError ? (
          <p role="alert" className="text-sm text-danger">
            {rolesError}
          </p>
        ) : null}
      </fieldset>
      {creating ? (
        <div className="flex flex-col gap-4 border-t border-border pt-4">
          <p className="text-sm font-medium text-text">New payment terms</p>
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label="Code" required error={submitted ? codeError : null}>
              {(c) => (
                <Input
                  {...c}
                  value={newCode}
                  maxLength={31}
                  autoCapitalize="characters"
                  onChange={(e) => setNewCode(e.target.value)}
                />
              )}
            </Field>
            <Field label="Days until due" required error={submitted ? daysError : null}>
              {(c) => (
                <Input
                  {...c}
                  inputMode="numeric"
                  className="tabular-nums"
                  value={newDays}
                  onChange={(e) => setNewDays(e.target.value)}
                />
              )}
            </Field>
          </div>
          <Field label="Label" required error={submitted ? labelError : null}>
            {(c) => (
              <Input
                {...c}
                value={newLabel}
                maxLength={127}
                onChange={(e) => setNewLabel(e.target.value)}
              />
            )}
          </Field>
          <div>
            <Button variant="ghost" size="compact" onClick={() => setCreating(false)}>
              Choose existing terms
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-2">
          <Field label="Default payment terms" help="New invoices and bills start with these.">
            {(c) => (
              <Select
                id={c.id}
                aria-describedby={c["aria-describedby"]}
                value={termsId || NONE}
                onValueChange={(v) => setTermsId(v === NONE ? "" : v)}
                placeholder="No default"
                options={[
                  { value: NONE, label: "No default" },
                  ...terms.map((t) => ({ value: t.payment_terms_id, label: termsLabel(t) })),
                ]}
              />
            )}
          </Field>
          <div>
            <Button variant="ghost" size="compact" onClick={() => setCreating(true)}>
              New payment terms
            </Button>
          </div>
        </div>
      )}
      <Field
        label="Tax treatment"
        help={
          TAX_TREATMENTS.find((t) => t.value === treatment)?.help ??
          "How this party is registered for tax."
        }
      >
        {(c) => (
          <Select
            id={c.id}
            aria-describedby={c["aria-describedby"]}
            value={treatment || NONE}
            onValueChange={(v) => setTreatment(v === NONE ? "" : v)}
            placeholder="Not set"
            options={[
              { value: NONE, label: "Not set" },
              ...TAX_TREATMENTS.map((t) => ({ value: t.value, label: t.label })),
            ]}
          />
        )}
      </Field>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="Default currency">
          {(c) => (
            <Select
              id={c.id}
              aria-describedby={c["aria-describedby"]}
              value={currency || NONE}
              onValueChange={(v) => setCurrency(v === NONE ? "" : v)}
              placeholder="Workspace currency"
              options={[
                { value: NONE, label: "Workspace currency" },
                ...(currency && !CURRENCIES.includes(currency)
                  ? [currency, ...CURRENCIES]
                  : CURRENCIES
                ).map((code) => ({ value: code, label: code })),
              ]}
            />
          )}
        </Field>
        <Field
          label="Credit limit"
          help="Leave empty for no limit."
          error={submitted ? limitError : null}
        >
          {(c) => (
            <Input
              {...c}
              inputMode="decimal"
              className="tabular-nums"
              value={limit}
              onChange={(e) => setLimit(e.target.value)}
            />
          )}
        </Field>
      </div>
      <Field label="Notes">
        {(c) => <Textarea {...c} value={notes} onChange={(e) => setNotes(e.target.value)} />}
      </Field>
    </FormDialog>
  );
}

/** "125000.5000" shows as "125000.5": trailing zeros dropped, digits untouched. */
function trimLimit(text: string): string {
  return text.includes(".") ? text.replace(/0+$/, "").replace(/\.$/, "") : text;
}

// ---------------------------------------------------------------------------
// Address
// ---------------------------------------------------------------------------

export function AddressDialog({
  party,
  address,
  open,
  onOpenChange,
  defaultCountry,
}: {
  party: PartyRecord;
  address?: PartyAddress;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  defaultCountry: string;
}) {
  const update = usePartyUpdate(party);
  const [form, setForm] = useState<AddressForm>(
    address ? addressToForm(address) : emptyAddressForm(defaultCountry),
  );
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("address"));
  const errors = addressErrors(form);
  const set = <K extends keyof AddressForm>(k: K, v: AddressForm[K]) =>
    setForm((prev) => ({ ...prev, [k]: v }));

  const submit = async () => {
    setSubmitted(true);
    setError(null);
    if (Object.keys(errors).length > 0) return;
    try {
      await update.mutateAsync({ addresses: [addressChange(form, key.current, address)] });
      onOpenChange(false);
    } catch (reason) {
      setError(message(reason));
    }
  };
  const countries = COUNTRIES.some((c) => c.value === form.country)
    ? COUNTRIES
    : [{ value: form.country, label: form.country }, ...COUNTRIES];

  return (
    <FormDialog
      open={open}
      onOpenChange={onOpenChange}
      title={address ? "Edit address" : "Add an address"}
      description={
        address ? "Changes this address in place." : "Invoices and bills can pick it by kind."
      }
      formId="party-address-form"
      submitLabel={address ? "Save" : "Add address"}
      pending={update.isPending}
      error={error}
      onSubmit={() => void submit()}
    >
      <Field label="Kind">
        {(c) => (
          <Select
            id={c.id}
            aria-describedby={c["aria-describedby"]}
            value={form.kind}
            onValueChange={(v) => set("kind", v as AddressForm["kind"])}
            options={ADDRESS_KINDS.map((k) => ({ value: k.value, label: k.label }))}
          />
        )}
      </Field>
      <Field label="Street address" required error={submitted ? (errors.line1 ?? null) : null}>
        {(c) => (
          <Input
            {...c}
            value={form.line1}
            maxLength={255}
            onChange={(e) => set("line1", e.target.value)}
          />
        )}
      </Field>
      <Field label="Address line 2" error={submitted ? (errors.line2 ?? null) : null}>
        {(c) => (
          <Input
            {...c}
            value={form.line2}
            maxLength={255}
            onChange={(e) => set("line2", e.target.value)}
          />
        )}
      </Field>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="City" error={submitted ? (errors.city ?? null) : null}>
          {(c) => (
            <Input
              {...c}
              value={form.city}
              maxLength={127}
              onChange={(e) => set("city", e.target.value)}
            />
          )}
        </Field>
        <Field label="State or region" error={submitted ? (errors.region ?? null) : null}>
          {(c) => (
            <Input
              {...c}
              value={form.region}
              maxLength={127}
              onChange={(e) => set("region", e.target.value)}
            />
          )}
        </Field>
        <Field label="Postal code" error={submitted ? (errors.postalCode ?? null) : null}>
          {(c) => (
            <Input
              {...c}
              className="tabular-nums"
              value={form.postalCode}
              maxLength={31}
              onChange={(e) => set("postalCode", e.target.value)}
            />
          )}
        </Field>
        <Field label="Country" error={submitted ? (errors.country ?? null) : null}>
          {(c) => (
            <Select
              id={c.id}
              aria-describedby={c["aria-describedby"]}
              value={form.country}
              onValueChange={(v) => set("country", v)}
              options={countries.map((x) => ({ value: x.value, label: x.label }))}
            />
          )}
        </Field>
      </div>
      <label className="flex min-h-10 items-center gap-2 text-base text-text">
        <input
          type="checkbox"
          className="size-4 accent-accent"
          checked={form.primary}
          onChange={(e) => set("primary", e.target.checked)}
        />
        Primary{" "}
        {form.kind === "OTHER"
          ? "address"
          : `${ADDRESS_KINDS.find((k) => k.value === form.kind)?.label.toLowerCase()} address`}
      </label>
    </FormDialog>
  );
}

// ---------------------------------------------------------------------------
// Contact channel (email or phone)
// ---------------------------------------------------------------------------

export function ChannelDialog({
  party,
  kind,
  channel,
  open,
  onOpenChange,
}: {
  party: PartyRecord;
  kind: Extract<ChannelKind, "EMAIL" | "PHONE">;
  channel?: PartyChannel;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const update = usePartyUpdate(party);
  const [value, setValue] = useState(channel?.channel_value ?? "");
  const [primary, setPrimary] = useState(
    channel?.is_primary ?? !party.channels.some((c) => c.channel === kind),
  );
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("channel"));
  const noun = kind === "EMAIL" ? "email address" : "phone number";
  const fieldError = kind === "EMAIL" ? emailError(value) : phoneError(value);

  const submit = async () => {
    setSubmitted(true);
    setError(null);
    if (fieldError) return;
    try {
      await update.mutateAsync({
        channels: [
          {
            ...(channel ? { channel_id: channel.channel_id } : {}),
            channel_key: key.current,
            channel: kind,
            channel_value: value.trim(),
            is_primary: primary,
          },
        ],
      });
      onOpenChange(false);
    } catch (reason) {
      setError(message(reason));
    }
  };

  return (
    <FormDialog
      open={open}
      onOpenChange={onOpenChange}
      title={
        channel ? `Edit ${noun}` : `Add an ${kind === "EMAIL" ? "email address" : "phone number"}`
      }
      formId="party-channel-form"
      submitLabel={channel ? "Save" : "Add"}
      pending={update.isPending}
      error={error}
      onSubmit={() => void submit()}
    >
      <Field
        label={kind === "EMAIL" ? "Email address" : "Phone number"}
        required
        error={submitted ? fieldError : null}
      >
        {(c) => (
          <Input
            {...c}
            type={kind === "EMAIL" ? "email" : "tel"}
            autoComplete="off"
            value={value}
            maxLength={255}
            onChange={(e) => setValue(e.target.value)}
          />
        )}
      </Field>
      <label className="flex min-h-10 items-center gap-2 text-base text-text">
        <input
          type="checkbox"
          className="size-4 accent-accent"
          checked={primary}
          onChange={(e) => setPrimary(e.target.checked)}
        />
        Use as the main {noun}
      </label>
    </FormDialog>
  );
}

// ---------------------------------------------------------------------------
// Tax identity
// ---------------------------------------------------------------------------

export function TaxIdentityDialog({
  party,
  identity,
  open,
  onOpenChange,
  defaultCountry,
}: {
  party: PartyRecord;
  identity?: PartyTaxIdentity;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  defaultCountry: string;
}) {
  const update = usePartyUpdate(party);
  const [country, setCountry] = useState(identity?.jurisdiction ?? defaultCountry);
  const [type, setType] = useState(
    identity?.identity_type ?? (defaultCountry === "IN" ? "GSTIN" : "VAT"),
  );
  const [value, setValue] = useState(identity?.identity_value ?? "");
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const valueError = value.trim()
    ? value.trim().length > 63
      ? "Use up to 63 characters."
      : null
    : "Enter the number.";
  const types = TAX_IDENTITY_TYPES.some((t) => t.value === type)
    ? TAX_IDENTITY_TYPES
    : [{ value: type, label: type }, ...TAX_IDENTITY_TYPES];
  const countries = COUNTRIES.some((c) => c.value === country)
    ? COUNTRIES
    : [{ value: country, label: country }, ...COUNTRIES];

  const [duplicate, setDuplicate] = useState(false);
  const submit = async (acknowledge = false) => {
    setSubmitted(true);
    setError(null);
    if (valueError) return;
    try {
      await update.mutateAsync({
        tax_identities: [
          { jurisdiction: country, identity_type: type, identity_value: value.trim() },
        ],
        ...(acknowledge ? { acknowledge_duplicates: true } : {}),
      });
      onOpenChange(false);
    } catch (reason) {
      setDuplicate(reason instanceof Error && reason.message.includes("duplicate_party"));
      setError(message(reason));
    }
  };

  return (
    <FormDialog
      open={open}
      onOpenChange={onOpenChange}
      title={identity ? "Edit tax number" : "Add a tax number"}
      description="One number per country and type. Saving the same country and type replaces it."
      formId="party-tax-form"
      submitLabel={identity ? "Save" : "Add"}
      pending={update.isPending}
      error={error}
      onSubmit={() => void submit()}
    >
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="Country">
          {(c) => (
            <Select
              id={c.id}
              aria-describedby={c["aria-describedby"]}
              value={country}
              disabled={Boolean(identity)}
              onValueChange={setCountry}
              options={countries.map((x) => ({ value: x.value, label: x.label }))}
            />
          )}
        </Field>
        <Field label="Type">
          {(c) => (
            <Select
              id={c.id}
              aria-describedby={c["aria-describedby"]}
              value={type}
              disabled={Boolean(identity)}
              onValueChange={setType}
              options={types.map((x) => ({ value: x.value, label: x.label }))}
            />
          )}
        </Field>
      </div>
      <Field label="Number" required error={submitted ? valueError : null}>
        {(c) => (
          <Input
            {...c}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="characters"
            className="tabular-nums"
            value={value}
            maxLength={63}
            onChange={(e) => setValue(e.target.value)}
          />
        )}
      </Field>
      {duplicate ? (
        <div>
          <Button variant="secondary" disabled={update.isPending} onClick={() => void submit(true)}>
            Save anyway
          </Button>
        </div>
      ) : null}
    </FormDialog>
  );
}

// ---------------------------------------------------------------------------
// Remove one address, channel or tax number
// ---------------------------------------------------------------------------

export function RemoveDialog({
  party,
  title,
  description,
  patch,
  open,
  onOpenChange,
}: {
  party: PartyRecord;
  title: string;
  description: string;
  patch: PartyPatch;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const update = usePartyUpdate(party);
  const [error, setError] = useState<string | null>(null);
  const run = async () => {
    setError(null);
    try {
      await update.mutateAsync(patch);
      onOpenChange(false);
    } catch (reason) {
      setError(message(reason));
    }
  };
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => (update.isPending ? undefined : onOpenChange(next))}
    >
      {open ? (
        <DialogContent
          title={title}
          description={description}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={update.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                disabled={update.isPending}
                onClick={() => void run()}
              >
                {update.isPending ? "Removing…" : "Remove"}
              </Button>
            </>
          }
        >
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
