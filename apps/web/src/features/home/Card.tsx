//! The container every Home section shares: a heading that is itself the way to
//! the full page, and the loading and failed-with-retry states.

import { ChevronRight } from "lucide-react";
import type { IconName } from "@finops/icons";
import { Button, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";

import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";

export function Card({
  id,
  icon,
  title,
  href,
  aside,
  children,
}: {
  id: string;
  icon: IconName;
  title: string;
  /** Where the heading goes, when the section has a page of its own. */
  href?: string;
  aside?: React.ReactNode;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <section
      aria-labelledby={id}
      className="flex min-w-0 flex-col gap-4 rounded-lg border border-border bg-surface p-4"
    >
      <SectionTitle icon={icon} id={id} aside={aside}>
        {href ? (
          <Link href={href} className="inline-flex min-h-9 items-center gap-1">
            {title}
            <ChevronRight aria-hidden="true" className="size-4 stroke-icon text-text-3" />
          </Link>
        ) : (
          title
        )}
      </SectionTitle>
      {children}
    </section>
  );
}

export interface ReadState {
  isError: boolean;
  isPending: boolean;
  error: unknown;
  refetch: () => unknown;
}

/** A read that has not answered shows a placeholder, never a zero. */
export function CardBody({
  query,
  what,
  children,
}: {
  query: ReadState;
  what: string;
  children: React.ReactNode;
}): React.JSX.Element {
  if (query.isError) {
    return (
      <InlineError
        message={`Couldn’t load ${what}. ${queryError(query.error)}`}
        action={
          <Button size="compact" onClick={() => void query.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  if (query.isPending) {
    return (
      <div role="status" aria-label={`Loading ${what}`} className="flex flex-col gap-3">
        <Skeleton className="h-6 w-full" />
        <Skeleton className="h-12 w-full" />
      </div>
    );
  }
  return <>{children}</>;
}
