//! India's part of Tax setup, for a workspace with an active GST registration:
//! the scheme (regular or composition) with what composition owes, the business
//! details printed on portal files, GST's unit codes, and the sections for tax
//! withheld or collected.

import { Fragment, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  COMPOSITION_LABELS,
  GST_STATES,
  formatAmount,
  indiaTaxApi,
  indiaTaxRefusal,
  ratePercent,
  schemeWords,
  type CompositionCategory,
  type GstScheme,
  type SellerDetails,
  type TaxRegistration,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  RadioGroup,
  RadioOption,
  Select,
  Skeleton,
  Switch,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { formatDate } from "../../lib/dates";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { useIndia } from "../india/useIndia";
import { isCalendarDate } from "../money-out/billEntry";
import { SetupGroup } from "./SetupGroup";

const today = () => new Date().toISOString().slice(0, 10);
const inWords = (error: unknown) =>
  indiaTaxRefusal(error instanceof Error ? error.message : null) ?? queryError(error);

function Waiting({ label }: { label: string }): React.JSX.Element {
  return (
    <div role="status" aria-label={label} className="flex flex-col gap-2">
      <Skeleton className="h-6 w-full" />
      <Skeleton className="h-6 w-full" />
    </div>
  );
}

function Failed({ error, retry }: { error: unknown; retry: () => void }): React.JSX.Element {
  return (
    <InlineError
      message={inWords(error)}
      action={
        <Button size="compact" onClick={retry}>
          Try again
        </Button>
      }
    />
  );
}

/** Cancel and Save around a form, with its refusal in words. */
function FormDialog({
  title,
  success,
  ready,
  save,
  onClose,
  children,
}: {
  title: string;
  success: string;
  ready: boolean;
  save: () => Promise<void>;
  onClose: () => void;
  children: (state: { touched: boolean; busy: boolean }) => React.ReactNode;
}): React.JSX.Element {
  const [touched, setTouched] = useState(false);
  const saving = useMutation({ meta: { success }, mutationFn: save, onSuccess: onClose });
  const submit = () => {
    setTouched(true);
    if (ready) saving.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => (!open && !saving.isPending ? onClose() : undefined)}>
      <DialogContent
        title={title}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={saving.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={saving.isPending} onClick={submit}>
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
          {children({ touched, busy: saving.isPending })}
          {saving.error ? <InlineError message={inWords(saving.error)} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// the scheme
// ---------------------------------------------------------------------------

function SchemeDialog({
  registrationId,
  scheme,
  category,
  onSaved,
  onClose,
}: {
  registrationId: string;
  scheme: GstScheme;
  category: CompositionCategory | null;
  onSaved: () => Promise<unknown>;
  onClose: () => void;
}): React.JSX.Element {
  const [next, setNext] = useState<GstScheme>(scheme === "REGULAR" ? "COMPOSITION" : "REGULAR");
  const [kind, setKind] = useState<CompositionCategory | null>(category);
  const [from, setFrom] = useState(today);
  const attempt = useAttempt("tax.registration.set_scheme");
  const composition = next === "COMPOSITION";
  return (
    <FormDialog
      title="Change GST scheme"
      success="GST scheme saved"
      ready={isCalendarDate(from) && (!composition || kind !== null)}
      save={async () => {
        const input = {
          registration_id: registrationId,
          scheme: next,
          composition_category: composition ? kind : null,
          effective_from: from,
        };
        await attempt.hold(input, (key) => indiaTaxApi.setScheme(input, key));
        await onSaved();
      }}
      onClose={onClose}
    >
      {({ touched, busy }) => (
        <>
          <RadioGroup
            aria-label="Scheme"
            value={next}
            onValueChange={(value) => setNext(value as GstScheme)}
            disabled={busy}
          >
            <RadioOption value="REGULAR" title="Regular" />
            <RadioOption
              value="COMPOSITION"
              title="Composition"
              description="No GST on invoices, no credit on purchases"
            />
          </RadioGroup>
          {composition ? (
            <Field
              label="Kind of business"
              required
              error={touched && !kind ? "Choose the kind of business." : null}
            >
              {(control) => (
                <Select
                  id={control.id}
                  aria-describedby={control["aria-describedby"]}
                  invalid={control.invalid}
                  value={kind}
                  onValueChange={(value) => setKind(value as CompositionCategory)}
                  options={Object.entries(COMPOSITION_LABELS).map(([value, label]) => ({
                    value,
                    label,
                  }))}
                  placeholder="Choose one"
                  disabled={busy}
                />
              )}
            </Field>
          ) : null}
          <Field
            label="From"
            required
            error={touched && !isCalendarDate(from) ? "Enter a valid date." : null}
          >
            {(control) => (
              <Input
                {...control}
                type="date"
                value={from}
                disabled={busy}
                onChange={(event) => setFrom(event.target.value)}
              />
            )}
          </Field>
        </>
      )}
    </FormDialog>
  );
}

/** `2026-Q4` and the quarters before it. */
export function recentQuarters(date: string, count = 6): string[] {
  let year = Number(date.slice(0, 4));
  let quarter = Math.floor((Number(date.slice(5, 7)) - 1) / 3) + 1;
  const out: string[] = [];
  for (let i = 0; i < count; i++) {
    out.push(`${year}-Q${quarter}`);
    quarter -= 1;
    if (quarter === 0) {
      quarter = 4;
      year -= 1;
    }
  }
  return out;
}

const QUARTER_WORDS = ["Jan to Mar", "Apr to Jun", "Jul to Sep", "Oct to Dec"];
export function quarterLabel(quarter: string): string {
  const [year, q] = quarter.split("-Q");
  return `${QUARTER_WORDS[Number(q) - 1] ?? quarter} ${year}`;
}

function Liability({
  tenant,
  registrationId,
}: {
  tenant: string;
  registrationId: string;
}): React.JSX.Element {
  const [quarter, setQuarter] = useState(() => recentQuarters(today())[0]!);
  const query = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "composition-liability", registrationId, quarter],
    queryFn: ({ signal }) => indiaTaxApi.compositionLiability(registrationId, quarter, { signal }),
    staleTime: stale.tax,
  });
  return (
    <div className="flex flex-col gap-3">
      <Field label="Composition tax for">
        {(control) => (
          <Select
            id={control.id}
            value={quarter}
            onValueChange={setQuarter}
            options={recentQuarters(today()).map((value) => ({
              value,
              label: quarterLabel(value),
            }))}
          />
        )}
      </Field>
      {query.isPending ? (
        <Waiting label="Working out the tax" />
      ) : query.error ? (
        <Failed error={query.error} retry={() => void query.refetch()} />
      ) : (
        <>
          <dl className="flex flex-col divide-y divide-border border-y border-border">
            {query.data.categories.map((c) => (
              <div key={c.category} className="flex items-baseline justify-between gap-4 py-2">
                <dt className="text-sm text-text-2">
                  {COMPOSITION_LABELS[c.category]} · {ratePercent(c.rate)} of{" "}
                  {formatAmount(c.turnover, "INR")}
                </dt>
                <dd className="m-0 whitespace-nowrap text-sm tabular-nums text-text">
                  {formatAmount(c.tax, "INR")}
                </dd>
              </div>
            ))}
            <div className="flex items-baseline justify-between gap-4 py-2">
              <dt className="text-base font-medium text-text">Tax to pay</dt>
              <dd className="m-0 whitespace-nowrap text-base font-medium tabular-nums text-text">
                {formatAmount(query.data.total_tax, "INR")}
              </dd>
            </div>
          </dl>
          {query.data.foreign_currency_documents > 0 ? (
            <p className="text-sm text-text-2">
              {query.data.foreign_currency_documents} foreign currency{" "}
              {query.data.foreign_currency_documents === 1 ? "document" : "documents"} not counted
            </p>
          ) : null}
          {query.data.approximate ? (
            <p className="text-sm text-text-2">Rate not checked against current law</p>
          ) : null}
        </>
      )}
    </div>
  );
}

function SchemeGroup({
  tenant,
  registration,
  named,
  canConfigure,
}: {
  tenant: string;
  registration: TaxRegistration;
  /** Its GSTIN, when the workspace has several. */
  named: string | null;
  canConfigure: boolean;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [changing, setChanging] = useState(false);
  const query = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "scheme", registration.id],
    queryFn: ({ signal }) => indiaTaxApi.registrationScheme(registration.id, today(), { signal }),
    staleTime: stale.tax,
  });
  const data = query.data;
  const everComposition =
    data?.scheme === "COMPOSITION" || data?.events.some((e) => e.scheme === "COMPOSITION");
  return (
    <SetupGroup
      icon="tax"
      title={named ? `GST scheme · ${named}` : "GST scheme"}
      summary={
        query.isPending
          ? "Loading…"
          : data
            ? schemeWords(data.scheme, data.composition_category)
            : "Could not load"
      }
      open={open}
      onToggle={() => setOpen((value) => !value)}
    >
      {query.isPending ? (
        <Waiting label="Loading the scheme" />
      ) : !data ? (
        <Failed error={query.error} retry={() => void query.refetch()} />
      ) : (
        <div className="flex flex-col gap-6">
          {data.events.length > 0 ? (
            <ul aria-label="Scheme history" className="flex flex-col divide-y divide-border">
              {[...data.events]
                .sort((a, b) => b.seq - a.seq)
                .map((event) => (
                  <li key={event.seq} className="flex items-baseline justify-between gap-4 py-2">
                    <span className="text-sm text-text">
                      {schemeWords(event.scheme, event.composition_category)}
                    </span>
                    <span className="text-sm text-text-2">
                      From{" "}
                      {formatDate(event.effective_from, { dateStyle: "medium" }) ??
                        event.effective_from}
                    </span>
                  </li>
                ))}
            </ul>
          ) : null}
          {everComposition ? <Liability tenant={tenant} registrationId={registration.id} /> : null}
          {canConfigure ? (
            <div>
              <Button onClick={() => setChanging(true)}>Change scheme</Button>
            </div>
          ) : null}
          {changing ? (
            <SchemeDialog
              registrationId={registration.id}
              scheme={data.scheme}
              category={data.composition_category}
              onSaved={() => query.refetch()}
              onClose={() => setChanging(false)}
            />
          ) : null}
        </div>
      )}
    </SetupGroup>
  );
}

