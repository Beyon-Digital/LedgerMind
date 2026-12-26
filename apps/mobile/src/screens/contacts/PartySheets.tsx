//! The editors of one contact's record: details, email and phone, addresses,
//! tax numbers, bank details and merging a duplicate. Each change is gated by
//! the record's `row_version`; an existing line is changed in place by id.

import React, { useState } from "react";
import { Alert, View } from "react-native";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Choice,
  FormField,
  Kv,
  NativeHost,
  NativeSwitch,
  NText,
} from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { attemptKey } from "../../lib/attempt-key";
import {
  accountNumberError,
  ADDRESS_KINDS,
  COUNTRIES,
  countryLabel,
  createPaymentTerms,
  creditLimitError,
  currencyOptions,
  emailError,
  mergeParties,
  partyRefusal,
  phoneError,
  registerBeneficiary,
  ROLE_LABEL,
  roleDiff,
  ROLES,
  routingCodeError,
  storeBankDetail,
  stripNumber,
  TAX_IDENTITY_TYPES,
  TAX_TREATMENTS,
  termsCodeError,
  termsLabel,
  updateParty,
  type AddressKind,
  type PartyAddress,
  type PartyChannel,
  type PartyDuplicate,
  type PartyPatch,
  type PartyRecord,
  type PartyRole,
  type PartyTaxIdentity,
  type PaymentTerms,
  type TaxTreatment,
} from "../../lib/contacts";
import { suiteKeys, trimZeros, useAttempt, useCan } from "../../lib/items";
import { workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { Field, InlineError } from "../items/parts";

function useRefreshParty() {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  return () =>
    Promise.all([
      client.invalidateQueries({ queryKey: suiteKeys(tenant).root }),
      client.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) }),
    ]);
}

/** One `commercial.party.update` per submit. */
export function usePartyWrite(party: PartyRecord, done?: () => void) {
  const refresh = useRefreshParty();
  const attempt = useAttempt("party-update");
  return useMutation({
    meta: { success: "Contact saved" },
    mutationFn: (patch: PartyPatch) => updateParty(party, patch, attempt.key()),
    onSuccess: async () => {
      attempt.settle();
      await refresh();
      done?.();
    },
    onError: (reason) => attempt.settle(reason),
  });
}

const failure = (error: unknown) => (error ? partyRefusal(error) : null);

function Toggle({
  label,
  value,
  onChange,
}: {
  label: string;
  value: boolean;
  onChange: (value: boolean) => void;
}): React.JSX.Element {
  return (
    <NativeHost fit style={{ marginBottom: 8 }}>
      <NativeSwitch label={label} value={value} onValueChange={onChange} />
    </NativeHost>
  );
}

/** Remove one line of the record, after asking. */
function RemoveButton({
  title,
  what,
  onConfirm,
}: {
  title: string;
  what: string;
  onConfirm: () => void;
}): React.JSX.Element {
  return (
    <Button
      variant="danger"
      style={{ marginTop: 10 }}
      onPress={() =>
        Alert.alert(title, `${what} is removed from this record.`, [
          { text: "Cancel", style: "cancel" },
          { text: "Remove", style: "destructive", onPress: onConfirm },
        ])
      }
    >
      Remove
    </Button>
  );
}

