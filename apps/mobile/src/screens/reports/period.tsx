//! Which days a report covers: a named period, or two days of one's own.

import React, { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { FormField } from "@finops/ui-native";

import { today } from "../../components/command-sheet";
import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import {
  PERIODS,
  presetRange,
  type DateRange,
  type PeriodPreset,
} from "../../lib/report-period";
import { useActiveTenant } from "../../lib/ui-hooks";

export interface Period {
  preset: PeriodPreset;
  range: DateRange;
  choose: (preset: PeriodPreset) => void;
  setRange: (range: DateRange) => void;
}

export function usePeriod(): Period {
  const tenant = useActiveTenant();
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const [preset, setPreset] = useState<PeriodPreset>("this-month");
  const [own, setRange] = useState<DateRange>({ start: "", end: "" });
  const range =
    preset === "custom"
      ? own
      : presetRange(preset, today(), preferences.data?.fiscal_year_start_month);
  return {
    preset,
    range,
    // Other dates start from the ones on screen.
    choose: (next) => {
      if (next === "custom") setRange(range);
      setPreset(next);
    },
    setRange,
  };
}

export function PeriodPicker({
  period: { preset, range, choose, setRange },
}: {
  period: Period;
}): React.JSX.Element {
  return (
    <>
      <SearchPicker
        label="Period"
        placeholder="Choose a period"
        value={preset}
        options={[...PERIODS]}
        onChange={(next) => choose(next as PeriodPreset)}
      />
      {preset === "custom" ? (
        <>
          <FormField label="From">
            <DateField
              value={range.start}
              max={range.end}
              onChange={(start) => setRange({ ...range, start })}
            />
          </FormField>
          <FormField label="To">
            <DateField
              value={range.end}
              min={range.start}
              onChange={(end) => setRange({ ...range, end })}
            />
          </FormField>
        </>
      ) : null}
    </>
  );
}
