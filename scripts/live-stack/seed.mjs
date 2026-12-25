// One accounting firm and three client workspaces, made through the public API
// only, as the people who would do it. Every name and number is invented.
//
// Safe to run again, or after it stopped half way: a workspace is found by its
// idempotency key, the firm and its people by name, and every command is looked
// up before it is sent (`Books.once`).
import { Books, WEB, ask, call, person } from "./api.mjs";

const FIRM = "Tamarind Accounts (sample)";

const day = (date) => date.toISOString().slice(0, 10);
const daysAgo = (count) => day(new Date(Date.now() - count * 86_400_000));

/** Exact cents, so no amount here is ever a float. */
const money = (cents) => `${cents / 100n}.${String(cents % 100n).padStart(2, "0")}00`;
const cents = (text) => {
  const [whole, part = ""] = text.split(".");
  return BigInt(whole) * 100n + BigInt(part.padEnd(2, "0"));
};
const sum = (list) => list.reduce((total, item) => total + cents(item), 0n);

const CLIENTS = [
  {
    slug: "saffron-street",
    name: "Saffron Street Foods (sample)",
    owner: "client",
    preferences: {
      base_currency: "INR",
      country: "IN",
      fiscal_year_start_month: 4,
      business_type: "retail",
    },
    address: { city: "Pune", region: "Maharashtra", postal_code: "411001", country_code: "IN" },
    chart: ["6310,Kitchen repairs,Expense", "6320,Delivery charges,Expense"],
    customers: [
      { key: "lantern", name: "Lantern Cafe", email: "accounts@lantern.example" },
      { key: "peepal", name: "Peepal Tree Hotels", email: "payables@peepal.example" },
    ],
    vendors: [
      { key: "monsoon", name: "Monsoon Spices", expense: "5000", account: "50100000000101" },
      { key: "copper", name: "Copper Pot Rentals", expense: "6300", account: "50100000000202" },
      { key: "bright", name: "Bright Couriers", expense: "6320", account: "50100000000303" },
    ],
    opening: {
      bank: "425000",
      stock: "180000",
      owed: [
        ["lantern", "SSF-091", "38500"],
        ["peepal", "SSF-094", "61200.50"],
      ],
      owing: [["monsoon", "MS-448", "27400"]],
    },
    invoices: [
      ["lantern", "Spice boxes, October", "24500", 48],
      ["peepal", "Banquet catering", "118000", 33],
      ["lantern", "Spice boxes, November", "26250.75", 12],
    ],
    bills: [
      ["monsoon", "Whole spices", "42300", 20],
      ["copper", "Kitchen equipment rent", "35000", 14],
      ["bright", "City deliveries", "6480.50", 9],
    ],
    received: ["lantern", "24500", "Spice boxes, October"],
    bank: "Everyday account",
    payees: true,
  },
  {
    slug: "juniper-lane",
    name: "Juniper Lane Studio (sample)",
    owner: "partner",
    preferences: {
      base_currency: "USD",
      country: "US",
      fiscal_year_start_month: 1,
      business_type: "service",
    },
    address: { city: "Portland", region: "OR", postal_code: "97201", country_code: "US" },
    chart: ["6210,Studio rent,Expense", "6220,Design software,Expense"],
    customers: [
      { key: "bluebird", name: "Bluebird Toys", email: "ap@bluebird.example" },
      { key: "oakline", name: "Oakline Homes", email: "billing@oakline.example" },
    ],
    vendors: [
      { key: "pixel", name: "Pixel Foundry", expense: "6220" },
      { key: "stark", name: "Millrace Property", expense: "6210" },
    ],
    opening: {
      bank: "18250.40",
      owed: [["bluebird", "JL-201", "2400"]],
      owing: [["pixel", "PF-77", "310.40"]],
    },
    invoices: [
      ["bluebird", "Packaging design", "5200", 41],
      ["oakline", "Brand guide", "8750.25", 15],
    ],
    bills: [
      ["pixel", "Annual licences", "1188", 18],
      ["stark", "Studio rent", "2100", 10],
    ],
    received: ["bluebird", "5200", "Packaging design"],
    bank: "Checking",
  },
  {
    slug: "harbour-finch",
    name: "Harbour and Finch (sample)",
    owner: "partner",
    preferences: {
      base_currency: "GBP",
      country: "GB",
      fiscal_year_start_month: 4,
      business_type: "service",
    },
    address: { city: "Bristol", region: null, postal_code: "BS1 4DJ", country_code: "GB" },
    chart: ["6210,Boat hire,Expense", "6220,Insurance,Expense"],
    customers: [
      { key: "wren", name: "Wren Tours", email: "office@wren.example" },
      { key: "gannet", name: "Gannet Films", email: "finance@gannet.example" },
    ],
    vendors: [
      { key: "tide", name: "Tideway Boats", expense: "6210" },
      { key: "anchor", name: "Anchorage Cover", expense: "6220" },
    ],
    opening: {
      bank: "9640",
      owed: [["wren", "HF-31", "1325.50"]],
      owing: [["tide", "TB-9", "480"]],
    },
    invoices: [
      ["wren", "Harbour tours, October", "2875", 45],
      ["gannet", "Filming day", "1940.60", 8],
    ],
    bills: [
      ["tide", "Two launches", "960", 16],
      ["anchor", "Autumn cover", "412.75", 11],
    ],
    received: ["wren", "2875", "Harbour tours, October"],
    bank: "Current account",
  },
];

