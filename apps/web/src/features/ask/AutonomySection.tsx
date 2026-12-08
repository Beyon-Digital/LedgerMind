//! Autonomy (AI-first surface, requirement 5): a person who may manage policy
//! chooses "Review everything" or "Routine on its own" with a cap in the
//! workspace currency, and confirms what will start. Anyone else, and anyone
//! looking at a custom set, reads it. The screen carries choices and data, not
//! explanations; the server enforces what Copilot may never do.

import { useRef, useState } from "react";
import {
  applyRefusal,
  canonicalCap,
  capError,
  confirmWords,
  formatAmount,
  hasNoActivePolicy,
  type Autonomy,
  type PresetChoice,
  type PresetRefusal,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  IconChip,
  InlineError,
  Input,
  RadioGroup,
  RadioOption,
  SectionTitle,
  Skeleton,
} from "@finops/ui/primitives";

import { useApplyPreset, useAutonomy } from "../../lib/autonomy-hooks";
import { refusalReason } from "../../lib/done-for-you-hooks";
import { queryError } from "../../lib/ui-hooks";

type Notice = { kind: "saved"; words: string } | { kind: "refused"; refusal: PresetRefusal };

/** The two presets a person can choose, as option rows, and the cap for
 * Routine. Keyed by the active revision, so a change made elsewhere (or by this
 * form) resets the choice to what is now in force. */
function PresetForm({
  autonomy,
  onNotice,
}: {
  autonomy: Autonomy;
  onNotice: (notice: Notice | null) => void;
}): React.JSX.Element {
  const apply = useApplyPreset();
  const base = autonomy.base_currency;
  const [choice, setChoice] = useState<PresetChoice["preset"] | null>(
    autonomy.preset === "custom" ? null : autonomy.preset,
  );
  const [cap, setCap] = useState(autonomy.cap ?? "");
  const [confirming, setConfirming] = useState(false);
  const saveButton = useRef<HTMLButtonElement>(null);

  const canonical = canonicalCap(cap);
  const error = choice === "routine_on_its_own" ? capError(cap, base) : null;
  const changed =
    choice !== null &&
    (choice !== autonomy.preset || (choice === "routine_on_its_own" && canonical !== autonomy.cap));
  const ready = changed && (choice === "review_everything" || canonical !== null);

  // The answer is handled where the request is made, not in mutate callbacks:
  // the refetch that follows a change re-keys this form, and a callback bound to
  // an unmounted form would never run.
  const confirm = async () => {
    if (choice === null) return;
    onNotice(null);
    try {
      const result = await apply.mutateAsync({
        preset: choice,
        expected_policy_revision: autonomy.revision,
        ...(choice === "routine_on_its_own" && canonical ? { cap: canonical, currency: base } : {}),
      });
      onNotice({
        kind: "saved",
        words:
          result.preset === "routine_on_its_own"
            ? `Routine on its own is on, up to ${formatAmount(result.cap, result.currency ?? base)}.`
            : "Review everything is on.",
      });
    } catch (failure) {
      onNotice({ kind: "refused", refusal: applyRefusal(refusalReason(failure), base) });
    } finally {
      setConfirming(false);
    }
  };

  const words =
    choice === null
      ? null
      : confirmWords(
          choice,
          canonical,
          base,
          autonomy.preset === "custom" && !hasNoActivePolicy(autonomy) && changed,
        );

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="m-0 flex min-w-0 flex-col gap-3 border-0 p-0">
        <legend className="mb-3 flex items-center gap-3 p-0 text-base font-semibold text-text">
          <IconChip icon="shield" size="sm" />
          Autonomy
        </legend>
        <RadioGroup
          value={choice ?? ""}
          onValueChange={(next) => {
            setChoice(next as PresetChoice["preset"]);
            onNotice(null);
          }}
          disabled={apply.isPending}
        >
          <RadioOption value="review_everything" title="Review everything" />
          <RadioOption
            value="routine_on_its_own"
            title="Routine on its own"
            description="Posts journals under your cap"
          />
        </RadioGroup>
      </fieldset>

      {choice === "routine_on_its_own" ? (
        <Field label="Journal cap" error={error} className="sm:max-w-sm">
          {(control) => (
            <div className="flex items-center gap-2">
              <Input
                {...control}
                value={cap}
                inputMode="decimal"
                autoComplete="off"
                spellCheck={false}
                className="tabular-nums"
                disabled={apply.isPending}
                onChange={(event) => {
                  setCap(event.target.value);
                  onNotice(null);
                }}
              />
              <span className="shrink-0 text-sm font-medium text-text-2">{base}</span>
            </div>
          )}
        </Field>
      ) : null}

      <div>
        <Button
          ref={saveButton}
          variant="primary"
          disabled={!ready || apply.isPending}
          onClick={() => setConfirming(true)}
        >
          Save
        </Button>
      </div>

      <Dialog
        open={confirming && words !== null}
        onOpenChange={(open) => {
          // A command in flight cannot be dismissed: its answer is what the
          // person is waiting for.
          if (apply.isPending) return;
          setConfirming(open);
        }}
      >
        {words ? (
          <DialogContent
            title={words.title}
            // The dialog is opened by state, not by a trigger, so Radix has no
            // trigger to return focus to.
            onCloseAutoFocus={(event) => {
              event.preventDefault();
              saveButton.current?.focus();
            }}
            footer={
              <>
                <DialogClose asChild>
                  <Button disabled={apply.isPending}>Cancel</Button>
                </DialogClose>
                <Button variant="primary" disabled={apply.isPending} onClick={() => void confirm()}>
                  {apply.isPending ? "Saving" : "Change autonomy"}
                </Button>
              </>
            }
          >
            <p className="m-0 text-sm text-text">
              {choice === "routine_on_its_own"
                ? `Copilot posts journals up to ${formatAmount(canonical, base)} without approval.`
                : "Every change will wait for approval."}
            </p>
            {words.note ? <p className="m-0 text-sm text-text-2">{words.note}</p> : null}
          </DialogContent>
        ) : null}
      </Dialog>
    </div>
  );
}

