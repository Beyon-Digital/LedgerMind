//! Banking → Rules: which rule comes first, what each looks for and where it
//! sends the line. The first rule that matches wins, so the order is part of
//! what the rules say; "Change order" moves them and saves once. A rule switched
//! off keeps its place and does nothing until it is on again. The server keeps a
//! removed rule for its history and never revives it, so using one again starts
//! a new rule from it.

import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, ArrowUpDown, MoreHorizontal, Plus } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  buttonVariants,
  ChoiceTiles,
  Dialog,
  DialogClose,
  DialogContent,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  EmptyState,
  InlineError,
  Skeleton,
  Switch,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../../app/HeaderAction";
import { wasRefused } from "../../../lib/attempt";
import { useOpener } from "../../../lib/opener";
import { stale, workspaceKeys } from "../../../lib/query";
import { Link, navigate } from "../../../lib/router";
import { queryError, useActiveTenant } from "../../../lib/ui-hooks";
import { send } from "../send";
import { listRules, ruleKeys, type BankRule, type RuleStatus } from "./api";
import { conditionWords, outcomeWords } from "./model";

const RULES = "/app/money/bank/rules";
const editHref = (rule: BankRule) => `${RULES}/edit?rule=${encodeURIComponent(rule.rule_id)}`;
const againHref = (rule: BankRule) => `${RULES}/new?from=${encodeURIComponent(rule.rule_id)}`;

const newAttempt = () => globalThis.crypto.randomUUID();