// ---------------------------------------------------------------------------
// the business's details on portal files
// ---------------------------------------------------------------------------

type DetailsForm = Omit<SellerDetails, "detail_id" | "revision" | "registration_id">;

function detailsErrors(form: DetailsForm) {
  const needed = (value: string, max: number, what: string) =>
    value.trim() ? (value.trim().length > max ? `Use ${max} characters or fewer.` : null) : what;
  return {
    legal_name: needed(form.legal_name, 100, "Enter the legal name."),
    address1: needed(form.address1, 100, "Enter the address."),
    place: needed(form.place, 50, "Enter the city or town."),
    pincode: /^[1-9]\d{5}$/.test(form.pincode.trim()) ? null : "Enter the six-digit PIN code.",
    phone:
      !form.phone?.trim() || /^\d{6,12}$/.test(form.phone.trim()) ? null : "Use 6 to 12 digits.",
    email:
      !form.email?.trim() || /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(form.email.trim())
        ? null
        : "Enter a valid email address.",
  };
}

function DetailsDialog({
  registration,
  details,
  onSaved,
  onClose,
}: {
  registration: TaxRegistration;
  details: SellerDetails | null;
  onSaved: () => Promise<unknown>;
  onClose: () => void;
}): React.JSX.Element {
  const [form, setForm] = useState<DetailsForm>({
    legal_name: details?.legal_name ?? "",
    trade_name: details?.trade_name ?? "",
    address1: details?.address1 ?? "",
    address2: details?.address2 ?? "",
    place: details?.place ?? "",
    pincode: details?.pincode ?? "",
    // The first two digits of a GSTIN are its state, and nothing else is allowed.
    state_code: registration.registration_number.slice(0, 2),
    phone: details?.phone ?? "",
    email: details?.email ?? "",
    einvoice_applicable: details?.einvoice_applicable ?? false,
  });
  const attempt = useAttempt("tax.registration.save_details");
  const errors = detailsErrors(form);
  const set = (patch: Partial<DetailsForm>) => setForm((prev) => ({ ...prev, ...patch }));
  const state = GST_STATES.find((s) => s.code === form.state_code)?.name ?? form.state_code;
  const text = (
    key: "legal_name" | "trade_name" | "address1" | "address2" | "place" | "phone" | "email",
    label: string,
    touched: boolean,
    busy: boolean,
    required = false,
  ) => (
    <Field
      label={label}
      required={required}
      error={touched && key in errors ? errors[key as keyof typeof errors] : null}
    >
      {(control) => (
        <Input
          {...control}
          autoComplete="off"
          inputMode={key === "phone" ? "numeric" : undefined}
          value={form[key] ?? ""}
          disabled={busy}
          onChange={(event) => set({ [key]: event.target.value })}
        />
      )}
    </Field>
  );
  return (
    <FormDialog
      title="Business details"
      success="Business details saved"
      ready={Object.values(errors).every((error) => error === null)}
      save={async () => {
        const optional = (value: string | null) => value?.trim() || null;
        const input = {
          registration_id: registration.id,
          expected_revision: details?.revision ?? 0,
          legal_name: form.legal_name.trim(),
          trade_name: optional(form.trade_name),
          address1: form.address1.trim(),
          address2: optional(form.address2),
          place: form.place.trim(),
          pincode: form.pincode.trim(),
          state_code: form.state_code,
          phone: optional(form.phone),
          email: optional(form.email),
          einvoice_applicable: form.einvoice_applicable,
        };
        await attempt.hold(input, (key) => indiaTaxApi.saveSellerDetails(input, key));
        await onSaved();
      }}
      onClose={onClose}
    >
      {({ touched, busy }) => (
        <>
          {text("legal_name", "Legal name", touched, busy, true)}
          {text("trade_name", "Trade name", touched, busy)}
          {text("address1", "Address", touched, busy, true)}
          {text("address2", "Address, second line", touched, busy)}
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            {text("place", "City or town", touched, busy, true)}
            <Field label="PIN code" required error={touched ? errors.pincode : null}>
              {(control) => (
                <Input
                  {...control}
                  inputMode="numeric"
                  maxLength={6}
                  className="tabular-nums"
                  value={form.pincode}
                  disabled={busy}
                  onChange={(event) => set({ pincode: event.target.value })}
                />
              )}
            </Field>
            {text("phone", "Phone", touched, busy)}
            {text("email", "Email", touched, busy)}
          </div>
          <p className="text-sm text-text-2">State: {state}, from the GSTIN</p>
          <label className="flex min-h-11 items-center justify-between gap-3 text-sm text-text">
            E-invoicing applies to this business
            <Switch
              checked={form.einvoice_applicable}
              disabled={busy}
              onCheckedChange={(checked) => set({ einvoice_applicable: checked })}
            />
          </label>
        </>
      )}
    </FormDialog>
  );
}

