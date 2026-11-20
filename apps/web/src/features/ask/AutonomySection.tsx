//! Autonomy (AI-first surface, requirements 5.1 to 5.6): which preset the
//! workspace runs under, in words, what Copilot may do on its own, what always
//! needs a person and what Copilot can never do. A person who may manage policy
//! chooses between two presets, "Review everything" and "Routine on its own"
//! with a cap in the workspace currency, and confirms what will start. Anyone
//! else, and anyone looking at a custom set, reads it.

import { useRef, useState } from "react";
import type { Autonomy } from "@finops/api-client";
import {
  Badge,
  Button,
  buttonVariants,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  RadioGroup,
  RadioOption,
  Skeleton,
} from "@finops/ui/primitives";

import { useApplyPreset, useAutonomy } from "../../lib/autonomy-hooks";
import { refusalReason } from "../../lib/done-for-you-hooks";
import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { formatAmount } from "../tasks/decisions";
import {
  applyRefusal,
  canonicalCap,
  capError,
  changedLine,
  confirmWords,
  hasNoActivePolicy,
  type Choice,
  type Refusal,
} from "./autonomyWords";

type Notice = { kind: "saved"; words: string } | { kind: "refused"; refusal: Refusal };

function List({ title, items }: { title: string; items: readonly string[] }): React.JSX.Element {
  return (
    <div className="flex flex-col gap-2">
      <h3 className="m-0 text-base font-semibold text-text">{title}</h3>
      <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm text-text-2">
        {items.map((item) => (
          <li key={item}>{item}</li>
        ))}
      </ul>
    </div>
  );
}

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
  const [choice, setChoice] = useState<Choice["preset"] | null>(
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
            ? `Routine on its own is on. Copilot posts journals up to ${formatAmount(result.cap, result.currency ?? base)} on its own.`
            : "Review everything is on. Copilot does nothing on its own.",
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
        <legend className="mb-3 p-0 text-base font-semibold text-text">
          How much Copilot does on its own
        </legend>
        <RadioGroup
          value={choice ?? ""}
          onValueChange={(next) => {
            setChoice(next as Choice["preset"]);
            onNotice(null);
          }}
          disabled={apply.isPending}
        >
          <RadioOption
            value="review_everything"
            title="Review everything"
            description="Every change Copilot proposes waits for a person to approve it."
          />
          <RadioOption
            value="routine_on_its_own"
            title="Routine on its own"
            description="Copilot posts journals up to a cap you set, dated in an open period. Everything else waits for a person."
          />
        </RadioGroup>
      </fieldset>

      {choice === "routine_on_its_own" ? (
        <Field
          label="Cap for each journal"
          help={`Journals up to this amount post on their own. In ${base}, up to four decimals.`}
          error={error}
          className="sm:max-w-sm"
        >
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
            <div className="flex flex-col gap-3 text-sm text-text">
              <p className="m-0">
                <span className="font-medium">What starts: </span>
                {words.willStart}
              </p>
              <p className="m-0 text-text-2">
                <span className="font-medium text-text">What does not change: </span>
                {words.willNot}
              </p>
              {words.note ? <p className="m-0 text-text-2">{words.note}</p> : null}
            </div>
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
    <section aria-labelledby="autonomy-title" className="mb-8 flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center gap-3">
          <h2 id="autonomy-title" className="m-0 text-xl font-semibold text-text">
            Autonomy
          </h2>
          {autonomy ? <Badge>{autonomy.label}</Badge> : null}
        </div>
        {autonomy ? (
          <>
            <p className="m-0 max-w-prose-spec text-base text-text">{autonomy.summary}</p>
            {changedLine(autonomy) ? (
              <p className="m-0 text-sm text-text-3">{changedLine(autonomy)}</p>
            ) : null}
          </>
        ) : null}
      </div>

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
            <div className="flex flex-col gap-2">
              <h3 className="m-0 text-base font-semibold text-text">No policy is active</h3>
              <p className="m-0 text-sm text-text-2">
                {autonomy.can_change
                  ? "Choose a preset below to start one."
                  : "A preset has to be chosen to start one."}
              </p>
            </div>
          ) : autonomy.preset === "custom" ? (
            <div className="flex flex-col gap-2">
              <h3 className="m-0 text-base font-semibold text-text">Custom rules</h3>
              {autonomy.rules.length > 0 ? (
                <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm text-text-2">
                  {autonomy.rules.map((rule) => (
                    <li key={rule.rule_key}>{rule.words}</li>
                  ))}
                </ul>
              ) : null}
              <p className="m-0 text-sm text-text-2">{autonomy.default_words}.</p>
              <p className="m-0 text-sm text-text-2">
                Custom rules can’t be edited here.
                {autonomy.can_change
                  ? " Choosing a preset below replaces them."
                  : " Only a preset can replace them."}
              </p>
            </div>
          ) : null}

          <div className="grid gap-6 md:grid-cols-2">
            <List title="Always needs a person" items={autonomy.always_person} />
            <List title="Copilot can never" items={autonomy.never} />
          </div>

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
            <p className="m-0 text-sm text-text-2">
              You can read these settings but not change them.{" "}
              {autonomy.who_can_change.replace(/\.$/, "")}.
            </p>
          )}
        </>
      ) : null}

      <div>
        <Link
          href="/app/ask/activity"
          data-slot="button"
          className={buttonVariants({ variant: "secondary" })}
        >
          See what Copilot has done
        </Link>
      </div>
    </section>
  );
}
