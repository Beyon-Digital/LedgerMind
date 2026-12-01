//! Settings > Email-in: the workspace's own address for supplier bills and
//! the senders whose mail it accepts. A message is accepted only when it is
//! sent to this address, from a listed sender, and the sender's mail server
//! confirms the domain; its attachments then appear in Documents. Only
//! people who manage documents can see or change this.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, Plus, RefreshCw } from "lucide-react";
import { ApiError } from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EmptyState,
  Field,
  InlineError,
  Input,
  Skeleton,
} from "@finops/ui/primitives";

import {
  InboundEmailError,
  addInboundSender,
  getInboundEmail,
  looksLikeAddress,
  newAttempt,
  removeInboundSender,
  replaceInboundAddress,
  type InboundFailure,
} from "../../lib/inbound-email";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";

const PROBLEM: Record<InboundFailure, string> = {
  forbidden: "You don’t have permission to change this. Ask a workspace owner for access.",
  invalid: "Enter one email address, like ap@supplier.com.",
  gone: "That sender was already removed. The list is up to date.",
  failed: "Could not save this. Nothing was changed, so you can try again.",
};

const problemOf = (e: unknown): string =>
  PROBLEM[e instanceof InboundEmailError ? e.kind : "failed"];

const isForbidden = (e: unknown): boolean => e instanceof ApiError && e.status === 403;

function useInboundEmailSettings() {
  const tenant = useActiveTenant();
  const queryKey = workspaceKeys.inboundEmail(tenant);
  const settings = useQuery({
    queryKey,
    staleTime: stale.feed,
    queryFn: ({ signal }) => getInboundEmail({ signal }),
    retry: false,
  });
  return { settings, queryKey };
}

/** Email-in as one closed disclosure. Where it cannot work (the mailbox is not
 * set up here, or this person may not change it) there is nothing to open. */
export function EmailInSection(): React.JSX.Element | null {
  const { settings } = useInboundEmailSettings();
  if (settings.isError && isForbidden(settings.error)) return null;
  if (settings.data && !settings.data.enabled) return null;
  return (
    <Disclosure summary="Email-in">
      <InboundEmailPanel />
    </Disclosure>
  );
}

