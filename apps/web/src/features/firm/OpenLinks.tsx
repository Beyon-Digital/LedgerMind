//! The firm's links that can still be used, of one kind, each with a way to
//! withdraw it. Nothing is shown while there are none. The address of a link is
//! never here: it is given once, when the link is made.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  firmApi,
  firmRoleLabel,
  relativeWords,
  type Firm,
  type FirmLink,
  type FirmLinkKind,
} from "@finops/api-client";
import { Button, InlineError, SectionTitle, toast } from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { firmErrorMessage, firmKeys, isNotFound } from "./api";

const LINK_WORDS: Record<FirmLinkKind, string> = { MEMBER: "Invite", CLIENT: "Client link" };

function linkName(link: FirmLink): string {
  return link.note?.trim() || LINK_WORDS[link.kind];
}

export function OpenLinks({
  firm,
  kind,
}: {
  firm: Firm;
  kind: FirmLinkKind;
}): React.JSX.Element | null {
  const queryClient = useQueryClient();
  const links = useQuery({
    queryKey: firmKeys.links(firm.id),
    queryFn: ({ signal }) => firmApi.links(firm.id, { signal }),
    enabled: firm.firm_role !== "STAFF",
  });
  const refresh = () => queryClient.invalidateQueries({ queryKey: firmKeys.links(firm.id) });
  const withdraw = useMutation({
    mutationFn: (link: FirmLink) => firmApi.revokeLink(firm.id, link.id),
    onSuccess: async () => {
      await refresh();
      toast.success("Link withdrawn");
    },
    // Used, withdrawn or expired meanwhile: it is not open any more either way.
    onError: (error) => (isNotFound(error) ? refresh() : undefined),
  });
  const open = (links.data ?? []).filter((link) => link.kind === kind);
  if (links.isError) {
    return (
      <InlineError
        message="We couldn’t load the open links."
        action={
          <Button size="compact" onClick={() => void links.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  const gone = withdraw.isError && isNotFound(withdraw.error);
  if (open.length === 0 && !withdraw.isError) return null;
  return (
    <section aria-label="Open links" className="flex flex-col gap-2">
      <SectionTitle icon="link">Open links</SectionTitle>
      {withdraw.isError ? (
        <InlineError
          message={gone ? "That link is no longer open." : firmErrorMessage(withdraw.error, "link")}
        />
      ) : null}
      <ul className="m-0 flex list-none flex-col p-0">
        {open.map((link) => {
          const name = linkName(link);
          const made = formatDate(link.created_at, { month: "short", day: "numeric" });
          return (
            <li
              key={link.id}
              className="flex items-center justify-between gap-3 border-b border-border py-2 last:border-b-0"
            >
              <span className="flex min-w-0 flex-col">
                <span className="truncate text-sm font-medium text-text">{name}</span>
                <span className="text-xs text-text-2">
                  {[
                    link.firm_role ? firmRoleLabel(link.firm_role) : null,
                    made ? `Made ${made}` : null,
                    `Expires ${relativeWords(link.expires_at) ?? "soon"}`,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
              </span>
              <Button
                variant="destructive"
                size="compact"
                aria-label={`Withdraw ${name}`}
                pending={withdraw.isPending && withdraw.variables.id === link.id}
                disabled={withdraw.isPending && withdraw.variables.id !== link.id}
                onClick={() => withdraw.mutate(link)}
              >
                Withdraw
              </Button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
