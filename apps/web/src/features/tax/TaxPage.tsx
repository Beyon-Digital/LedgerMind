import { useId, useState } from "react";
import type { KeyboardEvent } from "react";
import { Icon, PageHeader } from "@finops/ui";
import { useActiveTenant } from "../../lib/ui-hooks";
import { TaxPackInspector } from "./TaxPackInspector";
import { TaxSetupPanel } from "./TaxSetupPanel";
import "./tax.css";
import { GstReturnPanel } from "./GstReturnPanel";

export function TaxPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  return <TaxWorkspace tenant={tenant} />;
}

function TaxWorkspace({ tenant }: { tenant: string }): React.JSX.Element {
  const [tab, setTab] = useState(0);
  const id = useId();
  const tabs = [
    { label: "Prepare GST", icon: "tax" },
    { label: "Your tax setup", icon: "settings" },
    { label: "Installed rule packs", icon: "book" },
  ] as const;
  const changeWithKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    let next: number | undefined;
    if (event.key === "ArrowRight") next = (tab + 1) % tabs.length;
    if (event.key === "ArrowLeft") next = (tab + tabs.length - 1) % tabs.length;
    if (event.key === "Home") next = 0;
    if (event.key === "End") next = tabs.length - 1;
    if (next === undefined) return;
    event.preventDefault();
    setTab(next);
    document.getElementById(id + "-tab-" + next)?.focus();
  };
  return (
    <div className="lm-page lm-tax-page">
      <PageHeader title="Taxes" subtitle="Your profile, the right rules, and a clear next step." />
      <div className="lm-tax-tabs" role="tablist" aria-label="Tax workspace">
        {tabs.map(({ label, icon }, index) => (
          <button
            key={label}
            id={id + "-tab-" + index}
            type="button"
            role="tab"
            aria-selected={tab === index}
            aria-controls={id + "-panel-" + index}
            tabIndex={tab === index ? 0 : -1}
            onKeyDown={changeWithKey}
            onClick={() => setTab(index)}
          >
            <Icon name={icon} size={17} />
            {label}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={id + "-panel-" + tab} aria-labelledby={id + "-tab-" + tab}>
        {tab === 0 ? (
          <GstReturnPanel key={tenant} tenant={tenant} />
        ) : tab === 1 ? (
          <TaxSetupPanel key={tenant} tenant={tenant} />
        ) : (
          <TaxPackInspector />
        )}
      </div>
    </div>
  );
}