export function AutonomySection(): React.JSX.Element {
  const read = useAutonomy();
  const [notice, setNotice] = useState<Notice | null>(null);
  const autonomy = read.data;

  return (
    <section aria-label="Autonomy" className="mb-8 flex flex-col gap-4">
      {read.isLoading ? (
        <div role="status" aria-label="Loading autonomy settings" className="flex flex-col gap-3">
          <Skeleton className="h-6 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : read.isError && !autonomy ? (
        <InlineError
          message={`Couldn’t load the autonomy settings. ${queryError(read.error)}`}
          action={
            <Button size="compact" onClick={() => void read.refetch()}>
              Try again
            </Button>
          }
        />
      ) : autonomy ? (
        <>
          {hasNoActivePolicy(autonomy) ? (
            <p className="m-0 text-sm font-medium text-text">No policy is active</p>
          ) : autonomy.preset === "custom" ? (
            <div className="flex flex-col gap-2">
              <SectionTitle icon="settings">Custom rules</SectionTitle>
              {autonomy.rules.length > 0 ? (
                <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm text-text-2">
                  {autonomy.rules.map((rule) => (
                    <li key={rule.rule_key}>{rule.words}</li>
                  ))}
                </ul>
              ) : null}
            </div>
          ) : null}

          {notice?.kind === "saved" ? (
            <p role="status" className="m-0 text-sm font-medium text-success">
              {notice.words}
            </p>
          ) : null}
          {notice?.kind === "refused" ? <InlineError message={notice.refusal.words} /> : null}

          {autonomy.can_change ? (
            <PresetForm
              key={`${autonomy.revision}:${autonomy.preset}:${autonomy.cap ?? ""}`}
              autonomy={autonomy}
              onNotice={setNotice}
            />
          ) : (
            <div className="flex flex-col gap-1">
              <p className="m-0 flex flex-wrap items-center gap-2 text-base font-medium text-text">
                <IconChip icon="shield" size="sm" />
                Autonomy <Badge>{autonomy.label}</Badge>
              </p>
              <p className="m-0 text-sm text-text-2">{autonomy.who_can_change}</p>
            </div>
          )}
        </>
      ) : null}
    </section>
  );
}