/** Who from the firm works on which client, and as what. */
const TEAM = {
  "saffron-street": { partner: "FINANCE_MANAGER", manager: "FINANCE_MANAGER", staff: "DATA_ENTRY" },
  "juniper-lane": { manager: "FINANCE_MANAGER", staff: "DATA_ENTRY" },
  "harbour-finch": { manager: "FINANCE_MANAGER" },
};

async function workspace(client) {
  const made = await call(client.owner, "POST", "/api/v2/finance/identity/provision-company", {
    body: {
      idempotency_key: `live-seed-${client.slug}`,
      payload: {
        organization: { kind: "new", name: client.name },
        entity_display_name: client.name,
        preferences: client.preferences,
        accounting_timezone: "UTC",
      },
    },
  });
  if (made.state !== "ACTIVE" || !made.result_tenant_id)
    throw new Error(`${client.name} is ${made.state} (${made.failure_code ?? "no reason given"}).`);
  return made.result_tenant_id;
}

async function firm() {
  const mine = async () =>
    (await call("partner", "GET", "/api/v2/firm/firms")).firms.find((f) => f.name === FIRM);
  return (
    (await mine())?.id ??
    (await call("partner", "POST", "/api/v2/firm/firms", { body: { name: FIRM } })).id
  );
}

const newLink = async (firmId, body) =>
  (await call("partner", "POST", `/api/v2/firm/firms/${firmId}/links`, { body })).token;

/** The manager and the staff member join with a link, as invited people do. */
async function join(firmId) {
  const { members } = await call("partner", "GET", `/api/v2/firm/firms/${firmId}/members`);
  for (const [key, role] of [
    ["manager", "MANAGER"],
    ["staff", "STAFF"],
  ]) {
    if (members.some((m) => m.user_id === person(key).id)) continue;
    const token = await newLink(firmId, {
      kind: "MEMBER",
      firm_role: role,
      note: person(key).name,
    });
    await call(key, "POST", `/api/v2/firm/member-links/${token}/accept`);
  }
}

/** The client accepts the firm's link; the firm attaches what it owns itself. */
async function attach(firmId, client, tenant) {
  const { clients } = await call("partner", "GET", `/api/v2/firm/firms/${firmId}/clients`);
  if (!clients.some((c) => c.tenant_id === tenant)) {
    if (client.owner === "client") {
      const token = await newLink(firmId, { kind: "CLIENT", note: client.name });
      await call("client", "POST", `/api/v2/firm/client-links/${token}/accept`, {
        body: { tenant_id: tenant, highest_role: "FINANCE_MANAGER" },
      });
    } else {
      await call("partner", "POST", `/api/v2/firm/firms/${firmId}/clients`, {
        body: { tenant_id: tenant },
      });
    }
  }
  const at = `/api/v2/firm/firms/${firmId}/clients/${tenant}/assignments`;
  const { assignments } = await call("partner", "GET", at);
  for (const [key, role] of Object.entries(TEAM[client.slug])) {
    const { id } = person(key);
    if (assignments.some((a) => a.user_id === id && a.role === role)) continue;
    await call("partner", "PUT", `${at}/${id}`, { body: { role } });
  }
}