export function InboundEmailPanel(): React.JSX.Element {
  const queryClient = useQueryClient();
  const { settings, queryKey } = useInboundEmailSettings();
  const [draft, setDraft] = useState("");
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [problem, setProblem] = useState("");
  const [announce, setAnnounce] = useState("");
  const [confirmOpen, setConfirmOpen] = useState(false);
  // One attempt id per click, kept across a retry of that same click.
  const [addAttempt, setAddAttempt] = useState(newAttempt);

  const refresh = () => queryClient.invalidateQueries({ queryKey });

  const add = useMutation({
    mutationFn: (address: string) => addInboundSender(address, addAttempt),
    onMutate: () => {
      setProblem("");
      setFieldError(null);
    },
    onSuccess: (_v, address) => {
      setDraft("");
      setAddAttempt(newAttempt());
      setAnnounce(`${address.trim().toLowerCase()} added`);
    },
    onError: (e) => {
      if (e instanceof InboundEmailError && e.kind === "invalid") setFieldError(problemOf(e));
      else setProblem(problemOf(e));
    },
    onSettled: () => refresh(),
  });
  const remove = useMutation({
    mutationFn: (address: string) => removeInboundSender(address, newAttempt()),
    onMutate: () => setProblem(""),
    onSuccess: (_v, address) => setAnnounce(`${address} removed`),
    onError: (e) => setProblem(problemOf(e)),
    onSettled: () => refresh(),
  });
  const replace = useMutation({
    mutationFn: () => replaceInboundAddress(newAttempt()),
    onMutate: () => setProblem(""),
    onSuccess: () => {
      setConfirmOpen(false);
      setAnnounce("New address created");
    },
    onError: (e) => {
      setConfirmOpen(false);
      setProblem(problemOf(e));
    },
    onSettled: () => refresh(),
  });

  if (settings.isPending) {
    return (
      <div className="flex flex-col gap-3" aria-busy="true" aria-label="Loading email-in">
        <Skeleton className="h-10" />
        <Skeleton className="h-10" />
      </div>
    );
  }
  if (settings.isError) {
    if (isForbidden(settings.error)) {
      return <p className="text-sm text-text-2">Only document managers can change email-in.</p>;
    }
    return (
      <InlineError
        message="We couldn't load email-in. Try again."
        action={
          <Button variant="secondary" size="compact" onClick={() => void settings.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  const data = settings.data;
  if (!data.enabled) {
    return <EmptyState message="Email-in isn’t available." />;
  }
  const address = data.route?.address ?? null;

  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    if (!looksLikeAddress(draft)) {
      setFieldError(PROBLEM.invalid);
      return;
    }
    add.mutate(draft.trim());
  };

  const copy = async () => {
    if (!address) return;
    try {
      await navigator.clipboard.writeText(address);
      setAnnounce("Address copied");
    } catch {
      setAnnounce("Select the address and copy it with your keyboard.");
    }
  };

  return (
    <div className="flex flex-col gap-8">
      <p role="status" className="sr-only">
        {announce}
      </p>
      {problem ? <InlineError message={problem} /> : null}

      <section aria-labelledby="email-in-address" className="flex flex-col gap-3">
        <h3 id="email-in-address" className="text-base font-medium text-text">
          Your address
        </h3>
        {address ? (
          <>
            <p className="break-all text-base text-text" data-testid="email-in-address">
              {address}
            </p>
            <p className="text-sm text-text-2">Forward supplier bills here.</p>
            <div className="flex flex-wrap gap-2">
              <Button variant="secondary" onClick={() => void copy()}>
                <Copy aria-hidden="true" />
                Copy address
              </Button>
              <Dialog open={confirmOpen} onOpenChange={setConfirmOpen}>
                <Button variant="destructive" onClick={() => setConfirmOpen(true)}>
                  <RefreshCw aria-hidden="true" />
                  Replace address
                </Button>
                <DialogContent
                  title="Replace your address?"
                  description="Mail to the old address is refused."
                  footer={
                    <>
                      <DialogClose asChild>
                        <Button variant="secondary">Cancel</Button>
                      </DialogClose>
                      <Button
                        variant="destructive-confirm"
                        disabled={replace.isPending}
                        onClick={() => replace.mutate()}
                      >
                        {replace.isPending ? "Replacing…" : "Replace address"}
                      </Button>
                    </>
                  }
                />
              </Dialog>
            </div>
          </>
        ) : (
          <EmptyState
            message="No email-in address yet."
            action={
              <Button
                variant="primary"
                disabled={replace.isPending}
                onClick={() => replace.mutate()}
              >
                <Plus aria-hidden="true" />
                {replace.isPending ? "Creating…" : "Create address"}
              </Button>
            }
          />
        )}
      </section>

      <section aria-labelledby="email-in-senders" className="flex flex-col gap-3">
        <div className="flex flex-col gap-1">
          <h3 id="email-in-senders" className="text-base font-medium text-text">
            Verified senders
          </h3>
        </div>
        <form className="flex flex-wrap items-end gap-2" onSubmit={submit} noValidate>
          <Field label="Sender email" error={fieldError} className="min-w-0 flex-1">
            {({ id, invalid, ...aria }) => (
              <Input
                {...aria}
                id={id}
                invalid={invalid}
                type="email"
                autoComplete="off"
                value={draft}
                onChange={(e) => {
                  setDraft(e.target.value);
                  setFieldError(null);
                }}
              />
            )}
          </Field>
          <Button
            type="submit"
            variant={address ? "primary" : "secondary"}
            disabled={add.isPending || draft.trim() === ""}
          >
            <Plus aria-hidden="true" />
            {add.isPending ? "Adding…" : "Add sender"}
          </Button>
        </form>
        {data.senders.length === 0 ? (
          <EmptyState message="No verified senders yet." />
        ) : (
          <ul
            aria-label="Verified senders"
            className="flex flex-col divide-y divide-border border-y border-border"
          >
            {data.senders.map((sender) => {
              const pending = remove.isPending && remove.variables === sender.address;
              return (
                <li
                  key={sender.sender_id}
                  className="flex min-h-11 items-center justify-between gap-4 py-2"
                >
                  <span className="min-w-0 break-all text-sm text-text">{sender.address}</span>
                  <Button
                    variant="ghost"
                    size="compact"
                    disabled={pending}
                    aria-label={`Remove ${sender.address}`}
                    onClick={() => remove.mutate(sender.address)}
                  >
                    {pending ? "Removing…" : "Remove"}
                  </Button>
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </div>
  );
}