export function DetailsSheet({
  party,
  terms,
  onClose,
}: {
  party: PartyRecord;
  terms: PaymentTerms[];
  onClose: () => void;
}): React.JSX.Element {
  const update = usePartyWrite(party, onClose);
  const refresh = useRefreshParty();
  const termsAttempt = useAttempt("terms-upsert");
  const [name, setName] = useState(party.display_name);
  const [notes, setNotes] = useState(party.notes);
  const [roles, setRoles] = useState<PartyRole[]>(party.roles);
  const [termsId, setTermsId] = useState(party.default_payment_terms_id ?? "");
  const [treatment, setTreatment] = useState<string>(party.tax_treatment ?? "");
  const [currency, setCurrency] = useState(party.default_currency ?? "");
  const [limit, setLimit] = useState(trimZeros(party.credit_limit ?? ""));
  const [creating, setCreating] = useState(false);
  const [code, setCode] = useState("");
  const [label, setLabel] = useState("");
  const [days, setDays] = useState("30");
  const [submitted, setSubmitted] = useState(false);
  const errors = {
    name: name.trim() ? null : "Enter a name.",
    roles: roles.length ? null : "Choose at least one role.",
    limit: creditLimitError(limit),
    code: creating ? termsCodeError(code) : null,
    label: creating && !label.trim() ? "Enter a label." : null,
    days:
      creating && !/^\d{1,3}$/.test(days.trim())
        ? "Enter a whole number of days, 0 or more."
        : null,
  };
  const show = (problem: string | null) => (submitted ? problem : null);

  const newTerms = useMutation({
    mutationFn: () =>
      createPaymentTerms(
        { code: code.trim(), label: label.trim(), due_days: Number(days) },
        termsAttempt.key(),
      ),
    onSuccess: () => termsAttempt.settle(),
    onError: (reason) => termsAttempt.settle(reason),
  });

  const submit = async () => {
    setSubmitted(true);
    update.reset();
    if (Object.values(errors).some(Boolean)) return;
    let chosen = termsId;
    if (creating) {
      try {
        chosen = await newTerms.mutateAsync();
        await refresh();
      } catch {
        return;
      }
    }
    const diff = roleDiff(party.roles, roles);
    const clear: NonNullable<PartyPatch["clear_fields"]> = [];
    if (!treatment && party.tax_treatment) clear.push("tax_treatment");
    if (!currency && party.default_currency) clear.push("default_currency");
    if (!limit.trim() && party.credit_limit) clear.push("credit_limit");
    if (!chosen && party.default_payment_terms_id)
      clear.push("default_payment_terms");
    update.mutate({
      open_roles: diff.open,
      close_roles: diff.close,
      ...(name.trim() !== party.display_name
        ? { display_name: name.trim() }
        : {}),
      ...(notes !== party.notes ? { notes } : {}),
      ...(chosen && chosen !== (party.default_payment_terms_id ?? "")
        ? { default_payment_terms_id: chosen }
        : {}),
      ...(treatment && treatment !== party.tax_treatment
        ? { tax_treatment: treatment as TaxTreatment }
        : {}),
      ...(currency && currency !== party.default_currency
        ? { default_currency: currency }
        : {}),
      ...(limit.trim() && limit.trim() !== trimZeros(party.credit_limit ?? "")
        ? { credit_limit: limit.trim() }
        : {}),
      ...(clear.length ? { clear_fields: clear } : {}),
    });
  };

  return (
    <Sheet
      open
      title="Edit details"
      onClose={onClose}
      footer={
        <Button
          loading={update.isPending || newTerms.isPending}
          onPress={() => void submit()}
        >
          Save
        </Button>
      }
    >
      <Field
        label="Name"
        value={name}
        onChangeText={setName}
        maxLength={255}
        error={show(errors.name)}
      />
      <FormField label="Roles">
        {ROLES.map((role) => (
          <Toggle
            key={role}
            label={ROLE_LABEL[role]}
            value={roles.includes(role)}
            onChange={(on) =>
              setRoles((prev) =>
                on ? [...prev, role] : prev.filter((r) => r !== role),
              )
            }
          />
        ))}
        <InlineError message={show(errors.roles)} />
      </FormField>
      {creating ? (
        <View>
          <Field
            label="Code"
            value={code}
            onChangeText={setCode}
            autoCapitalize="characters"
            maxLength={31}
            error={show(errors.code)}
          />
          <Field
            label="Label"
            value={label}
            onChangeText={setLabel}
            maxLength={127}
            error={show(errors.label)}
          />
          <Field
            label="Days until due"
            value={days}
            onChangeText={setDays}
            keyboardType="number-pad"
            error={show(errors.days)}
          />
        </View>
      ) : (
        <FormField label="Default payment terms">
          <SearchPicker
            label="Default payment terms"
            value={termsId}
            placeholder="No default"
            clearLabel="No default"
            options={terms.map((t) => ({
              value: t.payment_terms_id,
              label: termsLabel(t),
            }))}
            onChange={setTermsId}
          />
        </FormField>
      )}
      <Button
        variant="ghost"
        size="sm"
        onPress={() => setCreating((on) => !on)}
        style={{ marginBottom: 12 }}
      >
        {creating ? "Choose existing terms" : "New payment terms"}
      </Button>
      <FormField label="Tax treatment">
        <SearchPicker
          label="Tax treatment"
          value={treatment}
          placeholder="Not set"
          clearLabel="Not set"
          options={[...TAX_TREATMENTS]}
          onChange={setTreatment}
        />
      </FormField>
      <FormField label="Default currency">
        <SearchPicker
          label="Default currency"
          value={currency}
          placeholder="Workspace currency"
          clearLabel="Workspace currency"
          options={currencyOptions(currency)}
          onChange={setCurrency}
        />
      </FormField>
      <Field
        label="Credit limit"
        value={limit}
        onChangeText={setLimit}
        keyboardType="decimal-pad"
        placeholder="No limit"
        error={show(errors.limit)}
      />
      <Field label="Notes" value={notes} onChangeText={setNotes} multiline />
      <InlineError message={failure(newTerms.error ?? update.error)} />
    </Sheet>
  );
}

