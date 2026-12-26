//! What the invoice form sends, to the byte. The texts below were recorded from
//! the form before it was rebuilt on the kit, so a change to the screen that
//! changes a request fails here.

import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, serve, type Call, TENANT } from "../lists/testTransport";
import { docLine, draftPreview, GST5, taxLine } from "../suite/lineTaxFixtures";
import { InvoiceNewPage } from "./InvoiceNewPage";

const HUGE = "99999999999999999999.1234";
type User = ReturnType<typeof userEvent.setup>;

beforeEach(() => window.history.replaceState({}, "", "/app/money/invoices/new"));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
});

const HEADER = {
  header_id: "h1",
  kind: "INVOICE",
  status: "DRAFT",
  party_id: "c1",
  book_id: "book-2",
  temporary_ref: "DRAFT-1",
  due_date: "2026-12-31",
  currency: "USD",
  memo: "March",
  row_version: 7,
};

function world(extra: (call: Call) => Response | undefined = () => undefined) {
  return serve((call) => {
    const own = extra(call);
    if (own) return own;
    switch (call.name) {
      case "commercial/list_contacts":
        return page([
          { id: "c1", party_id: "c1", name: "Orbit Traders" },
          { id: "c2", party_id: "c2", name: "Harbour Cafe" },
        ]);
      case "context/get_entity_profile":
        return data({ functional_currency: "INR" });
      case "commercial/list_catalog_items":
        return page([
          {
            catalog_item_id: "item-1",
            label: "Design day",
            sku: "DES",
            item_kind: "SERVICE",
            status: "ACTIVE",
            uom_code: "DAY",
            prices: [{ currency: "INR", unit_price: "1250.500000" }],
          },
        ]);
      case "commercial.document.draft":
        return done({ header_id: "h1" });
      case "commercial.document.update":
        return done({ header_id: "h1" });
      case "commercial.document.issue":
        return done({ document_number: "INV-1" });
      case "commercial.party.create":
        return done({ party_id: "c9" });
      case "commercial/get_header":
        return data(HEADER);
      case "commercial/list_lines":
        return page([
          docLine({
            line_id: "line-1",
            ordinal: 1,
            description: "Consulting",
            quantity: "2.500000",
            unit_price: "10.250000",
            tax_code: "GST5",
            discount_percent: "10",
            tax_mode: "EXCLUSIVE",
            account_id: "acct-1",
            dimension_set_id: "dims-1",
            source_line_ref: "src-1",
            catalog_item_id: "item-9",
            uom_code: "HRS",
          }),
          docLine({ line_id: "line-2", ordinal: 2, description: "Hosting", tax_code: null }),
        ]);
      case "commercial/preview_totals":
        return data(
          draftPreview([
            taxLine({
              line_key: "line-1",
              tax_code: "GST5",
              tax_source: "OVERRIDE",
              tax_reason: "Exempt supplier letter",
              candidates: [GST5],
            }),
            taxLine({ line_key: "line-2" }),
          ]),
        );
      default:
        return undefined;
    }
  });
}

/** The payload exactly as it went out, in the order it went out. */
const sent = (server: ReturnType<typeof world>, operation: string) =>
  server.commands(operation).map((call) => JSON.stringify(call.body!.payload));

// How a person works the form. Only these may follow the screen as it changes.
async function chooseCustomer(user: User, name: string) {
  await user.click(await screen.findByRole("combobox", { name: /Customer/ }));
  await user.click(await screen.findByRole("option", { name }));
}
async function setDueDate(user: User, iso: string) {
  await user.type(screen.getByRole("textbox", { name: /Due date/ }), iso);
}
const line = (index: number) => ({
  description: screen.getAllByLabelText(/^Description/)[index]!,
  quantity: screen.getAllByLabelText(/^Quantity/)[index]!,
  price: screen.getAllByLabelText(/^Unit price/)[index]!,
});
async function type(user: User, field: HTMLElement, text: string) {
  await user.clear(field);
  await user.type(field, text);
}