const party = (name, role, client, email) => ({
  display_name: name,
  party_kind: "ORGANIZATION",
  external_ref: null,
  notes: "",
  roles: [role],
  addresses: [
    {
      address_id: null,
      address_key: "main",
      address_kind: "BILLING",
      line1: "1 Sample Street",
      line2: null,
      ...client.address,
      is_primary: true,
    },
  ],
  channels: email
    ? [
        {
          channel_id: null,
          channel_key: "main",
          channel: "EMAIL",
          channel_value: email,
          is_primary: true,
        },
      ]
    : [],
  tax_identities: [],
});

function documentDraft(books, client, kind, partyId, description, amount, due, accountId) {
  return {
    kind,
    party_id: partyId,
    book_id: books.book,
    series_id: null,
    currency: client.preferences.base_currency,
    payment_terms_id: null,
    due_date: due,
    original_header_id: null,
    independent_credit_reason: null,
    doc_discount_percent: null,
    doc_discount_amount: null,
    memo: description,
    source_channel: "WEB",
    lines: [
      {
        catalog_item_id: null,
        description,
        quantity: "1",
        unit_price: money(cents(amount)),
        uom_code: null,
        discount_percent: null,
        tax_code: null,
        tax_mode: null,
        account_id: accountId,
        dimension_set_id: null,
        source_line_ref: null,
      },
    ],
  };
}

/** Every page of a list read that takes a `filter`. */
async function all(books, path, filter) {
  const items = [];
  let cursor = null;
  do {
    const page = await books.read(path, { filter: { ...filter, limit: 200, cursor } });
    items.push(...page.items);
    cursor = page.next_cursor ?? null;
  } while (cursor);
  return items;
}

/** Fill one workspace. The manager does the books and the staff member the bank
 * where the firm has one; the owner says who the business is and approves. */
