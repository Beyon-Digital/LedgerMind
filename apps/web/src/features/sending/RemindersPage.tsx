//! `/app/sales/reminders`: when unpaid invoices are chased, and whether they
//! are. The schedule is up to six emails around the due date; nothing is sent
//! until a person turns it on. Below it, what the next run would do and why it
//! would leave an invoice alone.
//!
//! Expression: a quiet form and a list. On or off is the one state that
//! matters, so it leads, in words.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  documentsOutApi,
  documentsOutReason,
  formatAmount,
  type DunningPolicy,
  type DunningPolicyRead,
  type ReminderTone,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Building2, Check, Plus, X } from "@finops/ui/icons";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  Field,
  InlineError,
  Input,
  SectionTitle,
  Select,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useAttempt } from "../setup/api";
import { badAmount, plainAmount } from "../setup/openingModel";
import { LoadFailed, Loading, counted } from "../setup/parts";
import { PAGE, SENDER_HREF, TONE_WORDS, offsetWords, sendingKeys, sendingRefusal } from "./api";

const TITLE = "Reminders";
const MAX_STAGES = 6;
const TONES = (Object.keys(TONE_WORDS) as ReminderTone[]).map((value) => ({
  value,
  label: TONE_WORDS[value],
}));
const SIDES = [
  { value: "before", label: "before it is due" },
  { value: "after", label: "after it is due" },
];
const HOURS = Array.from({ length: 24 }, (_, hour) => ({
  value: String(hour),
  label: `${String(hour).padStart(2, "0")}:00`,
}));

interface StageEntry {
  key: number;
  days: string;
  side: string;
  tone: ReminderTone;
}

let made = 0;
const stageOf = (offset: number, tone: ReminderTone): StageEntry => ({
  key: (made += 1),
  days: String(Math.abs(offset)),
  side: offset < 0 ? "before" : "after",
  tone,
});

const offsetOf = (stage: StageEntry): number | null => {
  if (!/^\d{1,3}$/.test(stage.days.trim())) return null;
  const days = Number(stage.days);
  // Not `-0`: the due date itself is neither before nor after.
  return stage.side === "before" && days > 0 ? -days : days;
};

/** The schedule as it is sent, earliest first; `null` with the reason when a
 * person has something to fix. */
export function scheduleOf(
  stages: readonly StageEntry[],
  minimum: string,
  hour: string,
): { policy: DunningPolicy } | { problem: string } {
  const read = stages.map((stage) => ({ offset_days: offsetOf(stage), tone: stage.tone }));
  if (read.some(({ offset_days: days }) => days === null || days < -60 || days > 365)) {
    return { problem: "Use whole days, up to 60 before and 365 after." };
  }
  const sorted = read
    .map((stage) => ({ ...stage, offset_days: stage.offset_days ?? 0 }))
    .sort((a, b) => a.offset_days - b.offset_days);
  if (new Set(sorted.map((stage) => stage.offset_days)).size < sorted.length) {
    return { problem: "Two reminders fall on the same day." };
  }
  if (badAmount(minimum)) return { problem: "Enter the smallest amount as a number." };
  return {
    policy: {
      stages: sorted,
      minimum_open_amount: plainAmount(minimum) || "0",
      send_hour: Number(hour),
    },
  };
}

