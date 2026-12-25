//! GST → Returns: what has to be filed and when, for each GSTIN. The status
//! comes from the server: overdue, prepared, filed and paid are its words, never
//! worked out here.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  gstReturnsApi,
  type GstCalendarRegistration,
  type GstCalendarReturn,
  type GstFilingFrequency,
  type GstReturnStatus,
} from "@finops/api-client";
import {
  CalendarClock,
  ChevronRight,
  CircleCheck,
  CircleDashed,
  Clock,
  FileCheck,
  Landmark,
  TriangleAlert,
  type LucideIcon,
} from "@finops/ui/icons";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EmptyState,
  Field,
  InlineError,
  RadioGroup,
  RadioOption,
  SectionTitle,
  Select,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { useOpener } from "../../lib/opener";
import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { counted, LoadFailed, Loading } from "../setup/parts";
import { useMay } from "../payment-runs/parts";
import {
  dayWords,
  FORM_WORDS,
  gstinWords,
  gstKeys,
  gstMessage,
  monthsOf,
  monthWords,
  periodWords,
  returnHref,
  STATUS_WORDS,
} from "./api";

const STATUS_ICONS: Record<GstReturnStatus, LucideIcon> = {
  NOT_DUE: CircleDashed,
  DUE_SOON: Clock,
  DUE_TODAY: CalendarClock,
  OVERDUE: TriangleAlert,
  PREPARED: FileCheck,
  FILED: CircleCheck,
  SETTLED: Landmark,
};

const isDone = (entry: GstCalendarReturn) =>
  entry.status === "SETTLED" || (entry.status === "FILED" && entry.form === "GSTR1");

function detailOf(entry: GstCalendarReturn): string {
  if (entry.settlement) return `Paid ${dayWords(entry.settlement.payment_date)}`;
  if (entry.filing)
    return entry.form === "GSTR3B"
      ? `Filed ${dayWords(entry.filing.filed_on)} · payment not recorded`
      : `Filed ${dayWords(entry.filing.filed_on)}`;
  const due =
    entry.reason === "composition_scheme"
      ? "Not filed under the composition scheme"
      : entry.due_on
        ? `Due ${dayWords(entry.due_on)}`
        : "Due date not known here. Check the portal.";
  const problems = entry.latest_version?.blocking ?? 0;
  return problems > 0 ? `${due} · ${counted(problems, "problem")} to resolve` : due;
}

function ReturnRow({
  registrationId,
  entry,
}: {
  registrationId: string;
  entry: GstCalendarReturn;
}): React.JSX.Element {
  const Icon = STATUS_ICONS[entry.status];
  const late = entry.status === "OVERDUE" || entry.status === "DUE_TODAY";
  const content = (
    <>
      <span className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="text-base font-medium">
          {FORM_WORDS[entry.form]} · {periodWords(entry)}
        </span>
        <span className="text-sm text-text-2">{detailOf(entry)}</span>
      </span>
      <span
        className={`flex shrink-0 items-center gap-1 text-sm ${late ? "font-medium text-danger" : "text-text-2"}`}
      >
        <Icon aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
        {STATUS_WORDS[entry.status]}
      </span>
    </>
  );
  return (
    <li className="border-b border-border">
      {entry.reason === "composition_scheme" ? (
        <div className="flex min-h-11 items-center gap-3 py-3 text-text">{content}</div>
      ) : (
        <Link
          href={returnHref({ ...entry, registration_id: registrationId })}
          className="flex min-h-11 items-center gap-3 py-3 text-text no-underline"
        >
          {content}
          <ChevronRight aria-hidden="true" className="size-4 shrink-0 stroke-icon text-text-3" />
        </Link>
      )}
    </li>
  );
}

const LIST = "m-0 flex list-none flex-col border-t border-border p-0";