async function fill(client, tenant) {
  const start = new Books("manager", tenant, null);
  const { items: ledgers } = await start.read("core/books");
  const manager = new Books(
    "manager",
    tenant,
    (ledgers.find((b) => b.kind === "PRIMARY") ?? ledgers[0]).id,
  );
  const owner = manager.as(client.owner);
  const clerk = TEAM[client.slug].staff ? manager.as("staff") : manager;
  const currency = client.preferences.base_currency;

  const profile = await owner.read("commercial/get_sender_profile");
  if (!profile.revision)
    await owner.once("commercial.sender_profile.save", "profile", {
      business_name: client.name,
      address_lines: ["1 Sample Street"],
      city: client.address.city,
      state: client.address.region,
      postal_code: client.address.postal_code,
      country: client.address.country_code,
      footer_note: "Sample data. Do not pay.",
      expected_revision: 0,
    });

  await manager.once("core.accounts.import_csv", "chart", async () => {
    const csv = `Code,Name,Type\n${client.chart.join("\n")}\n`;
    return {
      csv,
      preview_digest: (await manager.preview("accounts/preview_import", { csv })).digest,
    };
  });
  const chart = new Map();
  let cursor;
  do {
    const page = await manager.read("core/accounts", { limit: 200, ...(cursor ? { cursor } : {}) });
    for (const account of page.items) chart.set(account.account_number, account.id);
    cursor = page.next_cursor;
  } while (cursor);

  const parties = new Map();
  for (const c of client.customers)
    parties.set(
      c.key,
      (
        await manager.once(
          "commercial.party.create",
          `party:${c.key}`,
          party(c.name, "CUSTOMER", client, c.email),
        )
      ).party_id,
    );
  for (const v of client.vendors)
    parties.set(
      v.key,
      (
        await manager.once(
          "commercial.party.create",
          `party:${v.key}`,
          party(v.name, "VENDOR", client),
        )
      ).party_id,
    );

  // The books begin on the first day of the financial year that today is in.
  const { items: years } = await manager.read("core/fiscal_years", { book_id: manager.book });
  const today = daysAgo(0);
  const year = years.find((y) => y.start_date <= today && today <= y.end_date);
  if (!year) throw new Error(`${client.name} has no financial year for ${today}.`);
  const on = (count) => (daysAgo(count) < year.start_date ? year.start_date : daysAgo(count));

  const { opening } = client;
  await manager.once("setup.opening.post", "opening", () => {
    const due = day(new Date(Date.parse(year.start_date) + 15 * 86_400_000));
    const items = (list) =>
      list.map(([who, reference, amount]) => ({
        party_id: parties.get(who),
        reference,
        document_date: year.start_date,
        due_date: due,
        amount: money(cents(amount)),
      }));
    const owed = sum(opening.owed.map((i) => i[2]));
    const owing = sum(opening.owing.map((i) => i[2]));
    const stock = cents(opening.stock ?? "0");
    const equity = cents(opening.bank) + stock + owed - owing;
    return {
      as_of_date: year.start_date,
      lines: [
        { account_number: "1100", debit: money(owed) },
        { account_number: "1200", debit: money(cents(opening.bank)) },
        ...(stock ? [{ account_number: "1300", debit: money(stock) }] : []),
        { account_number: "2000", credit: money(owing) },
        { account_number: "3000", credit: money(equity) },
      ],
      receivables: items(opening.owed),
      payables: items(opening.owing),
    };
  });

  const issue = async (kind, name, partyId, description, amount, ago, accountId) => {
    const draft = await manager.once("commercial.document.draft", `draft:${name}`, () =>
      documentDraft(manager, client, kind, partyId, description, amount, on(ago - 15), accountId),
    );
    return manager.once("commercial.document.issue", `issue:${name}`, () => ({
      header_id: draft.header_id,
      expected_version: draft.row_version ?? 1,
      series_id: null,
      book_id: manager.book,
      accounting_date: on(ago),
      issue_date: on(ago),
      approval_id: null,
      rate_version_id: null,
    }));
  };
  const invoiced = new Map();
  for (const [index, [who, text, amount, ago]] of client.invoices.entries())
    invoiced.set(
      text,
      await issue("INVOICE", `invoice:${index}`, parties.get(who), text, amount, ago, null),
    );
  const billed = [];
  for (const [index, [who, text, amount, ago]] of client.bills.entries()) {
    const expense = chart.get(client.vendors.find((v) => v.key === who).expense);
    billed.push({
      who,
      amount,
      ...(await issue("BILL", `bill:${index}`, parties.get(who), text, amount, ago, expense)),
    });
  }
  // One of each left for a person to finish.
  await clerk.once("commercial.document.draft", "draft:invoice:open", () =>
    documentDraft(
      clerk,
      client,
      "INVOICE",
      parties.get(client.customers[1].key),
      "Draft to finish",
      "950",
      on(-30),
      null,
    ),
  );
  await clerk.once("commercial.document.draft", "draft:bill:open", () =>
    documentDraft(
      clerk,
      client,
      "BILL",
      parties.get(client.vendors[0].key),
      "Bill to check",
      "415",
      on(-20),
      chart.get(client.vendors[0].expense),
    ),
  );

  const account = await clerk.once("banking.account.open", "bank", {
    account_key: "main",
    display_name: client.bank,
    currency,
    external_ref_masked: "****4417",
    connector: "CSV",
    posting_role: "LEDGER",
    ledger_account_id: chart.get("1200"),
  });

  // A customer's payment that is in the books and on the statement.
  const [payer, paid, paidFor] = client.received;
  await manager.once("payments.receipt.record", "receipt", async () => {
    const open = await all(manager, "receivables/list_open_items", {
      party_id: parties.get(payer),
    });
    const item = open.find((i) => i.origin_header_id === invoiced.get(paidFor).header_id);
    if (!item)
      throw new Error(`${client.name}: the invoice "${paidFor}" is not among what ${payer} owes.`);
    return {
      source_ref: "live-seed-receipt",
      amount: money(cents(paid)),
      currency,
      party_id: parties.get(payer),
      book_id: manager.book,
      funding_account_id: chart.get("1200"),
      accounting_date: on(6),
      channel: "MANUAL",
      evidence_id: null,
      provider_source: null,
      beneficiary_id: null,
      targets: [{ open_item_id: item.open_item_id, amount: money(cents(paid)) }],
    };
  });

  const imported = await clerk.once("banking.import.stage", "statement:stage", () => {
    const name = (key) =>
      [...client.customers, ...client.vendors].find((p) => p.key === key).name.toUpperCase();
    const last = client.invoices.at(-1);
    const rows = [
      [on(19), "CARD PAYMENT STATIONERY CORNER", "-84.20"],
      [on(15), "MONTHLY ACCOUNT FEE", "-12.00"],
      [on(11), "CARD PAYMENT CITY TAXIS", "-31.75"],
      [on(6), `TRANSFER FROM ${name(payer)}`, money(cents(paid)).slice(0, -2)],
      [on(4), "TRANSFER FROM UNKNOWN REF 77120", "640.00"],
      [on(2), `TRANSFER FROM ${name(last[0])}`, money(cents(last[2])).slice(0, -2)],
    ];
    const csv = `Date,Amount,Description\n${rows.map((r) => `${r[0]},${r[1]},${r[2]}`).join("\n")}\n`;
    return {
      bank_account_id: account.bank_account_id,
      source_kind: "CSV",
      source_name: "statement.csv",
      parser_name: "csv",
      parser_version: 1,
      mapping: {
        encoding: "utf-8",
        delimiter: ",",
        has_header: true,
        date_format: "%Y-%m-%d",
        decimal_separator: ".",
        amount_mode: "SIGNED",
        sign_rule: { negative_is_debit: true },
        columns: { booking_date: "Date", amount: "Amount", description: "Description" },
        currency_default: currency,
      },
      content: [...Buffer.from(csv, "utf8")],
    };
  });
  await clerk.once("banking.import.parse", "statement:parse", { import_id: imported.import_id });
  await clerk.once("banking.import.commit", "statement:commit", { import_id: imported.import_id });

  if (client.payees)
    await paymentRun(client, manager, owner, { account, billed, chart, parties, today });
}