function Upcoming({ on }: { on: boolean }): React.JSX.Element {
  const tenant = useActiveTenant();
  const { compact } = useViewport();
  const preview = useQuery({
    queryKey: sendingKeys.upcoming(tenant),
    staleTime: 0,
    queryFn: ({ signal }) => documentsOutApi.previewDunning({ signal }),
  });
  const body = preview.isPending ? (
    <Loading label="Loading what is next" />
  ) : preview.isError ? (
    <LoadFailed
      message="We couldn’t work out what is next."
      onRetry={() => void preview.refetch()}
    />
  ) : preview.data.items.length === 0 ? (
    <EmptyState icon="bell" message="Nothing to chase today." />
  ) : (
    <>
      <Table aria-label="Next reminders">
        <TableHeader>
          <TableRow>
            <TableHead>Invoice</TableHead>
            {compact ? null : <TableHead>Due</TableHead>}
            <TableHead numeric>Owed</TableHead>
            {compact ? null : <TableHead>Reminder</TableHead>}
          </TableRow>
        </TableHeader>
        <TableBody>
          {preview.data.items.map((item) => {
            const outcome = item.send ? (
              <Badge>{`${TONE_WORDS[item.send.tone]} · ${offsetWords(item.send.offset_days)}`}</Badge>
            ) : (
              <span className="text-text-2">{documentsOutReason(item.skip_reason)}</span>
            );
            const due = formatDate(item.due_date, { dateStyle: "medium" }) ?? item.due_date;
            return (
              <TableRow key={item.open_item_id}>
                <TableCell>
                  <div className="flex flex-col items-start gap-1">
                    <Link
                      href={`/app/money/invoices/${encodeURIComponent(item.header_id)}`}
                      className="py-1 font-medium"
                    >
                      {item.document_number}
                    </Link>
                    <span className="text-text-2">{item.party_name}</span>
                    {compact ? (
                      <>
                        <span className="text-xs text-text-2">{`Due ${due}`}</span>
                        {outcome}
                      </>
                    ) : null}
                  </div>
                </TableCell>
                {compact ? null : <TableCell>{due}</TableCell>}
                <TableCell numeric>{formatAmount(item.open_amount, item.currency)}</TableCell>
                {compact ? null : <TableCell>{outcome}</TableCell>}
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
      {preview.data.has_more ? (
        <p className="m-0 text-sm text-text-2">{`First ${preview.data.items.length} shown`}</p>
      ) : null}
    </>
  );
  return (
    <section aria-label="Next" className="flex flex-col gap-3">
      <SectionTitle icon="bell">{on ? "Next" : "Would be next"}</SectionTitle>
      {body}
    </section>
  );
}

function Schedule({ read }: { read: DunningPolicyRead }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const currency = useBaseCurrency();
  const opener = useOpener();
  const saveAttempt = useAttempt("receivables.dunning.policy.save");
  const switchAttempt = useAttempt("receivables.dunning.policy.switch");
  const start = read.policy ?? read.suggested;
  const [stages, setStages] = useState(() =>
    start.stages.map((stage) => stageOf(stage.offset_days, stage.tone)),
  );
  const [minimum, setMinimum] = useState(
    start.minimum_open_amount.replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, ""),
  );
  const [hour, setHour] = useState(String(start.send_hour));
  const [confirming, setConfirming] = useState(false);
  const checked = scheduleOf(stages, minimum, hour);
  const refresh = async () => {
    await client.invalidateQueries({ queryKey: sendingKeys.policy(tenant) });
    void client.invalidateQueries({ queryKey: sendingKeys.upcoming(tenant) });
  };
  const save = useMutation({
    mutationFn: (policy: DunningPolicy) =>
      saveAttempt.hold({ policy, revision: read.revision }, (key) =>
        documentsOutApi.saveDunningPolicy(policy, read.revision, key),
      ),
    onSuccess: async () => {
      toast.success("Schedule saved");
      await refresh();
    },
  });
  const turn = useMutation({
    mutationFn: (on: boolean) =>
      switchAttempt.hold(on, (key) => documentsOutApi.setDunningActive(on, key)),
    onSuccess: async (_done, on) => {
      setConfirming(false);
      toast.success(on ? "Reminders are on" : "Reminders are off");
      await refresh();
    },
  });
  const patch = (key: number, over: Partial<StageEntry>) =>
    setStages((held) => held.map((stage) => (stage.key === key ? { ...stage, ...over } : stage)));
  const saved = read.revision > 0;
  const busy = save.isPending || turn.isPending;

  return (
    <div className={PAGE}>
      <PageHeader
        title={TITLE}
        actions={
          <>
            <HeaderAction icon={Building2} label="Sender details" href={SENDER_HREF} />
            <HeaderAction
              icon={Check}
              label="Save schedule"
              primary
              disabled={busy || "problem" in checked}
              onClick={() => "policy" in checked && save.mutate(checked.policy)}
            />
          </>
        }
      />
      <div className="flex items-center gap-3">
        <Switch
          aria-label="Automatic reminders"
          checked={read.active}
          disabled={busy || !saved || (read.unavailable_reason !== null && !read.active)}
          onCheckedChange={(on) => {
            turn.reset();
            if (!on) {
              turn.mutate(false);
              return;
            }
            opener.remember();
            setConfirming(true);
          }}
        />
        <span className="text-base font-medium text-text">
          {read.active ? "Automatic reminders are on" : "Automatic reminders are off"}
        </span>
      </div>
      {read.unavailable_reason ? (
        <p className="m-0 text-sm text-text-2">{documentsOutReason(read.unavailable_reason)}</p>
      ) : null}
      {turn.isError && !confirming ? (
        <InlineError
          message={sendingRefusal(turn.error, "That could not be changed. Try again.")}
        />
      ) : null}
      <section aria-label="Schedule" className="flex flex-col gap-3">
        <SectionTitle icon="calendar">Schedule</SectionTitle>
        <ol className="m-0 flex list-none flex-col gap-3 p-0">
          {stages.map((stage, index) => {
            const which = `reminder ${index + 1}`;
            return (
              <li key={stage.key} className="flex flex-wrap items-center gap-2">
                <Input
                  aria-label={`Days, ${which}`}
                  inputMode="numeric"
                  value={stage.days}
                  invalid={offsetOf(stage) === null}
                  disabled={busy}
                  onChange={(event) => patch(stage.key, { days: event.target.value })}
                  className="w-16 px-3 text-right tabular-nums"
                />
                <span className="text-sm text-text-2">days</span>
                <Select
                  aria-label={`Before or after, ${which}`}
                  value={stage.side}
                  onValueChange={(side) => patch(stage.key, { side })}
                  options={SIDES}
                  disabled={busy}
                  className="w-auto"
                />
                <Select
                  aria-label={`Tone, ${which}`}
                  value={stage.tone}
                  onValueChange={(tone) => patch(stage.key, { tone: tone as ReminderTone })}
                  options={TONES}
                  disabled={busy}
                  className="w-auto"
                />
                {stages.length > 1 ? (
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label={`Remove ${which}`}
                    title="Remove"
                    disabled={busy}
                    onClick={() => setStages((held) => held.filter((one) => one !== stage))}
                  >
                    <X aria-hidden="true" />
                  </Button>
                ) : null}
              </li>
            );
          })}
        </ol>
        {stages.length < MAX_STAGES ? (
          <div>
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => setStages((held) => [...held, stageOf(45, "FINAL")])}
            >
              <Plus aria-hidden="true" />
              Add a reminder
            </Button>
          </div>
        ) : null}
        <div className="grid gap-4 sm:max-w-lg sm:grid-cols-2">
          <Field label={currency ? `Only above (${currency})` : "Only above"}>
            {({ id, ...aria }) => (
              <Input
                {...aria}
                id={id}
                inputMode="decimal"
                value={minimum}
                invalid={badAmount(minimum)}
                disabled={busy}
                onChange={(event) => setMinimum(event.target.value)}
                className="text-right tabular-nums"
              />
            )}
          </Field>
          <Field label="Sent at">
            {({ id, ...aria }) => (
              <Select
                {...aria}
                id={id}
                value={hour}
                onValueChange={setHour}
                options={HOURS}
                disabled={busy}
              />
            )}
          </Field>
        </div>
        {"problem" in checked ? <InlineError message={checked.problem} /> : null}
        {save.isError ? (
          <InlineError
            message={sendingRefusal(save.error, "The schedule could not be saved. Try again.")}
          />
        ) : null}
      </section>
      {saved ? <Upcoming on={read.active} /> : null}
      <Dialog
        open={confirming}
        onOpenChange={(open) => {
          if (!turn.isPending) setConfirming(open);
        }}
      >
        <DialogContent
          title="Turn reminders on?"
          description={`Customers with unpaid invoices are emailed on this schedule: ${counted(start.stages.length, "reminder")} at most for each invoice.`}
          size="sm"
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={turn.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button variant="primary" pending={turn.isPending} onClick={() => turn.mutate(true)}>
                Turn on
              </Button>
            </>
          }
        >
          {turn.isError ? (
            <InlineError
              message={sendingRefusal(turn.error, "That could not be changed. Try again.")}
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

export function RemindersPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const policy = useQuery({
    queryKey: sendingKeys.policy(tenant),
    queryFn: ({ signal }) => documentsOutApi.dunningPolicy({ signal }),
  });
  // A saved schedule starts the form again; turning it on or off does not.
  if (policy.data) return <Schedule key={policy.data.revision} read={policy.data} />;
  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      {policy.isError ? (
        <LoadFailed
          message="We couldn’t load the reminder schedule."
          onRetry={() => void policy.refetch()}
        />
      ) : (
        <Loading label="Loading reminders" />
      )}
    </div>
  );
}
