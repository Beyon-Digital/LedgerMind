import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AtSign } from "lucide-react";
import {
  Button,
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@finops/ui/primitives";

import type { RecordRef } from "../../app/copilot-record";
import { accountingApi } from "../../lib/accounting-api";
import { activeTenantId } from "../../lib/active-workspace";
import { moneyOutReads, type Bill } from "../money-out/api";

/** References one message may carry. The server allows 32; a message that cites
 * more than a few records is usually one the person should split. */
export const MAX_REFERENCES = 8;

interface Option {
  record: RecordRef;
  /** The line under the name: what tells two records of one name apart. */
  detail: string;
}

type KindTab = "party" | "bill";

const TABS: { kind: KindTab; label: string }[] = [
  { kind: "party", label: "Contacts" },
  { kind: "bill", label: "Bills" },
];

/** The text a search matches against, lower-cased once per option. */
export function matches(option: Option, query: string): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  return `${option.record.label} ${option.detail}`.toLowerCase().includes(needle);
}

/** Records already referenced are left out, so a person cannot add one twice. */
export function selectable(
  options: readonly Option[],
  chosen: readonly RecordRef[],
  query: string,
): Option[] {
  const taken = new Set(chosen.map((r) => `${r.kind}:${r.id}`));
  return options.filter(
    (option) => !taken.has(`${option.record.kind}:${option.record.id}`) && matches(option, query),
  );
}

export function billOption(bill: Bill, partyName: string | undefined): Option {
  const name = bill.vendor_reference.trim() || "Bill";
  return {
    record: { kind: "bill", id: bill.bill_id, label: partyName ? `${name} · ${partyName}` : name },
    detail: `${bill.currency} ${bill.declared_total} · ${bill.lifecycle.toLowerCase()}`,
  };
}

/**
 * "Reference a record" in the composer: the person picks the contacts and bills
 * Copilot should read with the message. The server re-checks each one (it must
 * exist, be visible and be readable by the caller), so the list here is only a
 * convenience, never the authority.
 */
export function ReferencePicker({
  chosen,
  disabled = false,
  onAdd,
}: {
  chosen: readonly RecordRef[];
  disabled?: boolean;
  onAdd: (record: RecordRef) => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<KindTab>("party");
  const [query, setQuery] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const tenant = activeTenantId() ?? "default";
  const full = chosen.length >= MAX_REFERENCES;

  useEffect(() => {
    if (open) search.current?.focus();
    else setQuery("");
  }, [open, tab]);

  const parties = useQuery({
    queryKey: ["copilot-reference", tenant, "party"],
    enabled: open && tab === "party",
    staleTime: 60_000,
    queryFn: ({ signal }) => accountingApi.contacts({ signal }),
  });
  const bills = useQuery({
    queryKey: ["copilot-reference", tenant, "bill"],
    enabled: open && tab === "bill",
    staleTime: 60_000,
    queryFn: async ({ signal }) => {
      const [page, contacts] = await Promise.all([
        moneyOutReads.listBills({ limit: 100 }, { signal }),
        accountingApi.contacts({ kind: "VENDOR", signal }),
      ]);
      const names = new Map(contacts.contacts.map((c) => [c.party_id ?? c.id, c.name]));
      return page.items.map((bill) => billOption(bill, names.get(bill.party_id)));
    },
  });

  const options: Option[] = useMemo(() => {
    if (tab === "party")
      return (parties.data?.contacts ?? [])
        .filter((c) => c.party_id && c.is_active)
        .map((c) => ({
          record: { kind: "party" as const, id: c.party_id as string, label: c.name },
          detail: [c.kind === "VENDOR" ? "Supplier" : "Customer", c.email].filter(Boolean).join(" · "),
        }));
    return bills.data ?? [];
  }, [tab, parties.data, bills.data]);

  const shown = selectable(options, chosen, query).slice(0, 50);
  const active = tab === "party" ? parties : bills;

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          aria-label="Reference a record"
          disabled={disabled || full}
          title={full ? `A message can reference up to ${MAX_REFERENCES} records.` : undefined}
        >
          <AtSign />
        </Button>
      </PopoverTrigger>
      <PopoverContent aria-label="Reference a record" className="lm-reference-picker">
        <div role="tablist" aria-label="Record kind" className="lm-reference-tabs">
          {TABS.map((item) => (
            <button
              key={item.kind}
              type="button"
              role="tab"
              aria-selected={tab === item.kind}
              onClick={() => setTab(item.kind)}
            >
              {item.label}
            </button>
          ))}
        </div>
        <input
          ref={search}
          type="search"
          aria-label="Search records"
          placeholder="Search by name or reference"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <div className="lm-reference-list" role="listbox" aria-label="Records">
          {active.isLoading ? (
            <p role="status">Loading…</p>
          ) : active.error ? (
            <p role="alert">Records could not be loaded. Close this and try again.</p>
          ) : shown.length === 0 ? (
            <p role="status">{query ? "No record matches that search." : "No records yet."}</p>
          ) : (
            shown.map((option) => (
              <button
                key={`${option.record.kind}:${option.record.id}`}
                type="button"
                role="option"
                aria-selected={false}
                onClick={() => {
                  onAdd(option.record);
                  setOpen(false);
                }}
              >
                <span>{option.record.label}</span>
                {option.detail ? <small>{option.detail}</small> : null}
              </button>
            ))
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