/** Two bills prepared by the firm, approved by the client's owner, and put in a
 * run that nobody has exported: releasing money is left to a person. */
async function paymentRun(client, manager, owner, { account, billed, chart, parties, today }) {
  await manager.once("banking.account.store_details", "bank:details", {
    bank_account_id: account.bank_account_id,
    account_number: "001234567890",
    routing_code: "HDFC0000001",
    account_holder: "Saffron Street Foods",
  });
  const intents = [];
  for (const vendor of client.vendors.slice(0, 2)) {
    const sealed = await manager.once(
      "commercial.bank_detail.store",
      `payee:${vendor.key}:details`,
      {
        account_number: vendor.account,
        routing_code: "ICIC0000001",
        account_holder: vendor.name,
      },
    );
    const payee = await manager.once("commercial.beneficiary.register", `payee:${vendor.key}`, {
      party_id: parties.get(vendor.key),
      label: "Main",
      currency: client.preferences.base_currency,
      account_display: sealed.account_display,
      secret_ref: sealed.secret_ref,
      evidence_id: null,
    });
    const bill = billed.find((b) => b.who === vendor.key);
    const prepared = await manager.once("payments.prepare", `pay:${vendor.key}`, async () => {
      const open = await all(manager, "payables/list_open_items", {
        party_id: parties.get(vendor.key),
      });
      const item = open.find((i) => i.origin_header_id === bill.header_id);
      if (!item) throw new Error(`The bill from ${vendor.name} is not among what is owed.`);
      return {
        party_id: parties.get(vendor.key),
        book_id: manager.book,
        targets: [{ open_item_id: item.open_item_id, amount: money(cents(bill.amount)) }],
        beneficiary_id: payee.beneficiary_id,
        funding_account_id: chart.get("1200"),
        value_date: intents[0]?.preview.value_date ?? today,
        connector: "LIVE",
      };
    });
    await owner.once("payments.approve", `approve:${vendor.key}`, {
      intent_id: prepared.intent_id,
      decision: "APPROVE",
      reason: null,
    });
    intents.push(prepared);
  }
  await manager.once("payments.run.create", "run", {
    book_id: manager.book,
    bank_account_id: account.bank_account_id,
    // The day the payments were prepared for, which may be before today.
    pay_date: intents[0].preview.value_date,
    format: "PAIN_001_001_03",
    intent_ids: intents.map((i) => i.intent_id),
  });
}

