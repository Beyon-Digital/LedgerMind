//! People who claim expenses: contacts with the payee role, and adding one, as
//! the web's employee picker does.

import type { CallOptions } from "@finops/api-client";

import type { PartyRow } from "./contacts";
import { readPage } from "./items";
import { workspaceKeys } from "./query";
import { runSalesCommand } from "./sales";

export const employeeKey = (tenant: string) =>
  [...workspaceKeys.contacts(tenant), "employees"] as const;

const PAGES = 10;

export async function listEmployees(
  options: CallOptions = {},
): Promise<PartyRow[]> {
  const people: PartyRow[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < PAGES; page += 1) {
    const next = await readPage<PartyRow>(
      "commercial/search_parties",
      { role: "PAYEE", limit: 100, cursor },
      options,
    );
    people.push(...next.items);
    if (!next.next_cursor) break;
    cursor = next.next_cursor;
  }
  return people;
}

/** Adds the person and returns their id. */
export async function createEmployee(
  input: { name: string; email: string | null },
  key: string,
): Promise<string> {
  const out = await runSalesCommand(
    "commercial.party.create",
    {
      display_name: input.name,
      party_kind: "PERSON",
      external_ref: null,
      notes: "",
      roles: ["PAYEE"],
      addresses: [],
      channels: input.email
        ? [
            {
              channel_key: "primary-email",
              channel: "EMAIL",
              channel_value: input.email,
              is_primary: true,
            },
          ]
        : [],
      tax_identities: [],
    },
    key,
    null,
  );
  return typeof out.party_id === "string" ? out.party_id : "";
}
