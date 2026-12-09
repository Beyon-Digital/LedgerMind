//! The suggested actions above a screen: whatever the data and the person's
//! habits make relevant now, with the rest under "More". Nothing relevant, no row.

import { MoreHorizontal } from "@finops/ui/icons";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@finops/ui/primitives";

import { HAND_DOCUMENT, type Action } from "../lib/adaptive/actions";
import { screenKey } from "../lib/adaptive/screens";
import { recordVisit } from "../lib/adaptive/store";
import { useSuggestions } from "../lib/adaptive/useSuggestions";
import { navigate } from "../lib/router";
import { useActiveTenant } from "../lib/ui-hooks";
import { useHandToCopilot } from "./copilot-context";

export function SuggestedActions({ path }: { path: string }): React.JSX.Element | null {
  const suggestions = useSuggestions(path);
  const tenant = useActiveTenant();
  const { handDocument } = useHandToCopilot();
  if (!suggestions || suggestions.shown.length === 0) return null;
  // A destination is remembered when the screen opens; the hand-off has none.
  const run = (action: Action) => {
    if (action.href) {
      navigate(action.href);
      return;
    }
    recordVisit(tenant, HAND_DOCUMENT, screenKey(path));
    handDocument();
  };
  return (
    <div
      key={path}
      role="group"
      aria-label="Suggested actions"
      data-slot="suggested-actions"
      className="font-spec mx-auto mb-6 flex w-full max-w-app flex-wrap items-center gap-2"
    >
      {suggestions.shown.map(({ action, count }) => (
        <Button key={action.id} size="compact" onClick={() => run(action)}>
          <action.icon aria-hidden="true" className="text-accent" />
          {action.label}
          {count ? (
            <span className="rounded-full bg-surface-2 px-2 text-xs tabular-nums text-text-2">
              {count}
            </span>
          ) : null}
        </Button>
      ))}
      {suggestions.more.length > 0 ? (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon" aria-label="More actions" title="More actions">
              <MoreHorizontal aria-hidden="true" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {suggestions.more.map(({ action }) => (
              <DropdownMenuItem
                key={action.id}
                icon={<action.icon aria-hidden="true" />}
                onSelect={() => run(action)}
              >
                {action.label}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
    </div>
  );
}
