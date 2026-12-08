//! A whole page shown as a tab's body. Its actions still go to the shared
//! header; its title does not, because the header keeps the host page's.

import { useCallback, useContext, useMemo, useState } from "react";
import { PageHeaderSlotContext } from "@finops/ui";

export function EmbeddedPage({ children }: { children: React.ReactNode }): React.JSX.Element {
  const shell = useContext(PageHeaderSlotContext);
  const [claims, setClaims] = useState<string[]>([]);
  const claim = useCallback((id: string) => {
    setClaims((held) => [...held, id]);
    return () => setClaims((held) => held.filter((other) => other !== id));
  }, []);
  const slot = useMemo(
    () => (shell ? { title: null, actions: shell.actions, owner: claims[0] ?? null, claim } : null),
    [shell, claims, claim],
  );
  return <PageHeaderSlotContext.Provider value={slot}>{children}</PageHeaderSlotContext.Provider>;
}