function DetailsGroup({
  tenant,
  registration,
  named,
}: {
  tenant: string;
  registration: TaxRegistration;
  /** Its GSTIN, when the workspace has several. */
  named: string | null;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  const query = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "seller-details", registration.id],
    queryFn: ({ signal }) => indiaTaxApi.sellerDetails(registration.id, { signal }),
    staleTime: stale.tax,
  });
  const details = query.data?.details ?? null;
  return (
    <SetupGroup
      icon="workspace"
      title={named ? `Business details · ${named}` : "Business details for e-invoices"}
      summary={
        query.isPending
          ? "Loading…"
          : query.error
            ? "Could not load"
            : details
              ? `${details.legal_name} · E-invoicing ${details.einvoice_applicable ? "applies" : "does not apply"}`
              : "Not filled in"
      }
      open={open}
      onToggle={() => setOpen((value) => !value)}
    >
      {query.isPending ? (
        <Waiting label="Loading the business details" />
      ) : query.error ? (
        <Failed error={query.error} retry={() => void query.refetch()} />
      ) : (
        <div className="flex flex-col gap-4">
          {details ? (
            <address className="m-0 text-sm not-italic text-text">
              <span className="font-medium">{details.legal_name}</span>
              {details.trade_name ? <br /> : null}
              {details.trade_name}
              <br />
              {[details.address1, details.address2].filter(Boolean).join(", ")}
              <br />
              {details.place} {details.pincode}
              {[details.phone, details.email].some(Boolean) ? <br /> : null}
              {[details.phone, details.email].filter(Boolean).join(" · ")}
            </address>
          ) : null}
          {query.data.can_configure ? (
            <div>
              <Button variant={details ? "secondary" : "primary"} onClick={() => setEditing(true)}>
                {details ? "Edit" : "Add details"}
              </Button>
            </div>
          ) : null}
          {editing ? (
            <DetailsDialog
              registration={registration}
              details={details}
              onSaved={() => query.refetch()}
              onClose={() => setEditing(false)}
            />
          ) : null}
        </div>
      )}
    </SetupGroup>
  );
}

