import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider, type UseQueryResult } from "@tanstack/react-query";
import fc from "fast-check";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  configureClientEnvironment,
  resetClientEnvironment,
  type DocumentTaxSource,
  type DraftTaxPreview,
} from "@finops/api-client";

import { LineTaxSection, type LineTaxSectionProps } from "./LineTaxSection";
import { parseTaxRefusal, refusalSentence, taxDateLabel, taxSourceLabel } from "./lineTax";
import { EXP0, GST18, GST5, IGST18, docLine, draftPreview, taxLine } from "./lineTaxFixtures";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

interface Sent {
  op: string;
  payload: Record<string, unknown>;
  book: string | null;
}
let sent: Sent[];
let reply: () => Response;
let client: QueryClient;

const receipt = (state: string, extra: Record<string, unknown> = {}) =>
  json({ ok: true, receipt: { state, ...extra }, effects: [] });

beforeEach(() => {
  sent = [];
  reply = () => receipt("SUCCEEDED", { result: {} });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname.includes("/commands/")) {
        const body = JSON.parse(String(init.body ?? "{}")) as { payload: Record<string, unknown> };
        sent.push({
          op: url.pathname.split("/commands/")[1] ?? "",
          payload: body.payload,
          book: new Headers(init.headers).get("x-book-id"),
        });
        return reply();
      }
      return json({ error: { message: "unmocked" } }, 404);
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

function query(data: DraftTaxPreview): UseQueryResult<DraftTaxPreview> {
  return {
    isPending: false,
    isError: false,
    data,
    error: null,
    refetch: vi.fn(),
  } as unknown as UseQueryResult<DraftTaxPreview>;
}
const loadingQuery = {
  isPending: true,
  isError: false,
  data: undefined,
} as UseQueryResult<DraftTaxPreview>;
function failedQuery(refetch = vi.fn()): UseQueryResult<DraftTaxPreview> {
  return {
    isPending: false,
    isError: true,
    data: undefined,
    error: new Error("Server unavailable"),
    refetch,
  } as unknown as UseQueryResult<DraftTaxPreview>;
}

const TARGET = { headerId: "header-1", version: 7, bookId: "book-1" };

function section(props: Partial<LineTaxSectionProps> & { query: UseQueryResult<DraftTaxPreview> }) {
  const onChanged = props.onChanged ?? vi.fn();
  const ui = (next: Partial<LineTaxSectionProps> = {}) => (
    <QueryClientProvider client={client}>
      <LineTaxSection
        target={TARGET}
        currency="INR"
        lines={[docLine()]}
        action="issue"
        {...props}
        onChanged={onChanged}
        {...next}
      />
    </QueryClientProvider>
  );
  return { ...render(ui()), onChanged, ui };
}

const one = (over = {}) => draftPreview([taxLine(over)]);

describe("states of the section", () => {
  it("shows the layout of the lines while the tax loads", () => {
    section({ query: loadingQuery });
    expect(screen.getByRole("heading", { name: "Tax by line" })).toBeVisible();
    expect(screen.getByRole("status", { name: "Loading tax" })).toBeVisible();
  });

  it("says what went wrong and retries, or stays quiet when the page reports it", async () => {
    const refetch = vi.fn();
    const { unmount } = section({ query: failedQuery(refetch) });
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Couldn’t load the tax for these lines. Server unavailable",
    );
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(refetch).toHaveBeenCalledTimes(1);
    unmount();
    section({ query: failedQuery(), errorShownElsewhere: true });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("heading", { name: "Tax by line" })).toBeNull();
  });

  it("asks for a line when an engaged draft has none", () => {
    section({ query: query(draftPreview([])), lines: [] });
    expect(screen.getByText("Add a line to see its tax.")).toBeVisible();
  });

  it("shows a line of a workspace that does not determine as its code, with no source and no actions", () => {
    section({
      query: query(
        draftPreview(
          [
            taxLine({
              tax_source: "NOT_DETERMINED",
              outcome: null,
              determined_tax_code: null,
              place_of_supply: null,
            }),
          ],
          { engaged: false },
        ),
      ),
    });
    expect(screen.getByText("GST18")).toBeVisible();
    expect(screen.getByText(/CGST 9% \+ SGST 9%/)).toBeVisible();
    expect(screen.queryByText(/Set from item/)).toBeNull();
    expect(screen.queryByRole("button", { name: /Change|Choose/ })).toBeNull();
    expect(screen.queryByText(/Place of supply/)).toBeNull();
    expect(screen.queryByText(/Tax worked out for/)).toBeNull();
  });

  it("shows nothing for a workspace that does not determine and taxes no line", () => {
    const { container } = section({
      query: query(
        draftPreview([taxLine({ tax_source: "NOT_DETERMINED", tax_code: null, components: [] })], {
          engaged: false,
        }),
      ),
    });
    expect(container).toBeEmptyDOMElement();
  });

  it("shows a determined line with its code, rates in words, tax and source", () => {
    section({ query: query(one()) });
    const row = screen.getByRole("listitem");
    expect(within(row).getByText("Line 1")).toBeVisible();
    expect(within(row).getByText(/Consulting services/)).toBeVisible();
    expect(row).toHaveTextContent("GST18 · CGST 9% + SGST 9% · Tax ₹180.00");
    expect(within(row).getByText("Set from item and place of supply")).toBeVisible();
    expect(within(row).getByRole("button", { name: "Change tax for line 1" })).toBeVisible();
  });

  it("shows a reverse-charge line with the tax the business assesses on itself", () => {
    section({
      query: query(
        one({
          tax_code: "RCM18",
          tax: "0.0000",
          gross: "1000.0000",
          charge_basis: "REVERSE_CHARGE",
          self_assessed: "180.0000",
        }),
      ),
    });
    const row = screen.getByRole("listitem");
    expect(row).toHaveTextContent("RCM18 · CGST 9% + SGST 9% · Reverse charge ₹180.00");
    expect(row).not.toHaveTextContent("Tax ₹0.00");
  });

  it("shows an override with its reason and what the books suggested", () => {
    section({
      query: query(
        one({
          tax_source: "OVERRIDE",
          tax_code: "IGST18",
          tax_reason: "Customer ships to Goa",
          components: [
            { name: "IGST", rate: "18", account_number: "2212", tax_amount: "180.0000" },
          ],
        }),
      ),
    });
    expect(screen.getByText("Changed by you")).toBeVisible();
    expect(screen.getByText("Reason: Customer ships to Goa")).toBeVisible();
    expect(screen.getByText("The books suggested GST18.")).toBeVisible();
    expect(screen.getByRole("listitem")).toHaveTextContent("IGST18 · IGST 18%");
  });

  it("shows a manual choice, a line with no tax and a line that mirrors its original", () => {
    section({
      query: query(
        draftPreview([
          taxLine({
            line_key: "line-1",
            tax_source: "MANUAL",
            outcome: "unresolved",
            tax_reason: "Chosen after talking to the customer",
          }),
          taxLine({
            line_key: "line-2",
            tax_source: "NOT_TAXABLE",
            outcome: "not_taxable",
            outcome_reason: "supplier_not_charging_gst",
            tax_code: null,
            components: [],
            tax: "0.0000",
            candidates: [],
          }),
          taxLine({ line_key: "line-3", tax_source: "ORIGINAL", outcome: "original" }),
        ]),
      ),
      lines: [
        docLine(),
        docLine({ line_id: "line-2", ordinal: 2, description: "Packing", tax_code: null }),
        docLine({ line_id: "line-3", ordinal: 3, description: "Freight" }),
      ],
    });
    const rows = screen.getAllByRole("listitem");
    expect(within(rows[0]!).getByText("Chosen by you")).toBeVisible();
    expect(within(rows[0]!).getByText(/Chosen after talking/)).toBeVisible();
    expect(within(rows[1]!).getByText("No tax")).toBeVisible();
    expect(rows[1]).toHaveTextContent("Tax ₹0.00");
    expect(within(rows[1]!).getByText("The supplier does not charge GST.")).toBeVisible();
    expect(within(rows[2]!).getByText("Same as the original document")).toBeVisible();
  });

  it("asks for a choice on an unresolved line and lists what it could be", () => {
    section({
      query: query(
        one({
          tax_source: "UNRESOLVED",
          outcome: "unresolved",
          outcome_reason: "missing_fact:item_category",
          tax_code: null,
          components: [],
          tax: "0.0000",
          candidates: [GST5, GST18],
          determined_tax_code: null,
        }),
      ),
    });
    const row = screen.getByRole("listitem");
    expect(within(row).getByText("Choose a tax code for this line")).toBeVisible();
    expect(within(row).getByText("The item has no tax category.")).toBeVisible();
    expect(row).toHaveTextContent(
      "It could be GST5 (CGST 2.5% + SGST 2.5%), or GST18 (CGST 9% + SGST 9%).",
    );
    expect(row).toHaveTextContent("No tax code yet");
    expect(
      within(row).getByRole("button", { name: "Choose a tax code for line 1" }),
    ).toHaveTextContent("Choose");
  });

  it("says a line is out of date and works every line out again with its choices kept", async () => {
    const { onChanged } = section({
      query: query(
        draftPreview([
          taxLine({ stale: true }),
          taxLine({
            line_key: "line-2",
            tax_source: "OVERRIDE",
            tax_code: "IGST18",
            tax_reason: "Goa",
          }),
        ]),
      ),
      lines: [docLine(), docLine({ line_id: "line-2", ordinal: 2, tax_code: "IGST18" })],
    });
    expect(screen.getByText("Tax is out of date.")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Work it out again" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(sent).toHaveLength(1);
    expect(sent[0]?.payload).toMatchObject({
      header_id: "header-1",
      expected_version: 7,
      lines: [{ tax_code: null }, { tax_code: "IGST18", tax_reason: "Goa" }],
    });
    expect(sent[0]?.book).toBe("book-1");
  });

  it("is read-only for a registered bill, with the way to change it", () => {
    section({
      query: query(one()),
      readOnly: true,
      readOnlyNote: "This bill is registered. To change its tax, cancel it and enter it again.",
      action: "register",
    });
    expect(
      screen.getByText("This bill is registered. To change its tax, cancel it and enter it again."),
    ).toBeVisible();
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByText(/Place of supply:/)).toBeVisible();
    expect(screen.getByText(/Tax worked out for/)).toBeVisible();
    expect(screen.getByText("Set from item and place of supply")).toBeVisible();
  });
});

