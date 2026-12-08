//! Needs you on Home (requirements 2.1 and 7.9): the first five rows and how many
//! wait in all. The Inbox shows every row.

import { Badge, buttonVariants, SectionTitle } from "@finops/ui/primitives";

import { useNeedsYouPreview } from "../../lib/needs-you-hooks";
import { Link } from "../../lib/router";
import { NeedsYouList } from "../tasks/NeedsYouList";

export function NeedsYou(): React.JSX.Element {
  const state = useNeedsYouPreview();
  return (
    <section aria-labelledby="needs-you-title" className="flex flex-col gap-4">
      <SectionTitle
        icon="tasks"
        id="needs-you-title"
        aside={
          <>
            {state.count > 0 ? <Badge tone="neutral">{`${state.count} waiting`}</Badge> : null}
            {state.count > state.items.length ? (
              <Link
                href="/app/tasks"
                data-slot="button"
                className={buttonVariants({ variant: "ghost", size: "compact" })}
              >
                {`See all ${state.count}`}
              </Link>
            ) : null}
          </>
        }
      >
        Needs you
      </SectionTitle>
      <NeedsYouList compact state={state} emptyMessage="Nothing waiting." />
    </section>
  );
}
