import { Tab, TabList } from "@astryxdesign/core/TabList";
import { CreditCard, Layers } from "lucide-react";

import { useBreakpoint } from "@/lib/breakpoint";
import { navigate } from "@/lib/router";

/**
 * Subscriptions and plans share one "Billing" tab on phones and tablets, so this
 * switcher sits at the top of both. Desktop has both in the sidebar instead.
 */
export function BillingTabs({ current }: { current: "subscriptions" | "plans" }) {
  const layout = useBreakpoint();
  if (layout === "desktop") return null;
  return (
    <TabList
      value={current}
      onChange={(value) => navigate(value === "plans" ? "/plans" : "/subscriptions")}
      hasDivider
      role="tablist"
    >
      <Tab value="subscriptions" label="Subscriptions" icon={<CreditCard aria-hidden="true" />} />
      <Tab value="plans" label="Plans and prices" icon={<Layers aria-hidden="true" />} />
    </TabList>
  );
}