describe("the choice dialog", () => {
  it("keeps the recommended choice without a reason, letting the books decide again", async () => {
    const { onChanged } = section({ query: query(one()) });
    await userEvent.click(screen.getByRole("button", { name: "Change tax for line 1" }));
    const dialog = await screen.findByRole("dialog", { name: "Change tax for line 1" });
    expect(within(dialog).getByText("Consulting services")).toBeVisible();
    expect(within(dialog).getByRole("combobox", { name: /Tax code/ })).toHaveTextContent(
      "Recommended: GST18 (CGST 9% + SGST 9%)",
    );
    expect(within(dialog).queryByLabelText(/Reason/)).toBeNull();
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent[0]?.payload.lines).toEqual([expect.objectContaining({ tax_code: null })]);
    expect(onChanged).toHaveBeenCalledTimes(1);
  });

  it("asks for a reason when the choice differs from the books and sends it with the code", async () => {
    section({
      query: query(one()),
      lines: [docLine({ source_line_ref: "orig-1" })],
    });
    await userEvent.click(screen.getByRole("button", { name: "Change tax for line 1" }));
    const dialog = await screen.findByRole("dialog", { name: "Change tax for line 1" });
    await userEvent.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
    expect((await screen.findAllByRole("option")).map((o) => o.textContent)).toEqual([
      "Recommended: GST18 (CGST 9% + SGST 9%)",
      "IGST18 (IGST 18%)",
      "GST5 (CGST 2.5% + SGST 2.5%)",
      "EXP0 (IGST 0%)",
      "No tax",
    ]);
    await userEvent.click(screen.getByRole("option", { name: /^IGST18/ }));
    expect(within(dialog).getByLabelText(/Reason/)).toBeVisible();

    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(
      await within(dialog).findByText("Say why you are changing this line's tax."),
    ).toBeVisible();
    expect(sent).toHaveLength(0);

    await userEvent.type(within(dialog).getByLabelText(/Reason/), "Customer ships to Goa");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("commercial.document.update");
    expect(sent[0]?.payload).toMatchObject({
      header_id: "header-1",
      expected_version: 7,
      lines: [
        {
          tax_code: "IGST18",
          tax_reason: "Customer ships to Goa",
          source_line_ref: "orig-1",
          description: "Consulting services",
        },
      ],
    });
  });

  it("sends 'no tax' as an explicit choice with its reason", async () => {
    section({ query: query(one()) });
    await userEvent.click(screen.getByRole("button", { name: "Change tax for line 1" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
    await userEvent.click(await screen.findByRole("option", { name: "No tax" }));
    await userEvent.type(within(dialog).getByLabelText(/Reason/), "Nil-rated sale");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload.lines).toEqual([
      expect.objectContaining({
        tax_code: null,
        tax_choice: "NO_TAX",
        tax_reason: "Nil-rated sale",
      }),
    ]);
  });

  it("makes the person choose on an unresolved line and needs no reason for a candidate", async () => {
    section({
      query: query(
        one({
          tax_source: "UNRESOLVED",
          outcome: "unresolved",
          outcome_reason: "missing_fact:item_category",
          tax_code: null,
          components: [],
          candidates: [GST5, GST18],
          other_codes: [IGST18, EXP0],
          determined_tax_code: null,
        }),
      ),
    });
    await userEvent.click(screen.getByRole("button", { name: "Choose a tax code for line 1" }));
    const dialog = await screen.findByRole("dialog", { name: "Choose a tax code for line 1" });
    expect(within(dialog).getByText("The item has no tax category.")).toBeVisible();
    expect(within(dialog).getByRole("combobox", { name: /Tax code/ })).toHaveTextContent(
      "Choose a tax code",
    );

    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("Choose a tax code or no tax.")).toBeVisible();
    expect(sent).toHaveLength(0);

    await userEvent.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
    await userEvent.click(await screen.findByRole("option", { name: /^Suggested: GST18/ }));
    expect(within(dialog).queryByLabelText(/Reason/)).toBeNull();
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload.lines).toEqual([expect.objectContaining({ tax_code: "GST18" })]);
    expect(sent[0]?.payload.lines).toEqual([
      expect.not.objectContaining({ tax_reason: expect.anything() }),
    ]);
  });

  it("offers to keep the original on a line that mirrors it, and asks why to change it", async () => {
    section({ query: query(one({ tax_source: "ORIGINAL", outcome: "original", candidates: [] })) });
    await userEvent.click(screen.getByRole("button", { name: "Change tax for line 1" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("combobox", { name: /Tax code/ })).toHaveTextContent(
      "Same as the original: GST18",
    );
    await userEvent.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
    await userEvent.click(await screen.findByRole("option", { name: /^GST5/ }));
    expect(within(dialog).getByLabelText(/Reason/)).toBeVisible();
  });

  it("shows a refusal as its sentence, keeps the dialog open and sends nothing twice", async () => {
    reply = () =>
      receipt("FAILED", {
        error_code: "FORBIDDEN",
        error_reason: "tax_code_not_in_force:1:GST5:2026-01-05",
      });
    section({ query: query(one()) });
    await userEvent.click(screen.getByRole("button", { name: "Change tax for line 1" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
    await userEvent.click(await screen.findByRole("option", { name: /^GST5/ }));
    await userEvent.type(within(dialog).getByLabelText(/Reason/), "Reduced rate");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Tax code GST5 on line 1 was not in force on 5 Jan 2026. Choose another code or change the tax date.",
    );
    expect(screen.getByRole("dialog")).toBeVisible();
    expect(sent).toHaveLength(1);
  });

  it("offers Reload when the draft changed under the person", async () => {
    reply = () => receipt("FAILED", { error_code: "VERSION_CONFLICT" });
    const { onChanged } = section({ query: query(one()) });
    await userEvent.click(screen.getByRole("button", { name: "Change tax for line 1" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "This draft changed since you opened it. Reload and try again.",
    );
    await userEvent.click(within(dialog).getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("closes on Escape without sending anything", async () => {
    section({ query: query(one()) });
    await userEvent.click(screen.getByRole("button", { name: "Change tax for line 1" }));
    await screen.findByRole("dialog");
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toHaveLength(0);
  });

  it("opens for the line a refusal names, once, when asked", async () => {
    const handled = vi.fn();
    section({
      query: query(
        draftPreview([
          taxLine(),
          taxLine({
            line_key: "line-2",
            tax_source: "UNRESOLVED",
            outcome: "unresolved",
            tax_code: null,
            components: [],
            candidates: [GST18],
          }),
        ]),
      ),
      lines: [docLine(), docLine({ line_id: "line-2", ordinal: 2, description: "Hosting" })],
      requestedOrdinal: 2,
      onRequestHandled: handled,
    });
    expect(
      await screen.findByRole("dialog", { name: "Choose a tax code for line 2" }),
    ).toBeVisible();
    expect(handled).toHaveBeenCalled();
  });
});

describe("place of supply and tax date", () => {
  it("says where the place of supply came from and changes it with a reason", async () => {
    const { onChanged } = section({ query: query(one()) });
    expect(screen.getByText(/Place of supply:/, { selector: "p" })).toHaveTextContent(
      "Place of supply: Maharashtra (27), from the shipping address",
    );
    await userEvent.click(screen.getByRole("button", { name: "Change place of supply" }));
    const dialog = await screen.findByRole("dialog", { name: "Change place of supply" });
    await userEvent.click(within(dialog).getByRole("combobox", { name: /Place of supply/ }));
    await userEvent.click(await screen.findByRole("option", { name: "Outside India" }));
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(
      await within(dialog).findByText("Say why you are changing the place of supply."),
    ).toBeVisible();
    expect(sent).toHaveLength(0);
    await userEvent.type(within(dialog).getByLabelText(/Reason/), "Export under LUT");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toEqual({
      header_id: "header-1",
      expected_version: 7,
      place_of_supply: { value: "export", reason: "Export under LUT" },
    });
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
  });

  it("shows an override with its reason and removes it with 'work it out automatically'", async () => {
    section({
      query: query(
        draftPreview([taxLine()], {
          place_of_supply_override: { value: "29", reason: "Ships to Bengaluru", set_by: "user" },
        }),
      ),
    });
    expect(screen.getByText(/Place of supply:/, { selector: "p" })).toHaveTextContent(
      "Place of supply: Karnataka (29), set by you",
    );
    expect(screen.getByText("Reason: Ships to Bengaluru")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Change place of supply" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("combobox", { name: /Place of supply/ })).toHaveTextContent(
      "Karnataka (29)",
    );
    await userEvent.click(within(dialog).getByRole("combobox", { name: /Place of supply/ }));
    await userEvent.click(await screen.findByRole("option", { name: "Work it out automatically" }));
    expect(within(dialog).queryByLabelText(/Reason/)).toBeNull();
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toEqual({
      header_id: "header-1",
      expected_version: 7,
      place_of_supply: { value: "auto" },
    });
  });

  const GSTINS = [
    { registration_id: "reg-1", registration_number: "27AAACM5586C1Z6", is_default: true },
    { registration_id: "reg-2", registration_number: "29AAACM5586C1Z2", is_default: false },
  ];
  const belonging = (source: "default" | "stated" | "original") => ({
    registration: { chosen: { ...GSTINS[0]!, source }, options: GSTINS },
  });

  it("says nothing of GSTINs in a workspace with one", () => {
    section({ query: query(one()) });
    expect(screen.queryByText(/Your GSTIN/)).toBeNull();
  });

  it("moves a draft to another of the workspace's GSTINs", async () => {
    section({ query: query(draftPreview([taxLine()], belonging("default"))) });
    expect(screen.getByText(/Your GSTIN/)).toHaveTextContent(
      "Your GSTIN: 27AAACM5586C1Z6, your default",
    );
    await userEvent.click(screen.getByRole("button", { name: "Change which GSTIN it belongs to" }));
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.queryByRole("radio", { name: /automatically/ })).toBeNull();
    await userEvent.click(dialog.getByRole("radio", { name: /29AAACM5586C1Z2.*Karnataka/ }));
    await userEvent.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toEqual({
      header_id: "header-1",
      expected_version: 7,
      tax_registration_id: "reg-2",
    });
  });

  it("takes a choice back, and leaves a correction with its document", async () => {
    const { unmount } = section({
      query: query(draftPreview([taxLine()], belonging("original"))),
    });
    expect(screen.queryByRole("button", { name: "Change which GSTIN it belongs to" })).toBeNull();
    unmount();
    section({ query: query(draftPreview([taxLine()], belonging("stated"))) });
    await userEvent.click(screen.getByRole("button", { name: "Change which GSTIN it belongs to" }));
    const dialog = within(await screen.findByRole("dialog"));
    await userEvent.click(dialog.getByRole("radio", { name: /automatically/ }));
    await userEvent.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(sent.at(-1)?.payload).toMatchObject({ tax_registration_id: "auto" }),
    );
  });

  it("says when the lines differ and when the place is unknown", () => {
    const { unmount } = section({
      query: query(
        draftPreview([
          taxLine(),
          taxLine({
            line_key: "line-2",
            place_of_supply: { country: "IN", region: "29", source: "gstin" },
          }),
        ]),
      ),
      lines: [docLine(), docLine({ line_id: "line-2", ordinal: 2 })],
    });
    expect(screen.getByText(/differs by line/)).toBeVisible();
    expect(screen.getByText("Place of supply: Karnataka (29)")).toBeVisible();
    unmount();
    section({ query: query(one({ place_of_supply: null })) });
    expect(screen.getByText(/Place of supply: not known/)).toBeVisible();
  });

  it("shows the tax date and changes it", async () => {
    section({ query: query(one()) });
    expect(screen.getByText(/Tax worked out for/)).toHaveTextContent(
      "Tax worked out for 19 Nov 2026",
    );
    await userEvent.click(screen.getByRole("button", { name: "Change tax date" }));
    const dialog = await screen.findByRole("dialog", { name: "Change tax date" });
    const input = within(dialog).getByLabelText(/Tax date/);
    expect(input).toHaveValue("2026-11-19");
    fireEvent.change(input, { target: { value: "" } });
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(
      await within(dialog).findByText("Pick the date the tax is worked out for."),
    ).toBeVisible();
    expect(sent).toHaveLength(0);
    fireEvent.change(input, { target: { value: "2025-08-14" } });
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toEqual({
      header_id: "header-1",
      expected_version: 7,
      tax_date: "2025-08-14",
    });
  });
});

const SOURCES: DocumentTaxSource[] = [
  "DETERMINED",
  "OVERRIDE",
  "MANUAL",
  "NOT_TAXABLE",
  "ORIGINAL",
  "UNRESOLVED",
  "NOT_DETERMINED",
];

const ordinals = fc
  .uniqueArray(fc.integer({ min: 1, max: 99 }), { minLength: 1, maxLength: 4 })
  .map((list) => [...list].sort((a, b) => a - b));
const codes = fc.stringMatching(/^[A-Z]{2,6}[0-9]{0,3}$/);
const dates = fc
  .date({ min: new Date("2017-07-01T00:00:00Z"), max: new Date("2035-12-31T00:00:00Z") })
  .map((d) => d.toISOString().slice(0, 10));
const outcomes = fc.oneof(codes, fc.constantFrom("not_taxable", "unresolved"));

const tokens = fc.oneof(
  ordinals.map((o) => ({
    token: `tax_unresolved:${o.join(",")}`,
    lines: o,
    extra: [] as string[],
  })),
  fc
    .tuple(fc.integer({ min: 1, max: 99 }), outcomes, outcomes, dates)
    .map(([n, before, after, date]) => ({
      token: `tax_determination_changed:${n}:${before}:${after}:${date}`,
      lines: [n],
      extra: [taxDateLabel(date)],
    })),
  fc.tuple(fc.integer({ min: 1, max: 99 }), outcomes).map(([n, det]) => ({
    token: `tax_override_reason_required:${n}:${det}`,
    lines: [n],
    extra: [],
  })),
  fc
    .tuple(fc.integer({ min: 1, max: 99 }), codes)
    .chain(([n, code]) =>
      fc.constantFrom(
        { token: `tax_code_not_applicable:${n}:${code}`, lines: [n], extra: [code] },
        { token: `tax_code_unknown:${n}:${code}`, lines: [n], extra: [code] },
        { token: `tax_code_inactive:${n}:${code}`, lines: [n], extra: [code] },
        { token: `tax_original_unreadable:${n}:${code}`, lines: [n], extra: [] },
        { token: `tax_choice_conflict:${n}`, lines: [n], extra: [] },
      ),
    ),
  fc.tuple(fc.integer({ min: 1, max: 99 }), codes, dates).map(([n, code, date]) => ({
    token: `tax_code_not_in_force:${n}:${code}:${date}`,
    lines: [n],
    extra: [code, taxDateLabel(date)],
  })),
  fc.constantFrom(
    { token: "place_of_supply_invalid", lines: [] as number[], extra: ["place of supply"] },
    { token: "place_of_supply_reason_required", lines: [] as number[], extra: ["place of supply"] },
  ),
);

/**
 * Property 18: Web refusals and sources read as sentences. For every refusal
 * token of sections 3 and 4 (with generated ordinals, codes and dates) and
 * every tax source, `refusalSentence` and `taxSourceLabel` return a non-empty
 * sentence naming the line(s), and the rendered `LineTaxSection` shows text and
 * an icon for every source.
 *
 * Validates: Requirements 8.1, 8.2, 8.5.
 */
describe("Property 18", () => {
  it("reads every refusal and every source as a sentence, with text and an icon", () => {
    fc.assert(
      fc.property(
        tokens,
        fc.constantFrom(...SOURCES),
        fc.constantFrom("issue" as const, "register" as const),
        (generated, source, action) => {
          const sentence = refusalSentence(generated.token, { action });
          expect(sentence).toBeTruthy();
          expect(parseTaxRefusal(generated.token)).not.toBeNull();
          for (const n of generated.lines) {
            expect(sentence).toMatch(new RegExp(`\\b${n}\\b`));
            expect(sentence).toMatch(/Lines? /i);
          }
          for (const part of generated.extra) expect(sentence).toContain(part);
          expect(sentence).not.toContain("tax_");

          const label = taxSourceLabel(source);
          const undetermined = source === "NOT_DETERMINED";
          expect(label === null).toBe(undetermined);

          const outcome =
            source === "UNRESOLVED"
              ? "unresolved"
              : source === "NOT_TAXABLE"
                ? "not_taxable"
                : source === "ORIGINAL"
                  ? "original"
                  : source === "NOT_DETERMINED"
                    ? null
                    : "determined";
          const { container, unmount } = section({
            query: query(
              draftPreview(
                [
                  taxLine({
                    tax_source: source,
                    outcome,
                    tax_code: source === "UNRESOLVED" || source === "NOT_TAXABLE" ? null : "GST18",
                  }),
                ],
                { engaged: !undetermined },
              ),
            ),
          });
          const row = container.querySelector("li");
          expect(row).not.toBeNull();
          if (label) {
            const texts = within(row as HTMLElement).getAllByText(label);
            expect(texts.some((t) => t.parentElement?.querySelector("svg") !== null)).toBe(true);
            for (const text of texts) expect(text).toBeVisible();
          } else {
            expect(row?.querySelector("svg")).toBeNull();
          }
          unmount();
        },
      ),
      { numRuns: 100 },
    );
  });
});
