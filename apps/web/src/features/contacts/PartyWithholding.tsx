//! How tax is withheld for one vendor or customer: what kind of taxpayer they
//! are, their usual section, and certificates for a lower rate. Shown only
//! where sections are set up.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "@finops/ui/icons";
import {
  DEDUCTEE_LABELS,
  formatAmount,
  indiaTaxApi,
  indiaTaxRefusal,
  ratePercent,
  type DeducteeKind,
  type PartyWithholding as Profile,
  type WithholdingCertificate,
  type WithholdingSection,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  SectionTitle,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { formatDate } from "../../lib/dates";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { useIndia } from "../india/useIndia";
import { isCalendarDate, positiveDecimalError } from "../money-out/billEntry";
import { sectionOptions } from "../suite/WithholdingSection";

const NONE = "none";
const AUTO = "auto";
const day = (iso: string) => formatDate(iso, { dateStyle: "medium" }) ?? iso;
const today = () => new Date().toISOString().slice(0, 10);

/** India's financial year of a date: `2026-27`. */
export function financialYear(date: string): string {
  const year = Number(date.slice(0, 4)) - (Number(date.slice(5, 7)) < 4 ? 1 : 0);
  return `${year}-${String((year + 1) % 100).padStart(2, "0")}`;
}

interface CertificateRow extends WithholdingCertificate {
  row: number;
}

function certificateError(c: WithholdingCertificate): string | null {
  if (!c.number.trim()) return "Enter the certificate number.";
  if (!c.section) return "Choose its section.";
  if (!/^\d{1,3}(\.\d{1,4})?$/.test(c.rate.trim())) return "Enter the rate as a number.";
  if (!isCalendarDate(c.valid_from) || !isCalendarDate(c.valid_to)) return "Enter both dates.";
  if (c.valid_to < c.valid_from) return "It ends before it starts.";
  return positiveDecimalError(c.amount_limit, "limit");
}

function CertificateFields({
  certificate,
  index,
  sections,
  touched,
  busy,
  onChange,
  onRemove,
}: {
  certificate: CertificateRow;
  index: number;
  sections: readonly WithholdingSection[];
  touched: boolean;
  busy: boolean;
  onChange: (patch: Partial<WithholdingCertificate>) => void;
  onRemove: () => void;
}): React.JSX.Element {
  const text = (
    key: "number" | "rate" | "valid_from" | "valid_to" | "amount_limit",
    label: string,
    props: React.ComponentPropsWithoutRef<"input"> = {},
  ) => (
    <Field label={label} required>
      {(control) => (
        <Input
          {...control}
          {...props}
          autoComplete="off"
          value={certificate[key]}
          disabled={busy}
          onChange={(event) => onChange({ [key]: event.target.value })}
        />
      )}
    </Field>
  );
  const problem = touched ? certificateError(certificate) : null;
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-3 border-0 border-t border-border p-0 pt-4">
      <div className="flex items-center justify-between gap-3">
        <span className="text-sm font-medium text-text">Certificate {index + 1}</span>
        <Button
          variant="ghost"
          size="icon"
          aria-label={`Remove certificate ${index + 1}`}
          disabled={busy}
          onClick={onRemove}
        >
          <X />
        </Button>
      </div>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        {text("number", "Number")}
        <Field label="Section" required>
          {(control) => (
            <Select
              id={control.id}
              value={certificate.section || null}
              onValueChange={(section) => onChange({ section })}
              options={sectionOptions(sections)}
              placeholder="Choose"
              disabled={busy}
            />
          )}
        </Field>
        {text("rate", "Rate (%)", { inputMode: "decimal", className: "tabular-nums" })}
        {text("amount_limit", "Up to (INR)", { inputMode: "decimal", className: "tabular-nums" })}
        {text("valid_from", "From", { type: "date" })}
        {text("valid_to", "To", { type: "date" })}
      </div>
      {problem ? <InlineError message={problem} /> : null}
    </fieldset>
  );
}