export async function seed() {
  const firmId = await firm();
  await join(firmId);
  for (const client of CLIENTS) {
    const tenant = await workspace(client);
    await attach(firmId, client, tenant);
    await fill(client, tenant);
    console.log(`${client.name}: ready`);
  }
  console.log(`\nSign in at ${WEB} as:`);
  for (const key of ["partner", "manager", "staff", "client"])
    console.log(`  ${person(key).name.padEnd(14)} ${person(key).about}`);
}

/** Read everything back. Changes nothing. */
export async function check() {
  let wrong = 0;
  const say = (ok, text) => {
    console.log(`${ok ? "ok  " : "FAIL"} ${text}`);
    if (!ok) wrong += 1;
  };
  const firms = (await call("partner", "GET", "/api/v2/firm/firms")).firms.filter(
    (f) => f.name === FIRM,
  );
  say(firms.length === 1, `one firm named "${FIRM}" (found ${firms.length})`);
  if (firms.length !== 1) throw new Error("Run seed first.");
  const [{ id: firmId }] = firms;
  const { members } = await call("partner", "GET", `/api/v2/firm/firms/${firmId}/members`);
  const roles = members
    .map((m) => m.firm_role)
    .sort()
    .join(", ");
  say(roles === "MANAGER, PARTNER, STAFF", `one person in each firm role (${roles})`);
  const { clients } = await call("partner", "GET", `/api/v2/firm/firms/${firmId}/clients`);
  say(clients.length === CLIENTS.length, `${CLIENTS.length} clients (found ${clients.length})`);
  const seen = (await call("staff", "GET", `/api/v2/firm/firms/${firmId}/clients`)).clients.length;
  say(seen === 2, `staff see only their 2 clients (saw ${seen})`);
  const outside = await ask("client", "GET", `/api/v2/firm/firms/${firmId}/clients`);
  say(outside.status === 404, `the client cannot see the firm's list (${outside.status})`);

  for (const client of CLIENTS) {
    const found = clients.find((c) => c.name === client.name);
    if (!found) {
      say(false, `${client.name} is attached`);
      continue;
    }
    const plain = new Books("manager", found.tenant_id, null);
    const books = new Books(
      "manager",
      found.tenant_id,
      (await plain.read("core/books")).items[0].id,
    );
    const balance = await books.read("reporting/trial_balance");
    say(
      balance.balanced === true && balance.rows.length > 5,
      `${client.name}: the trial balance balances (${balance.total_debits})`,
    );
    say(
      Boolean((await books.read("setup/opening")).posted),
      `${client.name}: opening balances are posted`,
    );
    const invoices = await all(books, "receivables/list_open_items", {});
    const bills = await all(books, "payables/list_open_items", {});
    const owed = client.invoices.length + client.opening.owed.length;
    const owing = client.bills.length + client.opening.owing.length;
    say(
      invoices.length === owed,
      `${client.name}: ${owed} receivables, once each (found ${invoices.length})`,
    );
    say(
      bills.length === owing,
      `${client.name}: ${owing} payables, once each (found ${bills.length})`,
    );
    say(
      Boolean(found.summary),
      `${client.name}: the worker has read it${found.summary ? "" : " (wait a minute and check again)"}`,
    );
    if (client.payees) {
      const runs = (await books.read("payments/list_runs")).items;
      say(runs.length === 1, `${client.name}: one payment run (found ${runs.length})`);
    }
  }
  if (wrong) throw new Error(`\n${wrong} of these are wrong.`);
}
