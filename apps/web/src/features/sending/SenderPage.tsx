//! `/app/settings/sender`: how the business appears on what customers receive:
//! its name, address and tax number, the logo, where to pay, and the address
//! replies go to. Saving makes a new version; documents already issued keep
//! what they were issued with.
//!
//! Expression: a quiet form in four groups. The one accent is Save.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  MAX_SENDER_LOGO_BYTES,
  documentsOutApi,
  type SenderLogoChange,
  type SenderProfile,
  type SenderProfileRead,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Check, Image } from "@finops/ui/icons";
import {
  Button,
  Field,
  FilePicker,
  InlineError,
  Input,
  SectionTitle,
  Textarea,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useAttempt } from "../setup/api";
import { LoadFailed, Loading } from "../setup/parts";
import { PAGE, sendingKeys, sendingRefusal } from "./api";

const TITLE = "Sender details";

type TextField =
  | "business_name"
  | "city"
  | "state"
  | "postal_code"
  | "country"
  | "phone"
  | "tax_id_label"
  | "tax_id"
  | "upi_id"
  | "reply_to_email"
  | "footer_note";
type BankField = keyof NonNullable<SenderProfile["bank"]>;

type Entry = Record<TextField, string> & { address: string; bank: Record<BankField, string> };

const BANK: ReadonlyArray<{ key: BankField; label: string }> = [
  { key: "account_name", label: "Account name" },
  { key: "account_number", label: "Account number" },
  { key: "bank_name", label: "Bank" },
  { key: "branch", label: "Branch" },
  { key: "routing_label", label: "Code type" },
  { key: "routing_code", label: "Code" },
];

function entryOf(profile: SenderProfile | null): Entry {
  const text = (key: TextField) => profile?.[key] ?? "";
  const bank = (key: BankField) => profile?.bank?.[key] ?? "";
  return {
    business_name: text("business_name"),
    address: (profile?.address_lines ?? []).join("\n"),
    city: text("city"),
    state: text("state"),
    postal_code: text("postal_code"),
    country: text("country"),
    phone: text("phone"),
    tax_id_label: text("tax_id_label"),
    tax_id: text("tax_id"),
    upi_id: text("upi_id"),
    reply_to_email: text("reply_to_email"),
    footer_note: text("footer_note"),
    bank: {
      account_name: bank("account_name"),
      account_number: bank("account_number"),
      bank_name: bank("bank_name"),
      branch: bank("branch"),
      routing_label: bank("routing_label"),
      routing_code: bank("routing_code"),
    },
  };
}

function profileOf(entry: Entry): SenderProfile {
  const { address, bank, business_name, ...rest } = entry;
  const or = (value: string): string | null => value.trim() || null;
  const fields = Object.fromEntries(
    Object.entries(rest).map(([key, value]) => [key, or(value)]),
  ) as Omit<SenderProfile, "business_name" | "address_lines" | "bank">;
  const hasBank = BANK.some(({ key }) => bank[key].trim());
  return {
    ...fields,
    country: or(entry.country)?.toUpperCase() ?? null,
    business_name: business_name.trim(),
    address_lines: address
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean),
    bank: hasBank
      ? {
          account_number: bank.account_number.trim(),
          account_name: or(bank.account_name),
          bank_name: or(bank.bank_name),
          branch: or(bank.branch),
          routing_label: or(bank.routing_label),
          routing_code: or(bank.routing_code),
        }
      : null,
  };
}

async function base64Of(file: File): Promise<string> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text);
}

