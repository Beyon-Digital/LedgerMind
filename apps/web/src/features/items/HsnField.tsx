//! The HSN code of goods or the SAC code of a service, found by its start or by
//! words. The list names four-digit groups; a full 6 or 8 digit code typed by
//! the person can be used as it is, and the server checks it when it is saved.

import { useQuery } from "@tanstack/react-query";
import { indiaTaxApi, type IndiaItemKind } from "@finops/api-client";
import { EntityPicker, Field, type PickerItem } from "@finops/ui/primitives";

import { stale } from "../../lib/query";

const SHAPE = /^\d{4}(\d{2}(\d{2})?)?$/;

async function search(q: string, kind: IndiaItemKind, signal: AbortSignal): Promise<PickerItem[]> {
  const found = await indiaTaxApi.searchHsn({ q, kind, limit: 25 }, { signal });
  const options = found.matches.map((m) => ({ id: m.code, label: m.code, detail: m.description }));
  const typed = q.trim();
  if (!SHAPE.test(typed) || options.some((o) => o.id === typed)) return options;
  const group = found.matches.find((m) => typed.startsWith(m.code));
  return [{ id: typed, label: typed, detail: group?.description ?? "As typed" }, ...options];
}

/** What a code is, from its four-digit group. */
function useCodeWords(code: string, kind: IndiaItemKind): string | null {
  const group = code.slice(0, 4);
  const words = useQuery({
    queryKey: ["hsn", kind, group],
    queryFn: ({ signal }) => indiaTaxApi.searchHsn({ q: group, kind, limit: 5 }, { signal }),
    staleTime: stale.taxPacks,
    enabled: SHAPE.test(code),
  });
  return words.data?.matches.find((m) => m.code === group)?.description ?? null;
}

export function HsnField({
  value,
  kind,
  onChange,
  error,
  disabled,
  required = false,
}: {
  value: string;
  kind: IndiaItemKind;
  onChange: (code: string) => void;
  error?: string | null;
  disabled?: boolean;
  required?: boolean;
}): React.JSX.Element {
  const words = useCodeWords(value, kind);
  const name = kind === "SERVICE" ? "SAC code" : "HSN code";
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <Field label={name} required={required} error={error}>
        {(control) => (
          <EntityPicker<PickerItem>
            {...control}
            value={value ? { id: value, label: value } : null}
            onChange={(next) => onChange(next?.id ?? "")}
            search={(q, signal) => search(q, kind, signal)}
            placeholder="Choose a code"
            searchPlaceholder="Search by code or words"
            emptyText="No code found"
            disabled={disabled}
            clearable
          />
        )}
      </Field>
      {words ? <p className="text-xs text-text-3">{words}</p> : null}
    </div>
  );
}
