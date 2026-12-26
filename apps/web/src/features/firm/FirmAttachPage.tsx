//! `/app/firm/attach?token=...`: where a workspace's owner lands from a firm's
//! client link. It names the firm, lets the owner pick one of the workspaces
//! they own and the highest role the firm's people may hold there, and
//! attaches. The sign-in gate remembers the full return path (query included),
//! so the token survives sign-in. The token is single use: it is spent only by
//! Attach, and is never put in the query cache or storage.
//!
//! Expression: calm. The firm's name leads; the one action is Attach; the end
//! of the flow is the completion mark with one next step.

import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FIRM_CLIENT_ROLES, firmApi } from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import {
  Button,
  ChoiceTiles,
  CompletionHero,
  EmptyState,
  Field,
  IconChip,
  InlineError,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate, replace } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { workspaceLabel } from "../../lib/workspace-order";
import { initialsOf, roleIcon, roleLabel } from "../settings/team-roles";
import {
  DEAD_LINK,
  GENERIC_ERROR,
  firmErrorMessage,
  firmKeys,
  isForbidden,
  linkFailure,
  namedLinkFailure,
  type LinkFailure,
} from "./api";

const TITLE = "Attach a firm";
const PAGE = "mx-auto flex w-full max-w-md flex-col gap-4 py-6";
const HOME = "/app/home";
const JOIN_LINK = "This link invites a person to join a firm.";
const ROLES = FIRM_CLIENT_ROLES.map((value) => ({
  value: value as string,
  label: roleLabel(value),
  icon: roleIcon(value),
}));

type Link =
  | { kind: "missing" }
  | { kind: "loading" }
  | { kind: "ready"; firm: { id: string; name: string } }
  | { kind: "failed"; why: LinkFailure };

function GoHome(): React.JSX.Element {
  return (
    <div>
      <Button variant="secondary" onClick={() => navigate(HOME)}>
        Go to Home
      </Button>
    </div>
  );
}

/** A refused Attach: the link, or the workspace that was chosen. */
function attachRefusal(error: unknown): string {
  switch (namedLinkFailure(error)) {
    case "not_owner":
      return "You don’t own that workspace. Choose another.";
    case "wrong_kind":
      return JOIN_LINK;
    case "dead":
      return DEAD_LINK;
    default:
      // No reason given: it may be either of them.
      return isForbidden(error)
        ? "We couldn’t attach the firm. The link may have been used or expired, or that workspace is not yours."
        : firmErrorMessage(error, "attach");
  }
}

function AttachForm({
  token,
  onAttached,
}: {
  token: string;
  onAttached: (workspace: string) => void;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const active = useActiveTenant();
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  // Only a workspace the person owns directly: a firm's person never owns one.
  const owned = useMemo(
    () =>
      (tenants.data?.tenant_mappings ?? [])
        .filter((mapping) => mapping.role === "COMPANY_OWNER" && !mapping.firm)
        .map((mapping) => ({ value: mapping.tenant_id, label: workspaceLabel(mapping) }))
        .sort((a, b) => a.label.localeCompare(b.label)),
    [tenants.data],
  );
  const [picked, setPicked] = useState<string | null>(null);
  const [role, setRole] = useState<string>("FINANCE_MANAGER");
  // The open workspace when it is theirs, else the only one they own.
  const tenant =
    picked ??
    owned.find((option) => option.value === active)?.value ??
    (owned.length === 1 ? (owned[0]?.value ?? null) : null);

  const attach = useMutation({
    mutationFn: (tenantId: string) =>
      firmApi.acceptClientLink(token, { tenant_id: tenantId, highest_role: role }),
    onSuccess: (_done, tenantId) => {
      void queryClient.invalidateQueries({ queryKey: firmKeys.ofWorkspace(tenantId) });
      onAttached(owned.find((option) => option.value === tenantId)?.label ?? "your workspace");
    },
  });

  if (tenants.isPending) {
    return (
      <div role="status" aria-label="Loading your workspaces" className="flex flex-col gap-2">
        <Skeleton className="h-10 w-full" />
        <Skeleton className="h-10 w-full" />
      </div>
    );
  }
  if (tenants.isError) {
    return (
      <InlineError
        message="We couldn’t load your workspaces."
        action={
          <Button size="compact" onClick={() => void tenants.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  if (owned.length === 0) {
    return (
      <EmptyState
        icon="workspace"
        message="Only a workspace’s owner can attach a firm, and you do not own one."
        action={<GoHome />}
      />
    );
  }
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (tenant && !attach.isPending) attach.mutate(tenant);
      }}
    >
      <Field label="Workspace">
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={tenant}
            onValueChange={setPicked}
            options={owned}
            disabled={attach.isPending}
          />
        )}
      </Field>
      <div className="flex flex-col gap-2">
        <span className="text-sm font-medium text-text">Highest role</span>
        <ChoiceTiles<string>
          label="Highest role"
          value={role}
          options={ROLES}
          onChange={setRole}
          disabled={attach.isPending}
          className="grid-cols-2 md:grid-cols-2 lg:grid-cols-2"
        />
      </div>
      {attach.isError ? <InlineError message={attachRefusal(attach.error)} /> : null}
      <div>
        <Button type="submit" variant="primary" pending={attach.isPending} disabled={!tenant}>
          Attach
        </Button>
      </div>
    </form>
  );
}