function SenderForm({ read }: { read: SenderProfileRead }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("commercial.sender_profile.save");
  const [entry, setEntry] = useState(() => entryOf(read.profile));
  const [logo, setLogo] = useState<{ change: SenderLogoChange; shown: string | null }>({
    change: {},
    shown: read.logo ? `data:${read.logo.mime};base64,${read.logo.base64}` : null,
  });
  const [logoProblem, setLogoProblem] = useState<string | null>(null);
  // The version these edits started from: a save over a newer one is refused.
  const revision = useRef(read.revision);
  const save = useMutation({
    mutationFn: () => {
      const profile = profileOf(entry);
      return attempt.hold({ profile, logo: logo.change, revision: revision.current }, (key) =>
        documentsOutApi.saveSenderProfile(profile, logo.change, revision.current, key),
      );
    },
    onSuccess: async (saved) => {
      revision.current = saved.revision;
      setLogo((held) => ({ ...held, change: {} }));
      toast.success("Saved");
      await client.invalidateQueries({ queryKey: sendingKeys.sender(tenant) });
    },
  });
  const set = (over: Partial<Entry>) => setEntry((held) => ({ ...held, ...over }));

  const chooseLogo = async (file: File | undefined) => {
    if (!file) return;
    if (!/^image\/(png|jpeg)$/.test(file.type) || file.size > MAX_SENDER_LOGO_BYTES) {
      setLogoProblem("Choose a PNG or JPEG of at most 40 KB.");
      return;
    }
    setLogoProblem(null);
    const base64 = await base64Of(file);
    setLogo({
      change: { logo_base64: base64 },
      shown: `data:${file.type};base64,${base64}`,
    });
  };

  const input = (
    key: TextField,
    label: string,
    more: React.ComponentPropsWithoutRef<"input"> = {},
  ) => (
    <Field label={label}>
      {({ id, invalid, ...aria }) => (
        <Input
          {...aria}
          {...more}
          id={id}
          invalid={invalid}
          value={entry[key]}
          disabled={save.isPending}
          onChange={(event) => set({ [key]: event.target.value })}
        />
      )}
    </Field>
  );
  const grid = "grid gap-4 sm:grid-cols-2";
  const missing = !entry.business_name.trim();
  const bankIncomplete =
    BANK.some(({ key }) => entry.bank[key].trim()) && !entry.bank.account_number.trim();

  return (
    <div className={PAGE}>
      <PageHeader
        title={TITLE}
        actions={
          <HeaderAction
            icon={Check}
            label="Save"
            primary
            disabled={missing || bankIncomplete || save.isPending}
            onClick={() => save.mutate()}
          />
        }
      />
      {save.isError ? (
        <InlineError
          message={sendingRefusal(save.error, "The details could not be saved. Try again.")}
        />
      ) : null}
      <section aria-label="Business" className="flex flex-col gap-4">
        <SectionTitle icon="workspace">Business</SectionTitle>
        <div className="flex flex-wrap items-center gap-3">
          {logo.shown ? (
            <img src={logo.shown} alt="Logo" className="h-12 w-auto max-w-full object-contain" />
          ) : null}
          <FilePicker
            label={logo.shown ? "Change logo" : "Add a logo"}
            icon={Image}
            accept="image/png,image/jpeg"
            disabled={save.isPending}
            onFiles={(files) => void chooseLogo(files[0])}
          />
          {logo.shown ? (
            <Button
              variant="ghost"
              disabled={save.isPending}
              onClick={() => setLogo({ change: { remove_logo: true }, shown: null })}
            >
              Remove logo
            </Button>
          ) : null}
        </div>
        {logoProblem ? <InlineError message={logoProblem} /> : null}
        <div className={grid}>
          {input("business_name", "Business name", {
            autoComplete: "organization",
            maxLength: 120,
          })}
          {input("phone", "Phone", { type: "tel", autoComplete: "tel", maxLength: 40 })}
          {input("tax_id_label", "Tax number type", { placeholder: "GSTIN", maxLength: 20 })}
          {input("tax_id", "Tax number", { maxLength: 40 })}
        </div>
      </section>
      <section aria-label="Address" className="flex flex-col gap-4">
        <SectionTitle icon="home">Address</SectionTitle>
        <Field label="Street">
          {({ id, invalid, ...aria }) => (
            <Textarea
              {...aria}
              id={id}
              invalid={invalid}
              rows={2}
              value={entry.address}
              disabled={save.isPending}
              onChange={(event) => set({ address: event.target.value })}
            />
          )}
        </Field>
        <div className={grid}>
          {input("city", "City", { maxLength: 80 })}
          {input("state", "State", { maxLength: 80 })}
          {input("postal_code", "Postal code", { maxLength: 20 })}
          {input("country", "Country", { placeholder: "IN", maxLength: 2 })}
        </div>
      </section>
      <section aria-label="Getting paid" className="flex flex-col gap-4">
        <SectionTitle icon="payments">Getting paid</SectionTitle>
        <div className={grid}>
          {input("upi_id", "UPI ID", { placeholder: "name@handle", maxLength: 100 })}
          {BANK.map(({ key, label }) => (
            <Field
              key={key}
              label={label}
              error={
                key === "account_number" && bankIncomplete ? "Enter the account number." : null
              }
            >
              {({ id, invalid, ...aria }) => (
                <Input
                  {...aria}
                  id={id}
                  invalid={invalid}
                  value={entry.bank[key]}
                  placeholder={key === "routing_label" ? "IFSC" : undefined}
                  autoComplete="off"
                  disabled={save.isPending}
                  onChange={(event) => set({ bank: { ...entry.bank, [key]: event.target.value } })}
                />
              )}
            </Field>
          ))}
        </div>
      </section>
      <section aria-label="Emails" className="flex flex-col gap-4">
        <SectionTitle icon="mail">Emails</SectionTitle>
        <div className={grid}>
          {input("reply_to_email", "Replies go to", { type: "email", maxLength: 254 })}
          {input("footer_note", "Note at the bottom", { maxLength: 500 })}
        </div>
      </section>
    </div>
  );
}

export function SenderPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const sender = useQuery({
    queryKey: sendingKeys.sender(tenant),
    queryFn: ({ signal }) => documentsOutApi.senderProfile({ signal }),
  });
  if (sender.data) return <SenderForm key={sender.data.revision} read={sender.data} />;
  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      {sender.isError ? (
        <LoadFailed
          message="We couldn’t load the sender details."
          onRetry={() => void sender.refetch()}
        />
      ) : (
        <Loading label="Loading sender details" />
      )}
    </div>
  );
}
