//! `/app/setup`: what this workspace still needs before its books can be kept,
//! worked out from the books each time. Each item opens the screen that does it;
//! the three a company may not have can be marked as not needed. A firm's person
//! can apply one of the firm's templates.
//!
//! Expression brief
//! - Context: a person setting up a company, or a firm setting up a client. Seen
//!   a few times, then rarely.
//! - Personality: calm, clear, encouraging.
//! - Baseline: low. A short list.
//! - Peaks: the first item still to do, which carries the one filled button.
//! - Quiet zones: everything done.
//! - Levers: position and one accent button; state in words beside a mark.
//! - Guardrails: every state has a word; labels on every action; nothing blocks.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  OPTIONAL_SETUP_STEPS,
  onboardingApi,
  type OptionalSetupStep,
  type SetupChecklist,
  type SetupItem,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { CircleCheck, CircleDashed, Files } from "@finops/ui/icons";
import {
  Button,
  CompletionHero,
  Dialog,
  DialogContent,
  InlineError,
  buttonVariants,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useOpener } from "../../lib/opener";
import { Link, navigate } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ApplyTemplate, useOfferedTemplates } from "./ApplyTemplate";
import { PAGE, setupHref, setupKeys, setupRefusal, useAttempt } from "./api";
import { IMPORTS_HREF } from "../migration/api";
import { LoadFailed, Loading } from "./parts";

const TITLE = "Setup";

const isOptional = (key: string): key is OptionalSetupStep =>
  (OPTIONAL_SETUP_STEPS as readonly string[]).includes(key);

function stateWords(item: SetupItem): string {
  if (item.state === "open") return "To do";
  return item.reason === "not_needed" ? "Not needed" : "Done";
}

function Item({
  item,
  next,
  busy,
  disabled,
  onNeeded,
}: {
  item: SetupItem;
  /** The first item still to do. */
  next: boolean;
  busy: boolean;
  disabled: boolean;
  onNeeded: (step: OptionalSetupStep, needed: boolean) => void;
}): React.JSX.Element {
  const done = item.state === "done";
  const notNeeded = item.reason === "not_needed";
  const href = setupHref(item.open.href_kind);
  const Mark = done ? CircleCheck : CircleDashed;
  const step = isOptional(item.key) ? item.key : null;
  return (
    <li className="flex items-start gap-3 border-b border-border py-4 last:border-b-0 sm:items-center">
      <Mark
        aria-hidden="true"
        className={`size-5 shrink-0 stroke-icon ${done ? "text-success" : "text-text-3"}`}
      />
      {/* On a phone the actions sit under the words, so a title keeps its width. */}
      <div className="flex min-w-0 flex-1 flex-col gap-2 sm:flex-row sm:items-center">
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <h2 className="m-0 text-base font-medium text-text">{item.title}</h2>
          <p className="m-0 text-sm text-text-2">
            {[stateWords(item), notNeeded ? null : item.detail].filter(Boolean).join(" · ")}
          </p>
        </div>
        <div className="flex items-center justify-end gap-2">
          {step && (!done || notNeeded) ? (
            <Button
              variant="ghost"
              size="compact"
              aria-label={`${item.title}: ${notNeeded ? "needed" : "not needed"}`}
              pending={busy}
              disabled={disabled}
              onClick={() => onNeeded(step, notNeeded)}
            >
              {notNeeded ? "Needed" : "Not needed"}
            </Button>
          ) : null}
          {href && !notNeeded ? (
            <Link
              href={href}
              data-slot="button"
              aria-label={`${done ? "Open" : "Start"}: ${item.title}`}
              className={buttonVariants({
                variant: next ? "primary" : done ? "ghost" : "secondary",
                size: "compact",
              })}
            >
              {/* The app's own link colour would win on the link itself. */}
              <span className={next ? "text-accent-fg" : undefined}>{done ? "Open" : "Start"}</span>
            </Link>
          ) : null}
        </div>
      </div>
    </li>
  );
}

function Checklist({ checklist }: { checklist: SetupChecklist }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("setup.checklist.choose");
  const choose = useMutation({
    mutationFn: ({ steps }: { step: OptionalSetupStep; steps: OptionalSetupStep[] }) =>
      attempt.run(steps, (key) => onboardingApi.chooseSetupSteps(steps, key)),
    onSuccess: () => client.invalidateQueries({ queryKey: setupKeys.checklist(tenant) }),
  });
  const first = checklist.items.find((item) => item.state === "open");
  const notNeeded = checklist.items.flatMap((item) =>
    item.reason === "not_needed" && isOptional(item.key) ? [item.key] : [],
  );
  return (
    <>
      {checklist.complete ? (
        <CompletionHero
          title="Setup is done"
          primary={
            <Button variant="primary" onClick={() => navigate("/app/home")}>
              Go to Home
            </Button>
          }
        />
      ) : null}
      {choose.isError ? (
        <InlineError message={setupRefusal(choose.error, "That could not be saved. Try again.")} />
      ) : null}
      <ul aria-label="Setup" className="m-0 flex list-none flex-col p-0">
        {checklist.items.map((item) => (
          <Item
            key={item.key}
            item={item}
            next={item === first}
            busy={choose.isPending && choose.variables.step === item.key}
            disabled={choose.isPending && choose.variables.step !== item.key}
            onNeeded={(step, needed) =>
              choose.mutate({
                step,
                steps: needed ? notNeeded.filter((held) => held !== step) : [...notNeeded, step],
              })
            }
          />
        ))}
      </ul>
    </>
  );
}

export function SetupPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const checklist = useQuery({
    queryKey: setupKeys.checklist(tenant),
    // The books decide each answer, so it is read again on every visit.
    staleTime: 0,
    queryFn: ({ signal }) => onboardingApi.checklist({ signal }),
  });
  const templates = useOfferedTemplates();
  const [applying, setApplying] = useState(false);
  const opener = useOpener();
  const left = checklist.data?.open_count ?? 0;
  return (
    <div className={PAGE}>
      <PageHeader
        title={TITLE}
        subtitle={left > 0 ? `${left} to do` : undefined}
        actions={
          templates.length > 0 ? (
            <HeaderAction
              icon={Files}
              label="Apply a template"
              onClick={() => {
                opener.remember();
                setApplying(true);
              }}
            />
          ) : null
        }
      />
      {checklist.isPending ? (
        <Loading label="Loading setup" />
      ) : checklist.isError ? (
        <LoadFailed
          message="We couldn’t load the setup list."
          onRetry={() => void checklist.refetch()}
        />
      ) : (
        <>
          <Checklist checklist={checklist.data} />
          <div className="flex flex-wrap items-center justify-between gap-3">
            <p className="text-sm text-text-2">Moving from Tally, Zoho Books or QuickBooks?</p>
            <Link
              href={IMPORTS_HREF}
              data-slot="button"
              className={buttonVariants({ variant: "secondary", size: "compact" })}
            >
              Import books
            </Link>
          </div>
        </>
      )}
      <Dialog open={applying} onOpenChange={setApplying}>
        <DialogContent title="Apply a template" onCloseAutoFocus={opener.restore}>
          <ApplyTemplate templates={templates} />
        </DialogContent>
      </Dialog>
    </div>
  );
}
