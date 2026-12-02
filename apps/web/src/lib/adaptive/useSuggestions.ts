import { useMemo, useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";

import { getDeniedOperations } from "../preferences";
import { stale, workspaceKeys } from "../query";
import { useActiveTenant } from "../ui-hooks";
import { ACTIONS } from "./actions";
import { rank, type Suggestions } from "./rank";
import { SCREENS } from "./screens";
import { readMemory, subscribeMemory } from "./store";

const NOTHING_DENIED: ReadonlySet<string> = new Set();

/** The actions to suggest on a screen, or `null` on a screen that suggests none.
 * New data re-ranks them; the person's own taps are read when the screen opens,
 * so nothing moves under their finger. */
export function useSuggestions(path: string): Suggestions | null {
  const screen = SCREENS[path];
  const tenant = useActiveTenant();
  const facts = useSyncExternalStore(subscribeMemory, () => readMemory(tenant).facts);
  const denied = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "denied-operations"],
    staleTime: stale.tenants,
    enabled: !!screen,
    queryFn: ({ signal }) => getDeniedOperations({ signal }),
  });
  // Read once per screen, not on every record: see above.
  const visits = useMemo(() => readMemory(tenant).visits, [tenant, path]);
  return useMemo(
    () =>
      screen
        ? rank({
            actions: ACTIONS,
            screen: path,
            area: screen.area,
            owned: screen.owned ?? [],
            facts,
            visits,
            denied: denied.data ?? NOTHING_DENIED,
            now: Date.now(),
          })
        : null,
    [screen, path, facts, visits, denied.data],
  );
}
