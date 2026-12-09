//! A section of Home: a heading that is itself the way to the full page, when
//! there is one.

import { ChevronRight } from "@finops/ui/icons";
import type { IconName } from "@finops/icons";
import { SectionTitle } from "@finops/ui/primitives";

import { Link } from "../../lib/router";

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
      className="flex min-w-0 flex-col gap-4 rounded-card border border-border bg-surface p-4"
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