// ---------------------------------------------------------------------------
// units
// ---------------------------------------------------------------------------

const NO_CODE = "none";

function UnitsGroup({ tenant }: { tenant: string }): React.JSX.Element | null {
  const client = useQueryClient();
  const [open, setOpen] = useState(false);
  const key = [...workspaceKeys.tax(tenant), "gst-units"];
  const query = useQuery({
    queryKey: key,
    queryFn: ({ signal }) => indiaTaxApi.units({ signal }),
    staleTime: stale.tax,
  });
  const attempt = useAttempt("commercial.uom.set_gst_uqc");
  const save = useMutation({
    meta: { success: "Unit saved" },
    mutationFn: async (input: {
      uom_code: string;
      expected_version: number;
      gst_uqc: string | null;
    }) => {
      await attempt.hold(input, (k) => indiaTaxApi.setUnitCode(input, k));
      await client.invalidateQueries({ queryKey: key });
    },
  });
  const units = query.data?.units ?? [];
  if (query.data && units.length === 0) return null;
  const missing = units.filter((u) => !u.gst_uqc).length;
  return (
    <SetupGroup
      icon="package"
      title="GST units"
      summary={
        query.isPending
          ? "Loading…"
          : query.error
            ? "Could not load"
            : missing
              ? `${missing} without a GST code`
              : `${units.length} set`
      }
      open={open}
      onToggle={() => setOpen((value) => !value)}
    >
      {query.isPending ? (
        <Waiting label="Loading units" />
      ) : query.error ? (
        <Failed error={query.error} retry={() => void query.refetch()} />
      ) : (
        <div className="flex flex-col gap-3">
          <ul className="flex flex-col divide-y divide-border">
            {units.map((unit) => (
              <li
                key={unit.uom_code}
                className="flex flex-wrap items-center justify-between gap-3 py-2"
              >
                <span className="text-sm text-text">
                  {unit.uom_code}
                  {unit.label && unit.label !== unit.uom_code ? (
                    <span className="text-text-3"> · {unit.label}</span>
                  ) : null}
                </span>
                <div className="w-full sm:w-1/2">
                  <Select
                    aria-label={`GST code for ${unit.uom_code}`}
                    value={unit.gst_uqc ?? NO_CODE}
                    disabled={save.isPending}
                    onValueChange={(next) =>
                      save.mutate({
                        uom_code: unit.uom_code,
                        expected_version: unit.row_version,
                        gst_uqc: next === NO_CODE ? null : next,
                      })
                    }
                    options={[
                      { value: NO_CODE, label: "Not set" },
                      ...query.data.codes.map((c) => ({
                        value: c.code,
                        label: `${c.code} · ${c.name}`,
                      })),
                    ]}
                  />
                </div>
              </li>
            ))}
          </ul>
          {save.error ? <InlineError message={inWords(save.error)} /> : null}
        </div>
      )}
    </SetupGroup>
  );
}