export function ChannelSheet({
  party,
  kind,
  channel,
  onClose,
}: {
  party: PartyRecord;
  kind: "EMAIL" | "PHONE";
  channel?: PartyChannel;
  onClose: () => void;
}): React.JSX.Element {
  const update = usePartyWrite(party, onClose);
  const [value, setValue] = useState(channel?.channel_value ?? "");
  const [primary, setPrimary] = useState(
    channel?.is_primary ?? !party.channels.some((c) => c.channel === kind),
  );
  const [submitted, setSubmitted] = useState(false);
  const [key] = useState(() => attemptKey("channel"));
  const email = kind === "EMAIL";
  const noun = email ? "email address" : "phone number";
  const problem = email ? emailError(value) : phoneError(value);

  return (
    <Sheet
      open
      title={channel ? `Edit ${noun}` : `Add ${email ? "an" : "a"} ${noun}`}
      onClose={onClose}
      footer={
        <Button
          loading={update.isPending}
          onPress={() => {
            setSubmitted(true);
            if (problem) return;
            update.mutate({
              channels: [
                {
                  ...(channel ? { channel_id: channel.channel_id } : {}),
                  channel_key: key,
                  channel: kind,
                  channel_value: value.trim(),
                  is_primary: primary,
                },
              ],
            });
          }}
        >
          {channel ? "Save" : "Add"}
        </Button>
      }
    >
      <Field
        label={email ? "Email address" : "Phone number"}
        value={value}
        onChangeText={setValue}
        keyboardType={email ? "email-address" : "phone-pad"}
        autoCapitalize="none"
        autoCorrect={false}
        maxLength={255}
        error={submitted ? problem : null}
      />
      <Toggle
        label={`Use as the main ${noun}`}
        value={primary}
        onChange={setPrimary}
      />
      <InlineError message={failure(update.error)} />
      {channel ? (
        <RemoveButton
          title={`Remove ${noun}?`}
          what={channel.channel_value}
          onConfirm={() =>
            update.mutate({ remove_channel_ids: [channel.channel_id] })
          }
        />
      ) : null}
    </Sheet>
  );
}