function ProfileDialog({
  profile,
  sections,
  onSaved,
  onClose,
}: {
  profile: Profile;
  sections: readonly WithholdingSection[];
  onSaved: () => Promise<unknown>;
  onClose: () => void;
}): React.JSX.Element {
  const [kind, setKind] = useState<string>(profile.deductee_kind_override ?? AUTO);
  const [section, setSection] = useState(profile.default_section ?? NONE);
  const [rows, setRows] = useState<CertificateRow[]>(() =>
    profile.certificates.map((c, row) => ({ ...c, row })),
  );
  const [touched, setTouched] = useState(false);
  const attempt = useAttempt("tax.withholding.party_profile.save");
  const save = useMutation({
    meta: { success: "Withholding saved" },
    mutationFn: async () => {
      const input = {
        party_id: profile.party_id,
        expected_revision: profile.revision,
        deductee_kind_override: kind === AUTO ? null : (kind as DeducteeKind),
        default_section: section === NONE ? null : section,
        certificates: rows.map((c) => ({
          number: c.number.trim(),
          section: c.section,
          rate: c.rate.trim(),
          valid_from: c.valid_from,
          valid_to: c.valid_to,
          amount_limit: c.amount_limit.trim(),
        })),
      };
      await attempt.hold(input, (key) => indiaTaxApi.savePartyWithholding(input, key));
      await onSaved();
    },
    onSuccess: onClose,
  });
  const submit = () => {
    setTouched(true);
    if (rows.every((c) => certificateError(c) === null)) save.mutate();
  };
  const busy = save.isPending;
  const deducted = sections.filter((s) => s.direction === "DEDUCT");
  return (
    <Dialog open onOpenChange={(open) => (!open && !busy ? onClose() : undefined)}>
      <DialogContent
        title="Tax withholding"
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={busy}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={busy} onClick={submit}>
              Save
            </Button>
          </>
        }
      >
        <form
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <Field label="Kind of taxpayer">
            {(control) => (
              <Select
                id={control.id}
                value={kind}
                onValueChange={setKind}
                disabled={busy}
                options={[
                  { value: AUTO, label: "From the PAN" },
                  ...Object.entries(DEDUCTEE_LABELS).map(([value, label]) => ({ value, label })),
                ]}
              />
            )}
          </Field>
          <Field label="Usual section">
            {(control) => (
              <Select
                id={control.id}
                value={section}
                onValueChange={setSection}
                disabled={busy}
                options={[{ value: NONE, label: "None" }, ...sectionOptions(deducted)]}
              />
            )}
          </Field>
          {rows.map((certificate, index) => (
            <CertificateFields
              key={certificate.row}
              certificate={certificate}
              index={index}
              sections={deducted}
              touched={touched}
              busy={busy}
              onChange={(patch) =>
                setRows((prev) =>
                  prev.map((c) => (c.row === certificate.row ? { ...c, ...patch } : c)),
                )
              }
              onRemove={() => setRows((prev) => prev.filter((c) => c.row !== certificate.row))}
            />
          ))}
          <div>
            <Button
              disabled={busy}
              onClick={() =>
                setRows((prev) => [
                  ...prev,
                  {
                    row: Math.max(-1, ...prev.map((c) => c.row)) + 1,
                    number: "",
                    section: section === NONE ? "" : section,
                    rate: "",
                    valid_from: "",
                    valid_to: "",
                    amount_limit: "",
                  },
                ])
              }
            >
              <Plus aria-hidden="true" />
              Add certificate
            </Button>
          </div>
          {save.error ? (
            <InlineError message={indiaTaxRefusal(save.error.message) ?? queryError(save.error)} />
          ) : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function PartyWithholding({ partyId }: { partyId: string }): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const { withholding } = useIndia();
  const [editing, setEditing] = useState(false);
  const key = workspaceKeys.tax(tenant);
  const sections = useQuery({
    queryKey: [...key, "withholding-sections", today()],
    queryFn: ({ signal }) => indiaTaxApi.withholdingSections(today(), { signal }),
    staleTime: stale.tax,
    enabled: withholding,
  });
  const enabled = sections.data?.enabled ?? false;
  const profile = useQuery({
    queryKey: [...key, "withholding-party", partyId],
    queryFn: ({ signal }) => indiaTaxApi.partyWithholding(partyId, { signal }),
    staleTime: stale.tax,
    enabled,
  });
  const usual = profile.data?.default_section ?? null;
  const fy = financialYear(today());
  const year = useQuery({
    queryKey: [...key, "withholding-year", partyId, usual, fy],
    queryFn: ({ signal }) =>
      indiaTaxApi.withholdingYear({ party_id: partyId, section: usual ?? "", fy }, { signal }),
    staleTime: stale.tax,
    enabled: enabled && usual !== null,
  });
  if (!enabled) return null;
  const list = sections.data?.sections ?? [];
  const data = profile.data;
  const facts: Array<[string, React.ReactNode]> = data
    ? [
        ["PAN", data.has_pan ? "On record" : "Missing: the higher rate applies"],
        [
          "Kind of taxpayer",
          data.deductee_kind
            ? `${DEDUCTEE_LABELS[data.deductee_kind]}${data.deductee_kind_source === "pan" ? ", from the PAN" : ""}`
            : "Not known",
        ],
        ["Usual section", usual ?? "None"],
        ...(year.data
          ? ([
              [`Paid in ${fy}`, formatAmount(year.data.base, "INR")],
              [`Withheld in ${fy}`, formatAmount(year.data.withheld, "INR")],
            ] as Array<[string, React.ReactNode]>)
          : []),
      ]
    : [];
  return (
    <section aria-labelledby="party-withholding" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SectionTitle id="party-withholding" icon="tax">
          Tax withholding
        </SectionTitle>
        {data ? (
          <Button size="compact" aria-label="Edit tax withholding" onClick={() => setEditing(true)}>
            Edit
          </Button>
        ) : null}
      </div>
      {profile.isPending ? (
        <Skeleton className="h-10 w-full" />
      ) : profile.error || !data ? (
        <InlineError
          message={queryError(profile.error)}
          action={
            <Button size="compact" onClick={() => void profile.refetch()}>
              Try again
            </Button>
          }
        />
      ) : (
        <>
          <dl className="flex flex-col divide-y divide-border border-y border-border">
            {facts.map(([label, value]) => (
              <div key={label} className="flex items-baseline justify-between gap-4 py-2">
                <dt className="text-sm text-text-2">{label}</dt>
                <dd className="m-0 text-right text-sm tabular-nums text-text">{value}</dd>
              </div>
            ))}
          </dl>
          {data.certificates.length > 0 ? (
            <ul aria-label="Certificates" className="flex flex-col divide-y divide-border">
              {data.certificates.map((c) => (
                <li key={`${c.number}-${c.section}`} className="flex flex-col gap-1 py-2">
                  <span className="text-sm text-text">
                    Certificate {c.number} · {c.section} at {ratePercent(c.rate)}
                  </span>
                  <span className="text-xs tabular-nums text-text-3">
                    {day(c.valid_from)} to {day(c.valid_to)} · up to{" "}
                    {formatAmount(c.amount_limit, "INR")}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
        </>
      )}
      {editing && data ? (
        <ProfileDialog
          profile={data}
          sections={list}
          onSaved={() => client.invalidateQueries({ queryKey: [...key, "withholding-party"] })}
          onClose={() => setEditing(false)}
        />
      ) : null}
    </section>
  );
}