export function FirmAttachPage(): React.JSX.Element {
  // Read once: the address bar is cleared after the firm is attached.
  const [token] = useState<string | null>(() =>
    new URLSearchParams(window.location.search).get("token"),
  );
  const [link, setLink] = useState<Link>(token ? { kind: "loading" } : { kind: "missing" });
  const [attempt, setAttempt] = useState(0);
  const [attached, setAttached] = useState<{ firm: string; workspace: string } | null>(null);

  // Looking a link up spends nothing, so it may be asked again.
  useEffect(() => {
    if (!token) return;
    const controller = new AbortController();
    firmApi
      .clientLink(token, { signal: controller.signal })
      .then((firm) => setLink({ kind: "ready", firm }))
      .catch((error: unknown) => {
        if (controller.signal.aborted) return;
        setLink({ kind: "failed", why: linkFailure(error) });
      });
    return () => controller.abort();
  }, [token, attempt]);

  if (attached) {
    return (
      <div className={PAGE}>
        <PageHeader title={TITLE} />
        <CompletionHero
          as="h2"
          title={`${attached.firm} is attached`}
          detail={attached.workspace}
          primary={
            <Button variant="primary" onClick={() => navigate(HOME)}>
              Go to Home
            </Button>
          }
        />
      </div>
    );
  }

  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      {link.kind === "loading" ? (
        <p role="status" className="text-base text-text-2">
          Checking the link…
        </p>
      ) : link.kind === "missing" ? (
        <EmptyState
          icon="link"
          message="This link is incomplete. Ask the firm for a new one."
          action={<GoHome />}
        />
      ) : link.kind === "failed" ? (
        link.why === "wrong_kind" ? (
          <EmptyState
            icon="link"
            message={JOIN_LINK}
            action={
              <Button
                variant="primary"
                onClick={() => replace(`/app/firm/join?token=${encodeURIComponent(token ?? "")}`)}
              >
                Join the firm
              </Button>
            }
          />
        ) : link.why !== null ? (
          <>
            <InlineError message={DEAD_LINK} />
            <GoHome />
          </>
        ) : (
          <InlineError
            message={GENERIC_ERROR}
            action={
              <Button
                size="compact"
                onClick={() => {
                  setLink({ kind: "loading" });
                  setAttempt((count) => count + 1);
                }}
              >
                Try again
              </Button>
            }
          />
        )
      ) : (
        <>
          <div className="flex items-center gap-3">
            <IconChip initials={initialsOf(link.firm.name)} size="lg" />
            <h2 className="m-0 min-w-0 text-xl font-semibold text-text">{link.firm.name}</h2>
          </div>
          <AttachForm
            token={token ?? ""}
            onAttached={(workspace) => {
              setAttached({ firm: link.firm.name, workspace });
              // The token is spent: take it out of the address bar and history.
              replace("/app/firm/attach");
            }}
          />
        </>
      )}
    </div>
  );
}