export function AddressSheet({
  party,
  address,
  country: defaultCountry,
  onClose,
}: {
  party: PartyRecord;
  address?: PartyAddress;
  country: string;
  onClose: () => void;
}): React.JSX.Element {
  const update = usePartyWrite(party, onClose);
  const [kind, setKind] = useState<AddressKind>(
    address?.address_kind ?? "BILLING",
  );
  const [line1, setLine1] = useState(address?.line1 ?? "");
  const [line2, setLine2] = useState(address?.line2 ?? "");
  const [city, setCity] = useState(address?.city ?? "");
  const [region, setRegion] = useState(address?.region ?? "");
  const [postal, setPostal] = useState(address?.postal_code ?? "");
  const [country, setCountry] = useState(
    address?.country_code ?? defaultCountry,
  );
  const [primary, setPrimary] = useState(address?.is_primary ?? false);
  const [submitted, setSubmitted] = useState(false);
  const [key] = useState(() => attemptKey("address"));
  const problem = line1.trim() ? null : "Enter the street address.";
  const clean = (v: string) => v.trim() || null;
  const kindWord = ADDRESS_KINDS.find((k) => k.value === kind)?.label;
  const countries = COUNTRIES.some((c) => c.value === country)
    ? [...COUNTRIES]
    : [{ value: country, label: country }, ...COUNTRIES];

  return (
    <Sheet
      open
      title={address ? "Edit address" : "Add an address"}
      onClose={onClose}
      footer={
        <Button
          loading={update.isPending}
          onPress={() => {
            setSubmitted(true);
            if (problem) return;
            update.mutate({
              addresses: [
                {
                  ...(address ? { address_id: address.address_id } : {}),
                  address_key: key,
                  address_kind: kind,
                  line1: line1.trim(),
                  line2: clean(line2),
                  city: clean(city),
                  region: clean(region),
                  postal_code: clean(postal),
                  country_code: country,
                  is_primary: primary,
                },
              ],
            });
          }}
        >
          {address ? "Save" : "Add address"}
        </Button>
      }
    >
      <FormField label="Kind">
        <SearchPicker
          label="Kind"
          value={kind}
          placeholder="Kind"
          options={[...ADDRESS_KINDS]}
          onChange={(v) => setKind(v as AddressKind)}
        />
      </FormField>
      <Field
        label="Street address"
        value={line1}
        onChangeText={setLine1}
        maxLength={255}
        error={submitted ? problem : null}
      />
      <Field
        label="Address line 2"
        value={line2}
        onChangeText={setLine2}
        maxLength={255}
      />
      <Field label="City" value={city} onChangeText={setCity} maxLength={127} />
      <Field
        label="State or region"
        value={region}
        onChangeText={setRegion}
        maxLength={127}
      />
      <Field
        label="Postal code"
        value={postal}
        onChangeText={setPostal}
        maxLength={31}
      />
      <FormField label="Country">
        <SearchPicker
          label="Country"
          value={country}
          placeholder="Country"
          options={countries}
          onChange={setCountry}
        />
      </FormField>
      <Toggle
        label={
          kind === "OTHER"
            ? "Primary address"
            : `Primary ${kindWord?.toLowerCase()} address`
        }
        value={primary}
        onChange={setPrimary}
      />
      <InlineError message={failure(update.error)} />
      {address ? (
        <RemoveButton
          title="Remove this address?"
          what={address.line1}
          onConfirm={() =>
            update.mutate({ remove_address_ids: [address.address_id] })
          }
        />
      ) : null}
    </Sheet>
  );
}

