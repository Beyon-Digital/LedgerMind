import { useId, useState } from "react";
import type { KeyboardEvent } from "react";
import { PageHeader } from "@finops/ui";
import { useActiveTenant } from "../../lib/ui-hooks";
import { TaxPackInspector } from "./TaxPackInspector";
import { TaxSetupPanel } from "./TaxSetupPanel";
import "./tax.css";

export function TaxPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  return <TaxWorkspace key={tenant} tenant={tenant} />;
}

function TaxWorkspace({ tenant }: { tenant: string }): React.JSX.Element {
  const [tab, setTab] = useState(0);
  const id = useId();
  const labels = ["Your tax setup", "Installed rule packs"];
  const changeWithKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    let next: number | undefined;
    if (event.key === "ArrowRight") next = (tab + 1) % labels.length;
    if (event.key === "ArrowLeft") next = (tab + labels.length - 1) % labels.length;
    if (event.key === "Home") next = 0;
    if (event.key === "End") next = labels.length - 1;
    if (next === undefined) return;
    event.preventDefault();
    setTab(next);
    document.getElementById(id + "-tab-" + next)?.focus();
  };
  return (
    <div className="lm-page lm-tax-page">
      <PageHeader title="Taxes" subtitle="Your profile, the right rules, and a clear next step." />
      <div className="lm-tax-tabs" role="tablist" aria-label="Tax workspace">
        {labels.map((label, index) => (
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
            {label}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={id + "-panel-" + tab} aria-labelledby={id + "-tab-" + tab}>
        {tab === 0 ? <TaxSetupPanel tenant={tenant} /> : <TaxPackInspector />}
      </div>
    </div>
  );
}