/** Switches a rule on or off. */
function useSwitchRule(onDone?: () => void) {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const [attempt, setAttempt] = useState(newAttempt);
  return useMutation({
    mutationFn: (rule: BankRule) =>
      send(
        "banking.rule.set_paused",
        { rule_id: rule.rule_id, expected_version: rule.row_version, paused: !rule.paused },
        null,
        attempt,
      ),
    onSuccess: () => {
      setAttempt(newAttempt());
      onDone?.();
    },
    onError: (error) => {
      if (wasRefused(error)) setAttempt(newAttempt());
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
  });
}

/** A rule that posts on its own does so as whoever switched it on. */
function SwitchOnDialog({
  rule,
  onClose,
  onCloseFocus,
}: {
  rule: BankRule;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const on = useSwitchRule(onClose);
  return (
    <Dialog open onOpenChange={(open) => !open && !on.isPending && onClose()}>
      <DialogContent
        title={`Switch on ${rule.name}?`}
        description="It posts matching lines on its own, and each entry is recorded as yours."
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={on.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={on.isPending} onClick={() => on.mutate(rule)}>
              Switch on
            </Button>
          </>
        }
      >
        {on.isError ? <InlineError message={queryError(on.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function RemoveDialog({
  rule,
  onClose,
  onCloseFocus,
}: {
  rule: BankRule;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const [attempt] = useState(newAttempt);
  const off = useMutation({
    mutationFn: () =>
      send(
        "banking.rule.archive",
        { rule_id: rule.rule_id, expected_version: rule.row_version },
        null,
        attempt,
      ),
    meta: { success: "Rule removed" },
    onSuccess: onClose,
    // Refused or not, what is on screen may be out of date.
    onSettled: () => queryClient.invalidateQueries({ queryKey: ruleKeys.all(tenant) }),
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !off.isPending && onClose()}>
      <DialogContent
        title={`Remove ${rule.name}?`}
        description="It leaves the order and matches no more lines. What it already posted stays."
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={off.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={off.isPending} onClick={() => off.mutate()}>
              Remove
            </Button>
          </>
        }
      >
        {off.isError ? <InlineError message={queryError(off.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

/** What a rule says. Its name is the link; the place in the order leads. */
function RuleWords({ rule, place }: { rule: BankRule; place: number | null }) {
  return (
    <>
      {place === null ? null : (
        <span className="w-6 shrink-0 pt-px text-sm tabular-nums text-text-3">{place}</span>
      )}
      <span className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="flex min-w-0 flex-wrap items-center gap-2">
          <span className="min-w-0 break-words text-base font-medium text-text">{rule.name}</span>
          {rule.status === "ACTIVE" && rule.paused ? (
            <Badge>Off</Badge>
          ) : rule.status === "ACTIVE" && rule.auto_apply ? (
            <Badge>Posts on its own</Badge>
          ) : null}
        </span>
        <span className="break-words text-sm text-text-2">{conditionWords(rule)}</span>
        <span className="break-words text-sm text-text-2">
          {`To ${outcomeWords(rule)}`}
          {rule.applied_count > 0 ? (
            <span className="text-text-3">{` · Used ${
              rule.applied_count === 1 ? "once" : `${rule.applied_count} times`
            }`}</span>
          ) : null}
        </span>
      </span>
    </>
  );
}

const move = (ids: readonly string[], from: number, to: number): string[] => {
  const next = [...ids];
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
};

/** The rules with arrows, saved as one new order. */
function OrderList({ rules, onDone }: { rules: BankRule[]; onDone: () => void }) {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const [ids, setIds] = useState(() => rules.map((rule) => rule.rule_id));
  const [attempt, setAttempt] = useState(newAttempt);
  const byId = new Map(rules.map((rule) => [rule.rule_id, rule]));
  // A rule added or turned off elsewhere joins or leaves without losing the
  // moves already made.
  const order = [
    ...ids.filter((id) => byId.has(id)),
    ...rules.map((rule) => rule.rule_id).filter((id) => !ids.includes(id)),
  ];
  const save = useMutation({
    mutationFn: () => send("banking.rule.reorder", { rule_ids: order }, null, attempt),
    meta: { success: "Order saved" },
    onSuccess: onDone,
    onError: () => setAttempt(newAttempt()),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ruleKeys.all(tenant) }),
  });
  const unchanged = order.every((id, index) => rules[index]?.rule_id === id);
  return (
    <div className="flex flex-col gap-3">
      <ol aria-label="Order of rules" className="m-0 flex list-none flex-col p-0">
        {order.map((id, index) => {
          const rule = byId.get(id)!;
          return (
            <li
              key={id}
              className="flex items-start justify-between gap-2 border-b border-border py-3"
            >
              <RuleWords rule={rule} place={index + 1} />
              <span className="flex shrink-0">
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`Move ${rule.name} up`}
                  disabled={index === 0 || save.isPending}
                  onClick={() => setIds(move(order, index, index - 1))}
                >
                  <ArrowUp aria-hidden="true" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`Move ${rule.name} down`}
                  disabled={index === order.length - 1 || save.isPending}
                  onClick={() => setIds(move(order, index, index + 1))}
                >
                  <ArrowDown aria-hidden="true" />
                </Button>
              </span>
            </li>
          );
        })}
      </ol>
      {save.isError ? <InlineError message={queryError(save.error)} /> : null}
      <div className="sticky bottom-0 flex justify-end gap-2 bg-bg py-3">
        <Button disabled={save.isPending} onClick={onDone}>
          Cancel
        </Button>
        <Button
          variant="primary"
          pending={save.isPending}
          onClick={() => (unchanged ? onDone() : save.mutate())}
        >
          Save order
        </Button>
      </div>
    </div>
  );
}

export function RulesPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [shown, setShown] = useState<RuleStatus>("ACTIVE");
  const [ordering, setOrdering] = useState(false);
  const [removing, setRemoving] = useState<BankRule | null>(null);
  const [switchingOn, setSwitchingOn] = useState<BankRule | null>(null);
  const flip = useSwitchRule();
  const opener = useOpener();
  const active = useQuery({
    queryKey: ruleKeys.list(tenant, "ACTIVE"),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listRules("ACTIVE", { signal }),
  });
  const archived = useQuery({
    queryKey: ruleKeys.list(tenant, "ARCHIVED"),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listRules("ARCHIVED", { signal }),
  });
  const rules = useMemo(() => active.data ?? [], [active.data]);
  const off = archived.data ?? [];
  // The choice is offered only once a rule has been removed.
  const status = off.length > 0 ? shown : "ACTIVE";
  const list = status === "ACTIVE" ? rules : off;
  const reordering = ordering && status === "ACTIVE" && rules.length > 1;

  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      <PageHeader
        title="Bank rules"
        actions={
          <>
            {status === "ACTIVE" && rules.length > 1 ? (
              <HeaderAction
                icon={ArrowUpDown}
                label="Change order"
                pressed={reordering}
                onClick={() => setOrdering((on) => !on)}
              />
            ) : null}
            <HeaderAction icon={Plus} label="New rule" primary href={`${RULES}/new`} />
          </>
        }
      />
      {off.length > 0 && !reordering ? (
        <ChoiceTiles<RuleStatus>
          layout="bar"
          label="Rules"
          value={status}
          onChange={setShown}
          options={[
            { value: "ACTIVE", label: `Rules · ${rules.length}`, icon: "check" },
            { value: "ARCHIVED", label: `Removed · ${off.length}`, icon: "close" },
          ]}
        />
      ) : null}
      {active.isError ? (
        <InlineError
          message={`Couldn’t load the bank rules. ${queryError(active.error)}`}
          action={
            <Button size="compact" onClick={() => void active.refetch()}>
              Try again
            </Button>
          }
        />
      ) : active.isLoading ? (
        <div role="status" aria-label="Loading rules" className="flex flex-col gap-2">
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : list.length === 0 ? (
        <EmptyState
          icon="bank"
          message="No rules yet."
          action={
            <Link
              href={`${RULES}/new`}
              data-slot="button"
              className={buttonVariants({ variant: "secondary" })}
            >
              New rule
            </Link>
          }
        />
      ) : reordering ? (
        <OrderList rules={rules} onDone={() => setOrdering(false)} />
      ) : (
        <ol
          aria-label={status === "ACTIVE" ? "Rules, first to last" : "Removed rules"}
          className="m-0 flex list-none flex-col border-t border-border p-0"
        >
          {list.map((rule, index) => (
            <li
              key={rule.rule_id}
              className="flex items-start justify-between gap-2 border-b border-border py-3"
            >
              {status === "ACTIVE" ? (
                <>
                  <Link
                    href={editHref(rule)}
                    className="flex min-w-0 flex-1 items-start gap-2 text-text no-underline"
                  >
                    <RuleWords rule={rule} place={index + 1} />
                  </Link>
                  <Switch
                    aria-label={rule.name}
                    // The answer is shown at once; a refusal puts it back.
                    checked={
                      flip.isPending && flip.variables.rule_id === rule.rule_id
                        ? rule.paused
                        : !rule.paused
                    }
                    disabled={flip.isPending}
                    onFocus={opener.remember}
                    onCheckedChange={() => {
                      flip.reset();
                      if (rule.paused && rule.auto_apply) setSwitchingOn(rule);
                      else flip.mutate(rule);
                    }}
                  />
                  <DropdownMenu modal={false}>
                    <DropdownMenuTrigger asChild>
                      <Button
                        variant="ghost"
                        size="icon"
                        aria-label={`More for ${rule.name}`}
                        onFocus={opener.remember}
                      >
                        <MoreHorizontal aria-hidden="true" />
                      </Button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      <DropdownMenuItem onSelect={() => navigate(editHref(rule))}>
                        Edit
                      </DropdownMenuItem>
                      <DropdownMenuItem onSelect={() => setRemoving(rule)}>Remove</DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </>
              ) : (
                <>
                  <RuleWords rule={rule} place={null} />
                  <Button
                    size="compact"
                    aria-label={`Use ${rule.name} again`}
                    onClick={() => navigate(againHref(rule))}
                  >
                    Use again
                  </Button>
                </>
              )}
            </li>
          ))}
        </ol>
      )}
      {flip.isError ? <InlineError message={queryError(flip.error)} /> : null}
      {switchingOn ? (
        <SwitchOnDialog
          rule={switchingOn}
          onClose={() => setSwitchingOn(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
      {removing ? (
        <RemoveDialog
          rule={removing}
          onClose={() => setRemoving(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </div>
  );
}