export function TaxNumberSheet({
  party,
  identity,
  country: defaultCountry,
  onClose,
}: {
  party: PartyRecord;
  identity?: PartyTaxIdentity;
  country: string;
  onClose: () => void;
}): React.JSX.Element {
  const update = usePartyWrite(party, onClose);
  const [country, setCountry] = useState(
    identity?.jurisdiction ?? defaultCountry,
  );
  const [type, setType] = useState(
    identity?.identity_type ?? (defaultCountry === "IN" ? "GSTIN" : "VAT"),
  );
  const [value, setValue] = useState(identity?.identity_value ?? "");
  const [submitted, setSubmitted] = useState(false);
  const problem = value.trim() ? null : "Enter the number.";
  const duplicate =
    update.error instanceof Error &&
    update.error.message.includes("duplicate_party");
  const submit = (acknowledge: boolean) => {
    setSubmitted(true);
    if (problem) return;
    update.mutate({
      tax_identities: [
        {
          jurisdiction: country,
          identity_type: type,
          identity_value: value.trim(),
        },
      ],
      ...(acknowledge ? { acknowledge_duplicates: true } : {}),
    });
  };

  return (
    <Sheet
      open
      title={identity ? "Edit tax number" : "Add a tax number"}
      onClose={onClose}
      footer={
        <>
          {duplicate ? (
            <Button
              variant="secondary"
              loading={update.isPending}
              onPress={() => submit(true)}
            >
              Save anyway
            </Button>
          ) : null}
          <Button loading={update.isPending} onPress={() => submit(false)}>
            {identity ? "Save" : "Add"}
          </Button>
        </>
      }
    >
      {identity ? (
        <>
          <Kv label="Country" value={countryLabel(country)} />
          <Kv label="Type" value={type} />
        </>
      ) : (
        <>
          <FormField label="Country">
            <SearchPicker
              label="Country"
              value={country}
              placeholder="Country"
              options={[...COUNTRIES]}
              onChange={setCountry}
            />
          </FormField>
          <FormField label="Type">
            <SearchPicker
              label="Type"
              value={type}
              placeholder="Type"
              options={[...TAX_IDENTITY_TYPES]}
              onChange={setType}
            />
          </FormField>
        </>
      )}
      <Field
        label="Number"
        hint={identity ? undefined : "Replaces any number of this type."}
        value={value}
        onChangeText={setValue}
        autoCapitalize="characters"
        autoCorrect={false}
        maxLength={63}
        error={submitted ? problem : null}
      />
      <InlineError message={failure(update.error)} />
      {identity ? (
        <RemoveButton
          title="Remove this tax number?"
          what={identity.identity_value}
          onConfirm={() =>
            update.mutate({
              remove_tax_identities: [
                {
                  jurisdiction: identity.jurisdiction,
                  identity_type: identity.identity_type,
                },
              ],
            })
          }
        />
      ) : null}
    </Sheet>
  );
}

/** The account number is sealed by the server. It is sent once, kept nowhere
 * after that, and only its masked form ever comes back. */