describe("what the invoice form sends", () => {
  it("drafts an invoice with every field a person can fill", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await chooseCustomer(user, "Harbour Cafe");
    await type(user, line(0).description, " Design sprint ");
    await type(user, line(0).quantity, "2.5");
    await type(user, line(0).price, HUGE);
    await user.click(screen.getByRole("button", { name: "Add line" }));
    await type(user, line(1).description, "Support");
    await type(user, line(1).price, "0010.50");
    await user.click(screen.getByRole("button", { name: "More details" }));
    await type(user, screen.getByLabelText(/^Currency/), "usd");
    await setDueDate(user, "2027-01-15");
    await type(user, screen.getByLabelText(/^Memo/), " PO 4471 ");
    await user.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/incoming"));
    expect(sent(server, "commercial.document.draft")).toMatchInlineSnapshot(`
      [
        "{"kind":"INVOICE","party_id":"c2","book_id":"book-1","series_id":null,"currency":"USD","payment_terms_id":null,"due_date":"2027-01-15","original_header_id":null,"independent_credit_reason":null,"doc_discount_percent":null,"doc_discount_amount":null,"memo":"PO 4471","source_channel":"WEB","lines":[{"catalog_item_id":null,"description":"Design sprint","quantity":"2.5","unit_price":"99999999999999999999.1234","uom_code":null,"discount_percent":null,"tax_code":null,"tax_mode":null,"account_id":null,"dimension_set_id":null,"source_line_ref":null},{"catalog_item_id":null,"description":"Support","quantity":"1","unit_price":"0010.50","uom_code":null,"discount_percent":null,"tax_code":null,"tax_mode":null,"account_id":null,"dimension_set_id":null,"source_line_ref":null}]}",
      ]
    `);
    expect(server.commands()).toHaveLength(1);
  });

  it("drafts a quote with only what is required, then issues it", async () => {
    const server = world((call) =>
      call.name === "commercial/get_header"
        ? data({ ...HEADER, kind: "QUOTE", row_version: 1 })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} kind="QUOTE" />);
    await chooseCustomer(user, "Orbit Traders");
    await type(user, line(0).description, "Design");
    await type(user, line(0).price, "10.5000");
    await user.click(screen.getByRole("button", { name: "Save and issue" }));
    const dialog = await screen.findByRole("dialog", { name: "Issue this quote?" });
    await user.click(within(dialog).getByRole("button", { name: "Issue quote" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/sales/quotes/h1/issued"));
    expect(sent(server, "commercial.document.draft")).toMatchInlineSnapshot(`
      [
        "{"kind":"QUOTE","party_id":"c1","book_id":"book-1","series_id":null,"currency":"INR","payment_terms_id":null,"due_date":null,"original_header_id":null,"independent_credit_reason":null,"doc_discount_percent":null,"doc_discount_amount":null,"memo":"","source_channel":"WEB","lines":[{"catalog_item_id":null,"description":"Design","quantity":"1","unit_price":"10.5000","uom_code":null,"discount_percent":null,"tax_code":null,"tax_mode":null,"account_id":null,"dimension_set_id":null,"source_line_ref":null}]}",
      ]
    `);
    const today = new Date().toISOString().slice(0, 10);
    expect(sent(server, "commercial.document.issue").map((text) => text.replaceAll(today, "TODAY")))
      .toMatchInlineSnapshot(`
      [
        "{"header_id":"h1","expected_version":1,"series_id":null,"book_id":"book-2","accounting_date":"TODAY","issue_date":"TODAY","approval_id":null,"rate_version_id":null}",
      ]
    `);
  });

  it("fills a line from an item and keeps what was typed", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await chooseCustomer(user, "Orbit Traders");
    await type(user, line(0).description, "Workshop");
    await user.click(screen.getByRole("button", { name: "More details" }));
    await user.click(screen.getByRole("combobox", { name: "Item" }));
    await user.click(await screen.findByRole("option", { name: /Design day/ }));
    await user.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/incoming"));
    expect(sent(server, "commercial.document.draft")).toMatchInlineSnapshot(`
      [
        "{"kind":"INVOICE","party_id":"c1","book_id":"book-1","series_id":null,"currency":"INR","payment_terms_id":null,"due_date":null,"original_header_id":null,"independent_credit_reason":null,"doc_discount_percent":null,"doc_discount_amount":null,"memo":"","source_channel":"WEB","lines":[{"catalog_item_id":"item-1","description":"Workshop","quantity":"1","unit_price":"1250.5","uom_code":"DAY","discount_percent":null,"tax_code":null,"tax_mode":null,"account_id":null,"dimension_set_id":null,"source_line_ref":null}]}",
      ]
    `);
  });

  it("sends an edited draft back with all its lines carry", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} headerId="h1" />);
    await screen.findAllByLabelText(/^Quantity/);
    await waitFor(() => expect(server.reads("commercial/preview_totals")).toHaveLength(1));
    await type(user, line(1).description, "Hosting, yearly");
    await waitFor(async () => {
      await user.click(screen.getByRole("button", { name: "Save draft" }));
      expect(server.commands("commercial.document.update").length).toBeGreaterThan(0);
    });
    expect(sent(server, "commercial.document.update")).toMatchInlineSnapshot(`
      [
        "{"header_id":"h1","expected_version":7,"party_id":"c1","series_id":null,"currency":"USD","payment_terms_id":null,"due_date":"2026-12-31","doc_discount_percent":null,"doc_discount_amount":null,"memo":"March","lines":[{"catalog_item_id":"item-9","description":"Consulting","quantity":"2.500000","unit_price":"10.250000","uom_code":"HRS","discount_percent":"10","tax_code":"GST5","tax_mode":"EXCLUSIVE","account_id":"acct-1","dimension_set_id":"dims-1","source_line_ref":"src-1","tax_reason":"Exempt supplier letter"},{"catalog_item_id":"item-1","description":"Hosting, yearly","quantity":"1","unit_price":"1000.0000","uom_code":"HR","discount_percent":null,"tax_code":null,"tax_mode":null,"account_id":null,"dimension_set_id":null,"source_line_ref":null}]}",
      ]
    `);
  });

  it("adds a customer on the way", async () => {
    const server = world();
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    await user.click(await screen.findByRole("combobox", { name: /Customer/ }));
    await user.click(await screen.findByRole("button", { name: "New customer" }));
    const dialog = await screen.findByRole("dialog", { name: "New customer" });
    await user.type(within(dialog).getByLabelText(/^Name/), " Northstar Labs ");
    await user.type(within(dialog).getByLabelText(/email/i), "billing@northstar.test");
    await user.click(within(dialog).getByRole("button", { name: "Create customer" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent(server, "commercial.party.create")).toMatchInlineSnapshot(`
      [
        "{"display_name":"Northstar Labs","party_kind":"ORGANIZATION","external_ref":null,"notes":"","roles":["CUSTOMER"],"addresses":[],"channels":[{"channel_key":"primary-email","channel":"EMAIL","channel_value":"billing@northstar.test","is_primary":true}],"tax_identities":[]}",
      ]
    `);
  });

  it("adds two customers of one name as two, and one sent again after a lost answer as one", async () => {
    let lost = true;
    const server = world((call) =>
      call.name === "commercial.party.create" && lost
        ? json({ error: { message: "gateway" } }, 502)
        : undefined,
    );
    const user = userEvent.setup();
    mount(<InvoiceNewPage tenant={TENANT} />);
    const add = async () => {
      await user.click(await screen.findByRole("combobox", { name: /Customer/ }));
      await user.click(await screen.findByRole("button", { name: "New customer" }));
      const dialog = await screen.findByRole("dialog", { name: "New customer" });
      await user.type(within(dialog).getByLabelText(/^Name/), "Northstar Labs");
      await user.click(within(dialog).getByRole("button", { name: "Create customer" }));
      return dialog;
    };
    const dialog = await add();
    await within(dialog).findByRole("alert");
    lost = false;
    await user.click(within(dialog).getByRole("button", { name: "Create customer" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const keys = () =>
      server.commands("commercial.party.create").map((call) => call.body!.idempotency_key);
    expect(new Set(keys()).size).toBe(1);
    await add();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(new Set(keys()).size).toBe(2);
  });
});
