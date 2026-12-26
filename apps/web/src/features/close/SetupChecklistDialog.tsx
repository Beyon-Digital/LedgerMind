//! "Set up checklist": the owner picks the starter checks, how many sign-offs a
//! close needs, and activates the checklist in one step. Only a workspace
//! owner holds the capability, so a FORBIDDEN answer reads as such, inline.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ListPlus } from "@finops/ui/icons";

import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  Field,
  IconChip,
  Input,
  InlineError,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { workspaceKeys } from "../../lib/query";
import {
  STARTER_CHECKLIST,
  createAndActivateChecklist,
  suiteKeys,
  type ChecklistCheck,
} from "../suite/api";
import { checkIcon, checklistFailure } from "./close-messages";

const CHECKLIST_NAME = "Month-end close";
const MAX_SIGNOFFS = 3;

/** "0" to "3", whole numbers only. Null when the text is not one. */
export function parseSignoffs(text: string): number | null {
  if (!/^\d+$/.test(text.trim())) return null;
  const value = Number(text.trim());
  return value >= 0 && value <= MAX_SIGNOFFS ? value : null;
}

export function levelWords(level: ChecklistCheck["level"]): string {
  return level === "HARD" ? "Must pass" : "Can be waived";
}

export function SetupChecklistDialog({
  bookId,
  triggerVariant = "primary",
}: {
  bookId: string;
  triggerVariant?: "primary" | "secondary";
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const [included, setIncluded] = useState<Set<string>>(
    () => new Set(STARTER_CHECKLIST.map((c) => c.check_key)),
  );
  const [signoffs, setSignoffs] = useState("0");

  const attempt = useAttempt("close.definition.create");
  const save = useMutation({
    meta: { success: "Close checklist saved" },
    mutationFn: (input: { checks: ChecklistCheck[]; requiredSignoffs: number }) =>
      attempt.hold(input, (key) =>
        createAndActivateChecklist(bookId, { name: CHECKLIST_NAME, ...input }, key),
      ),
    onSuccess: async () => {
      // The page reads definitions through `workspaceKeys.close`; the suite
      // key is invalidated too so no other reader serves the old answer.
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: workspaceKeys.close() }),
        queryClient.invalidateQueries({ queryKey: suiteKeys.closeDefinitions(bookId) }),
      ]);
      setOpen(false);
    },
  });

  const signoffCount = parseSignoffs(signoffs);
  const signoffError =
    signoffCount === null ? `Enter a whole number from 0 to ${MAX_SIGNOFFS}.` : null;
  const noneChosen = included.size === 0;
  const canSave = !noneChosen && signoffCount !== null && !save.isPending;

  function onOpenChange(next: boolean) {
    if (save.isPending) return;
    setOpen(next);
    if (next) {
      save.reset();
      setIncluded(new Set(STARTER_CHECKLIST.map((c) => c.check_key)));
      setSignoffs("0");
    }
  }

  function toggle(key: string, checked: boolean) {
    setIncluded((current) => {
      const next = new Set(current);
      if (checked) next.add(key);
      else next.delete(key);
      return next;
    });
  }

  function submit() {
    if (!canSave || signoffCount === null) return;
    save.mutate({
      checks: STARTER_CHECKLIST.filter((c) => included.has(c.check_key)),
      requiredSignoffs: signoffCount,
    });
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogTrigger asChild>
        <Button variant={triggerVariant}>
          <ListPlus aria-hidden="true" />
          Set up checklist
        </Button>
      </DialogTrigger>
      <DialogContent
        title="Set up your close checklist"
        size="lg"
        footer={
          <>
            <DialogClose asChild>
              <Button variant="secondary" disabled={save.isPending}>
                Cancel
              </Button>
            </DialogClose>
            <Button variant="primary" disabled={!canSave} onClick={submit}>
              {save.isPending ? "Creating checklist…" : "Create and activate"}
            </Button>
          </>
        }
      >
        <fieldset className="flex flex-col gap-1">
          <legend className="mb-2 text-sm font-medium text-text">Checks</legend>
          <ul className="flex flex-col">
            {STARTER_CHECKLIST.map((check) => {
              const id = `checklist-${check.check_key}`;
              return (
                <li key={check.check_key} className="border-b border-border last:border-b-0">
                  <label
                    htmlFor={id}
                    className="flex min-h-11 cursor-pointer items-center gap-3 py-2 text-sm text-text"
                  >
                    <input
                      id={id}
                      type="checkbox"
                      className="size-4 shrink-0 accent-accent"
                      checked={included.has(check.check_key)}
                      onChange={(e) => toggle(check.check_key, e.target.checked)}
                      disabled={save.isPending}
                    />
                    <IconChip icon={checkIcon(check.kind)} size="sm" />
                    <span className="min-w-0 flex-1">{check.label}</span>
                    <Badge>{levelWords(check.level)}</Badge>
                  </label>
                </li>
              );
            })}
          </ul>
          {noneChosen ? (
            <p role="alert" className="text-sm text-danger">
              Choose at least one check.
            </p>
          ) : null}
        </fieldset>

        <Field label="Required sign-offs" error={signoffError}>
          {(control) => (
            <Input
              {...control}
              type="number"
              inputMode="numeric"
              min={0}
              max={MAX_SIGNOFFS}
              step={1}
              value={signoffs}
              onChange={(e) => setSignoffs(e.target.value)}
              disabled={save.isPending}
              className="w-16"
            />
          )}
        </Field>

        {save.isError ? <InlineError message={checklistFailure(save.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}