export function BankSheet({
  partyId,
  onClose,
}: {
  partyId: string;
  onClose: () => void;
}): React.JSX.Element {
  const refresh = useRefreshParty();
  const attempt = useAttempt("bank-detail");
  const [label, setLabel] = useState("Main account");
  const [currency, setCurrency] = useState("INR");
  const [holder, setHolder] = useState("");
  const [number, setNumber] = useState("");
  const [routing, setRouting] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [stored, setStored] = useState<{
    secret_ref: string;
    account_display: string;
  } | null>(null);
  const errors = {
    label: label.trim() ? null : "Enter a name for this account.",
    number: stored ? null : accountNumberError(number),
    routing: routingCodeError(routing),
  };
  const show = (problem: string | null) => (submitted ? problem : null);
  // Changing anything sealed starts a new attempt.
  const sealed = (set: (v: string) => void) => (v: string) => {
    attempt.settle(undefined, "details");
    set(v);
  };

  const save = useMutation({
    meta: { success: "Bank details saved" },
    mutationFn: async () => {
      let ref = stored;
      if (!ref) {
        ref = await storeBankDetail(
          {
            account_number: stripNumber(number),
            ...(stripNumber(routing)
              ? { routing_code: stripNumber(routing) }
              : {}),
            ...(holder.trim() ? { account_holder: holder.trim() } : {}),
          },
          attempt.key("details"),
        );
        attempt.settle(undefined, "details");
        setNumber("");
        setStored(ref);
      }
      await registerBeneficiary(
        {
          party_id: partyId,
          label: label.trim(),
          currency,
          ...ref,
        },
        attempt.key("payee"),
      );
    },
    onError: (error) => {
      attempt.settle(error, "details");
      attempt.settle(error, "payee");
    },
    onSuccess: async () => {
      await refresh();
      onClose();
    },
  });
  const message = save.error instanceof Error ? save.error.message : "";
  const error = !save.error
    ? null
    : /bank_detail_vault|feature_unavailable|vault_/i.test(message)
      ? "Bank details can't be stored yet because this server has no working encryption key. Ask your administrator to set FINANCE_SECRETS_KEY."
      : stored
        ? `The bank details are stored, but the payee was not recorded. ${partyRefusal(save.error)}`
        : partyRefusal(save.error);

  return (
    <Sheet
      open
      title="Add bank details"
      onClose={onClose}
      footer={
        <Button
          loading={save.isPending}
          onPress={() => {
            setSubmitted(true);
            if (!errors.label && !errors.number && !errors.routing)
              save.mutate();
          }}
        >
          Save payee
        </Button>
      }
    >
      <Field
        label="Label"
        value={label}
        onChangeText={setLabel}
        error={show(errors.label)}
      />
      <FormField label="Currency">
        <SearchPicker
          label="Currency"
          value={currency}
          placeholder="Currency"
          options={currencyOptions(currency)}
          onChange={setCurrency}
        />
      </FormField>
      <Field
        label="Account holder"
        hint="Optional"
        value={holder}
        onChangeText={sealed(setHolder)}
        maxLength={120}
      />
      {stored ? (
        <Kv label="Account number" value={stored.account_display} />
      ) : (
        <Field
          label="Account number"
          value={number}
          onChangeText={sealed(setNumber)}
          autoCapitalize="characters"
          autoComplete="off"
          autoCorrect={false}
          spellCheck={false}
          error={show(errors.number)}
        />
      )}
      <Field
        label="Routing code"
        hint="Optional"
        value={routing}
        onChangeText={sealed(setRouting)}
        autoCapitalize="characters"
        autoCorrect={false}
        error={show(errors.routing)}
      />
      <InlineError message={error} />
    </Sheet>
  );
}

/** Merging keeps both histories: the record merged away becomes inactive and
 * no posted document is rewritten. */
export function MergeSheet({
  party,
  other,
  onClose,
  onMerged,
}: {
  party: PartyRecord;
  other: PartyDuplicate;
  onClose: () => void;
  onMerged: (keptPartyId: string) => void;
}): React.JSX.Element {
  const refresh = useRefreshParty();
  const can = useCan();
  const attempt = useAttempt("party-merge");
  const [keepThis, setKeepThis] = useState(true);
  const kept = keepThis ? party : other;
  const gone = keepThis ? other : party;
  const merge = useMutation({
    meta: { success: "Contacts merged" },
    mutationFn: () => mergeParties(gone, kept, attempt.key()),
    onSuccess: async () => {
      attempt.settle();
      await refresh();
      onClose();
      onMerged(kept.party_id);
    },
    onError: (reason) => attempt.settle(reason),
  });

  return (
    <Sheet
      open
      title="Merge records"
      onClose={onClose}
      footer={
        can("commercial.party.merge") ? (
          <Button loading={merge.isPending} onPress={() => merge.mutate()}>
            Merge
          </Button>
        ) : undefined
      }
    >
      <FormField label="Keep">
        <Choice
          title={party.display_name}
          selected={keepThis}
          onPress={() => setKeepThis(true)}
        />
        <Choice
          title={other.display_name}
          selected={!keepThis}
          onPress={() => setKeepThis(false)}
        />
      </FormField>
      <NText variant="small" color="secondary">
        {`${gone.display_name} becomes inactive and merges into ${kept.display_name}.`}
      </NText>
      <InlineError message={failure(merge.error)} />
    </Sheet>
  );
}
