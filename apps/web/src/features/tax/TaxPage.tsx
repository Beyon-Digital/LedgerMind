import { useId, useState } from "react";
import type { KeyboardEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { taxV2Api } from "@finops/api-client";
import { Icon, PageHeader } from "@finops/ui";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { taxTabs, type TaxTabKey } from "./tax-model";
import { TaxSetupPanel } from "./TaxSetupPanel";
import "./tax.css";
import { ReturnsCalendar } from "../gst-returns/ReturnsCalendar";
import { GstReturnPanel } from "./GstReturnPanel";

export function TaxPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  return <TaxWorkspace tenant={tenant} />;
}

function TaxWorkspace({ tenant }: { tenant: string }): React.JSX.Element {
  const [chosen, setChosen] = useState<TaxTabKey | null>(null);
  const id = useId();
  // Same keys as the setup panel, so these reads are shared, not repeated.
  const profile = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "profile"],
    queryFn: ({ signal }) => taxV2Api.profile({ signal }),
    staleTime: stale.tax,
  });
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.tenants,
  });
  const country = profile.data?.country ?? preferences.data?.country ?? null;
  const loading = !country && (profile.isPending || preferences.isPending);
  const tabs = taxTabs(country, loading);
  const tab = tabs.find((entry) => entry.key === chosen)?.key ?? tabs[0]!.key;
  const index = tabs.findIndex((entry) => entry.key === tab);
  const changeWithKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    let next: number | undefined;
    if (event.key === "ArrowRight") next = (index + 1) % tabs.length;
    if (event.key === "ArrowLeft") next = (index + tabs.length - 1) % tabs.length;
    if (event.key === "Home") next = 0;
    if (event.key === "End") next = tabs.length - 1;
    if (next === undefined) return;
    event.preventDefault();
    setChosen(tabs[next]!.key);
    document.getElementById(id + "-tab-" + tabs[next]!.key)?.focus();
  };
  return (
    <div className="lm-page lm-tax-page">
      <PageHeader title={tabs.some((entry) => entry.key === "returns") ? "GST" : "Tax"} />
      <div className="lm-tax-tabs" role="tablist" aria-label="Tax area">
        {tabs.map(({ key, label, icon }) => (
          <button
            key={key}
            id={id + "-tab-" + key}
            type="button"
            role="tab"
            aria-selected={tab === key}
            aria-controls={id + "-panel-" + key}
            tabIndex={tab === key ? 0 : -1}
            onKeyDown={changeWithKey}
            onClick={() => setChosen(key)}
          >
            <Icon name={icon} size={17} />
            {label}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={id + "-panel-" + tab} aria-labelledby={id + "-tab-" + tab}>
        {tab === "returns" ? (
          <ReturnsCalendar key={tenant} onSetUp={() => setChosen("setup")} />
        ) : tab === "papers" ? (
          <GstReturnPanel key={tenant} tenant={tenant} />
        ) : (
          <TaxSetupPanel key={tenant} tenant={tenant} />
        )}
      </div>
    </div>
  );
}
