//! Needs you on Home (requirements 2.1 and 7.9): the first five rows and how many
//! wait in all. Tasks shows every row.

import { Badge, Button, buttonVariants } from "@finops/ui/primitives";

import { useHandToCopilot } from "../../app/copilot-context";
import { useNeedsYouPreview } from "../../lib/needs-you-hooks";
import { Link } from "../../lib/router";
import { NeedsYouList } from "../tasks/NeedsYouList";

export function NeedsYou(): React.JSX.Element {
  const state = useNeedsYouPreview();
  const { handDocument } = useHandToCopilot();
  return (
    <section aria-labelledby="needs-you-title" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-3">
        <h2 id="needs-you-title" className="m-0 text-xl font-semibold text-text">
          Needs you
        </h2>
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
      </div>
      <NeedsYouList
        compact
        state={state}
        emptyMessage="Nothing is waiting on you."
        emptyAction={
          <Button size="compact" onClick={handDocument}>
            Hand Copilot a document
          </Button>
        }
      />
    </section>
  );
}