// ---------------------------------------------------------------------------
// tax withheld and collected
// ---------------------------------------------------------------------------

function SectionsGroup({ tenant }: { tenant: string }): React.JSX.Element | null {
  const [open, setOpen] = useState(false);
  const query = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "withholding-sections", today()],
    queryFn: ({ signal }) => indiaTaxApi.withholdingSections(today(), { signal }),
    staleTime: stale.tax,
  });
  if (!query.data?.enabled) return null;
  const { sections, approximate } = query.data;
  return (
    <SetupGroup
      icon="money"
      title="Tax withheld and collected"
      summary={`${sections.length} ${sections.length === 1 ? "section" : "sections"}${approximate ? " · Rates not checked against current law" : ""}`}
      open={open}
      onToggle={() => setOpen((value) => !value)}
    >
      <ul className="flex flex-col divide-y divide-border">
        {sections.map((section) => (
          <li key={section.section} className="flex flex-col gap-1 py-3">
            <span className="text-sm font-medium text-text">
              {section.section} · {section.name}
            </span>
            <span className="text-sm tabular-nums text-text-2">
              {section.direction === "DEDUCT" ? "Withheld" : "Collected"} at{" "}
              {[...new Set(section.rates.map((r) => ratePercent(r.rate)))].join(" or ")} ·{" "}
              {ratePercent(section.no_pan_rate)} with no PAN
            </span>
            {section.threshold_single || section.threshold_aggregate ? (
              <span className="text-sm tabular-nums text-text-2">
                {[
                  section.threshold_single
                    ? `Above ${formatAmount(section.threshold_single, "INR")} each`
                    : null,
                  section.threshold_aggregate
                    ? `Above ${formatAmount(section.threshold_aggregate, "INR")} a year`
                    : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
            ) : null}
          </li>
        ))}
      </ul>
    </SetupGroup>
  );
}

export function IndiaSetup({
  tenant,
  canConfigure,
}: {
  tenant: string;
  canConfigure: boolean;
}): React.JSX.Element | null {
  const india = useIndia();
  if (!india.visible) return null;
  return (
    <>
      {india.gstins.map((registration) => {
        // Named only when there is more than one to tell apart.
        const named = india.gstins.length > 1 ? registration.registration_number : null;
        return (
          <Fragment key={registration.id}>
            <SchemeGroup
              tenant={tenant}
              registration={registration}
              named={named}
              canConfigure={canConfigure}
            />
            <DetailsGroup tenant={tenant} registration={registration} named={named} />
          </Fragment>
        );
      })}
      {india.gst ? <UnitsGroup tenant={tenant} /> : null}
      {india.withholding ? <SectionsGroup tenant={tenant} /> : null}
    </>
  );
}