function FrequencyDialog({
  registration,
  today,
  onClose,
  onCloseFocus,
}: {
  registration: GstCalendarRegistration;
  today: string;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("tax.filing.preferences.save");
  const { version, frequency, is_default: assumed } = registration.preferences;
  const [next, setNext] = useState<GstFilingFrequency>(frequency);
  // A year back covers a workspace that starts in the middle of one.
  const starts = monthsOf(`${Number(today.slice(0, 4)) - 1}-${today.slice(5, 7)}`, 25).filter(
    // A quarterly change starts with a quarter; so does the way back.
    (month) =>
      (next === "MONTHLY" && frequency === "MONTHLY") || Number(month.slice(5, 7)) % 3 === 1,
  );
  const [from, setFrom] = useState<string | null>(null);
  const chosen = from && starts.includes(from) ? from : null;
  const [touched, setTouched] = useState(false);
  const save = useMutation({
    mutationFn: () => {
      const input = {
        registration_id: registration.registration_id,
        expected_version: version,
        frequency: next,
        effective_from: chosen!,
      };
      return attempt.hold(input, (key) => gstReturnsApi.savePreferences(input, key));
    },
    meta: { success: "Filing frequency saved" },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: gstKeys.all(tenant) });
      onClose();
    },
  });
  const submit = () => {
    setTouched(true);
    if (chosen) save.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title="How often you file"
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={save.isPending}
              disabled={next === frequency && !assumed}
              onClick={submit}
            >
              Save
            </Button>
          </>
        }
      >
        <RadioGroup
          aria-label="How often you file"
          value={next}
          onValueChange={(value) => setNext(value as GstFilingFrequency)}
          disabled={save.isPending}
        >
          <RadioOption value="MONTHLY" title="Every month" />
          <RadioOption value="QUARTERLY" title="Every quarter" description="The QRMP scheme" />
        </RadioGroup>
        <Field
          label="Starting with"
          required
          error={touched && !chosen ? "Choose the first period." : null}
        >
          {(control) => (
            <Select
              id={control.id}
              aria-describedby={control["aria-describedby"]}
              value={chosen}
              onValueChange={setFrom}
              placeholder="Choose a period"
              options={starts.map((month) => ({
                value: month,
                label:
                  next === "QUARTERLY"
                    ? periodWords({ period_start: month, period_months: 3 })
                    : monthWords(month),
              }))}
            />
          )}
        </Field>
        {save.isError ? <InlineError message={gstMessage(save.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function RegistrationReturns({
  registration,
  today,
  named,
}: {
  registration: GstCalendarRegistration;
  today: string;
  /** Several GSTINs: say which one this is. */
  named: boolean;
}): React.JSX.Element {
  const may = useMay();
  const opener = useOpener();
  const [changing, setChanging] = useState(false);
  const { frequency, is_default: assumed } = registration.preferences;
  const open = registration.returns
    .filter((entry) => !isDone(entry))
    .sort((a, b) => (a.due_on ?? "9").localeCompare(b.due_on ?? "9"));
  const done = registration.returns
    .filter(isDone)
    .sort((a, b) => b.period_start.localeCompare(a.period_start));
  const row = (entry: GstCalendarReturn) => (
    <ReturnRow
      key={`${entry.form}:${entry.period}`}
      registrationId={registration.registration_id}
      entry={entry}
    />
  );
  return (
    <section
      aria-label={named ? `Returns for ${registration.gstin}` : "Returns"}
      className="flex flex-col gap-3"
    >
      {named ? <SectionTitle icon="tax">{gstinWords(registration.gstin)}</SectionTitle> : null}
      <div className="flex items-center justify-between gap-2">
        <p className="min-w-0 text-sm text-text-2">
          {frequency === "QUARTERLY" ? "Filed every quarter" : "Filed every month"}
          {assumed ? ", until you say otherwise" : ""}
        </p>
        {may("entity:manage") ? (
          <Button
            variant="ghost"
            size="compact"
            aria-label={
              named ? `Change how often ${registration.gstin} files` : "Change how often you file"
            }
            onFocus={opener.remember}
            onClick={() => setChanging(true)}
          >
            Change
          </Button>
        ) : null}
      </div>
      {open.length > 0 ? (
        <ul aria-label="To file" className={LIST}>
          {open.map(row)}
        </ul>
      ) : (
        <p className="text-base text-text-2">Nothing to file now.</p>
      )}
      {done.length > 0 ? (
        <Disclosure summary={`Done · ${done.length}`}>
          <ul aria-label="Filed and paid" className={LIST}>
            {done.map(row)}
          </ul>
        </Disclosure>
      ) : null}
      {changing ? (
        <FrequencyDialog
          registration={registration}
          today={today}
          onClose={() => setChanging(false)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </section>
  );
}

export function ReturnsCalendar({ onSetUp }: { onSetUp: () => void }): React.JSX.Element {
  const tenant = useActiveTenant();
  const calendar = useQuery({
    queryKey: gstKeys.calendar(tenant),
    queryFn: ({ signal }) => gstReturnsApi.calendar({}, { signal }),
    staleTime: stale.feed,
  });
  if (calendar.isPending) return <Loading label="Loading returns" />;
  if (calendar.isError)
    return (
      <LoadFailed
        message={`We couldn’t load the returns. ${gstMessage(calendar.error)}`}
        onRetry={() => void calendar.refetch()}
      />
    );
  const { registrations, today } = calendar.data;
  if (registrations.length === 0)
    return (
      <EmptyState
        icon="tax"
        message="No GST registration is on."
        action={<Button onClick={onSetUp}>Set up GST</Button>}
      />
    );
  return (
    <div className="flex flex-col gap-8">
      {registrations.map((registration) => (
        <RegistrationReturns
          key={registration.registration_id}
          registration={registration}
          today={today}
          named={registrations.length > 1}
        />
      ))}
    </div>
  );
}
