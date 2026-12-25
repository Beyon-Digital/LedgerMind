//! A stand-in for the setup routes: one workspace's chart, opening balances,
//! checklist and a firm's templates, answered the way the server is specified
//! to (`suite-payments-onboarding-workbench`, sections 3 to 6 and 11). The firm
//! and membership routes come from the firm stand-in. Not shipped: only test
//! files import it.

import {
  openingTotals,
  type ChartPlanRow,
  type FirmTemplate,
  type OpeningBatch,
  type OpeningBatchRecord,
  type OptionalSetupStep,
  type SetupItem,
} from "@finops/api-client";

import { json, respond as respondFirm, type Call, type World } from "../firm/standIn";

export interface Account {
  number: string;
  name: string;
  type: string;
  /** It has entries, so its name and type stay. */
  used?: boolean;
}

export interface SetupWorld {
  /** Firms, memberships, failures and the record of every call. */
  firm: World;
  accounts: Account[];
  starter: Account[];
  notNeeded: OptionalSetupStep[];
  posted: OpeningBatchRecord | null;
  reversed: OpeningBatchRecord[];
  /** Original numbers of opening documents that were paid since. */
  paid: string[];
  /** By firm id. */
  templates: Record<string, FirmTemplate[]>;
  parties: { party_id: string; display_name: string; email: string | null; role: string }[];
  /** A finance refusal to answer instead, by operation or read name. Used once. */
  refusals: Record<string, { status: number; code: string; reason: string }>;
  /** The next command is recorded, and then the connection drops. */
  dropNext: boolean;
  /** Receipts by idempotency key, so a retry replays. */
  receipts: Record<string, unknown>;
}

export const CONTROL = { receivables: "1200", payables: "2000" } as const;

export const ACCOUNTS: Account[] = [
  { number: "1000", name: "Cash", type: "ASSET" },
  { number: "1100", name: "Bank", type: "ASSET" },
  { number: "1200", name: "Accounts receivable", type: "ASSET" },
  { number: "2000", name: "Accounts payable", type: "LIABILITY" },
  { number: "3000", name: "Owner’s equity", type: "EQUITY" },
  { number: "4000", name: "Sales", type: "REVENUE" },
  { number: "6300", name: "Rent", type: "EXPENSE" },
];

export function setupWorld(firm: World): SetupWorld {
  return {
    firm,
    accounts: ACCOUNTS.map((account) => ({ ...account })),
    starter: [
      ...ACCOUNTS,
      { number: "1010", name: "Petty cash", type: "ASSET" },
      { number: "3900", name: "Opening balance equity", type: "EQUITY" },
    ],
    notNeeded: [],
    posted: null,
    reversed: [],
    paid: [],
    templates: {},
    parties: [
      {
        party_id: "p-orbit",
        display_name: "Orbit Traders",
        email: "ap@orbit.example",
        role: "CUSTOMER",
      },
      { party_id: "p-nila", display_name: "Nila Papers", email: null, role: "VENDOR" },
    ],
    refusals: {},
    dropNext: false,
    receipts: {},
  };
}

const read = (data: unknown): Response => json({ ok: true, data });
const refuse = (status: number, code: string, reason: string): Response =>
  json({ error: { code, reason, next_action: "" } }, status);

function counts(rows: readonly ChartPlanRow[]) {
  const of = (action: string) => rows.filter((row) => row.action === action).length;
  return {
    create: of("create"),
    update: of("update"),
    unchanged: of("unchanged"),
    keep: of("keep"),
    invalid: of("invalid"),
  };
}

const TYPES: Record<string, string> = {
  asset: "ASSET",
  liability: "LIABILITY",
  equity: "EQUITY",
  income: "REVENUE",
  revenue: "REVENUE",
  expense: "EXPENSE",
};

function planRow(
  world: SetupWorld,
  at: number,
  source: { number: string; name: string; type: string; parent?: string | null },
  mode: "add" | "replace" | "import",
): ChartPlanRow {
  const type = TYPES[source.type.toLowerCase()] ?? source.type;
  const row: ChartPlanRow = {
    row: at,
    code: source.number,
    name: source.name,
    type,
    parent: source.parent ?? null,
    parent_given: Boolean(source.parent),
    action: "create",
    changes: [],
    messages: [],
  };
  if (!source.name) row.messages.push("The name is missing.");
  if (!Object.values(TYPES).includes(type)) {
    row.messages.push(`“${source.type}” is not an account type.`);
  }
  if (row.messages.length > 0) return { ...row, action: "invalid" };
  const held = world.accounts.find((account) => account.number === source.number);
  if (!held) return row;
  if (held.name !== source.name) row.changes.push("name");
  if (held.type !== type) row.changes.push("type");
  if (row.changes.length === 0) return { ...row, action: "unchanged" };
  if (mode === "add") {
    return { ...row, action: "keep", messages: ["The chart already has this number."] };
  }
  if (held.used && (mode === "replace" || row.changes.includes("type"))) {
    return {
      ...row,
      action: mode === "replace" ? "keep" : "invalid",
      messages: ["It already has entries."],
    };
  }
  return { ...row, action: "update" };
}

function applyPlan(world: SetupWorld, rows: readonly ChartPlanRow[]) {
  for (const row of rows) {
    if (row.action === "create") {
      world.accounts.push({ number: row.code, name: row.name, type: row.type });
    }
    if (row.action === "update") {
      const held = world.accounts.find((account) => account.number === row.code);
      if (held) Object.assign(held, { name: row.name, type: row.type });
    }
  }
  const codes = (action: string) =>
    rows.filter((row) => row.action === action).map((row) => row.code);
  return {
    created: codes("create"),
    updated: codes("update"),
    unchanged: codes("unchanged").length,
    kept: codes("keep").length,
    account_ids: [],
    kept_rows: rows.filter((row) => row.action === "keep"),
  };
}

function planCsv(world: SetupWorld, csv: string) {
  const [head = "", ...lines] = csv.trim().split(/\r?\n/);
  const columns = head.split(",").map((name) => name.trim().toLowerCase());
  const at = (name: string) => columns.indexOf(name);
  const missing = ["Code", "Name", "Type"].filter((name) => at(name.toLowerCase()) < 0);
  const ignored = head
    .split(",")
    .map((name) => name.trim())
    .filter((name) => !["code", "name", "type", "parent"].includes(name.toLowerCase()));
  const rows = missing.length
    ? []
    : lines.map((line, index) => {
        const cells = line.split(",").map((cell) => cell.trim());
        return planRow(
          world,
          index + 2,
          {
            number: cells[at("code")] ?? "",
            name: cells[at("name")] ?? "",
            type: cells[at("type")] ?? "",
            parent: at("parent") >= 0 ? cells[at("parent")] || null : null,
          },
          "import",
        );
      });
  const tally = counts(rows);
  return {
    file_problems: missing.map((name) => `The file needs a column named ${name}.`),
    ignored_columns: missing.length ? [] : ignored,
    rows,
    counts: tally,
    can_apply: missing.length === 0 && tally.invalid === 0,
    has_changes: tally.create + tally.update > 0,
    digest: missing.length ? null : `digest-${JSON.stringify(rows)}`,
  };
}

const ZERO = /^-?0*(\.0*)?$/;

function checkOpening(world: SetupWorld, batch: OpeningBatch) {
  const totals = openingTotals(batch);
  const on = (number: string, side: "debit" | "credit") =>
    openingTotals({
      ...batch,
      lines: batch.lines.filter((line) => line.account_number === number),
    })[side];
  const receivable = on(CONTROL.receivables, "debit");
  const payable = on(CONTROL.payables, "credit");
  const problems: string[] = [];
  if (!ZERO.test(totals.difference)) {
    problems.push(`Debits are ${totals.debit} and credits are ${totals.credit}. They must match.`);
  }
  if (receivable !== totals.receivables) {
    problems.push(
      `Open invoices add up to ${totals.receivables}, but account ${CONTROL.receivables} has ${receivable}.`,
    );
  }
  if (payable !== totals.payables) {
    problems.push(
      `Open bills add up to ${totals.payables}, but account ${CONTROL.payables} has ${payable}.`,
    );
  }
  return {
    as_of_date: batch.as_of_date,
    currency: "INR",
    can_post: problems.length === 0,
    problems,
    totals: { ...totals, receivable_control: receivable, payable_control: payable },
    opening_balance_account: "3900",
    receivable_control: CONTROL.receivables,
    payable_control: CONTROL.payables,
    journal: [],
    documents: (batch.receivables?.length ?? 0) + (batch.payables?.length ?? 0),
  };
}

function record(world: SetupWorld, batch: OpeningBatch, id: string): OpeningBatchRecord {
  const totals = openingTotals(batch);
  const named = (number: string) =>
    world.accounts.find((account) => account.number === number)?.name ?? number;
  const items = [
    ...(batch.receivables ?? []).map((item) => ({ side: "RECEIVABLE" as const, item })),
    ...(batch.payables ?? []).map((item) => ({ side: "PAYABLE" as const, item })),
  ];
  return {
    batch_id: id,
    status: "POSTED",
    as_of_date: batch.as_of_date,
    currency: "INR",
    journal_id: `${id}-journal`,
    total_debit: totals.debit,
    total_credit: totals.credit,
    receivables_total: totals.receivables,
    payables_total: totals.payables,
    opening_balance_account: "3900",
    posted_at: "2026-12-25T09:00:00Z",
    reversed_at: null,
    reversal_date: null,
    reversal_reason: null,
    reversal_journal_id: null,
    lines: batch.lines.map((line) => {
      const own = openingTotals({ as_of_date: "", lines: [line] });
      return {
        account_number: line.account_number,
        account_name: named(line.account_number),
        debit: own.debit,
        credit: own.credit,
      };
    }),
    items: items.map(({ side, item }, index) => ({
      item_id: `${id}-item-${index}`,
      side,
      party_id: item.party_id,
      party_name:
        world.parties.find((party) => party.party_id === item.party_id)?.display_name ?? "",
      reference: item.reference,
      document_date: item.document_date,
      due_date: item.due_date,
      amount: openingTotals({ as_of_date: "", lines: [{ account_number: "", debit: item.amount }] })
        .debit,
      header_id: `${id}-doc-${index}`,
      document_number: null,
      open_item_id: `${id}-open-${index}`,
    })),
  };
}

function checklist(world: SetupWorld) {
  const skipped = (step: OptionalSetupStep) => world.notNeeded.includes(step);
  const item = (
    key: SetupItem["key"],
    title: string,
    done: boolean,
    detail: string,
    href_kind: SetupItem["open"]["href_kind"],
  ): SetupItem => {
    const waived = !done && skipped(key as OptionalSetupStep);
    return {
      key,
      title,
      state: done || waived ? "done" : "open",
      reason: waived ? "not_needed" : null,
      detail: waived ? "Not needed for this company" : detail,
      open: { href_kind, id: null },
    };
  };
  const items = [
    item(
      "company_details",
      "Add company details",
      true,
      "Aster Studio · IN · INR",
      "settings.company",
    ),
    item(
      "chart_of_accounts",
      "Set up the chart of accounts",
      world.accounts.length > 0,
      `${world.accounts.length} accounts`,
      "setup.chart",
    ),
    item(
      "tax_registration",
      "Add a tax registration",
      false,
      "No registration yet",
      "settings.tax",
    ),
    item(
      "opening_balances",
      "Enter opening balances",
      world.posted !== null,
      world.posted ? `Posted as of ${world.posted.as_of_date}` : "None posted",
      "setup.opening",
    ),
    item("bank_account", "Add a bank account", false, "No bank account yet", "banking.accounts"),
    item(
      "first_document",
      "Make a first invoice or bill",
      false,
      "None issued yet",
      "documents.new",
    ),
  ];
  const open = items.filter((entry) => entry.state === "open").length;
  return { items, open_count: open, complete: open === 0, needs_you: [] };
}

function receipt(operation: string, result: unknown): unknown {
  return { receipt: { operation, state: "SUCCEEDED", result }, effects: [] };
}

function runCommand(world: SetupWorld, operation: string, payload: Record<string, unknown>) {
  switch (operation) {
    case "setup.chart.apply_starter": {
      const mode = payload.replace_unused ? "replace" : "add";
      const rows = world.starter.map((row, index) => planRow(world, index + 1, row, mode));
      return receipt(operation, { chart: "in", country: "IN", ...applyPlan(world, rows) });
    }
    case "core.accounts.import_csv": {
      const plan = planCsv(world, String(payload.csv));
      if (plan.digest !== payload.preview_digest) {
        return refuse(403, "FORBIDDEN", "preview_out_of_date");
      }
      return receipt(operation, applyPlan(world, plan.rows));
    }
    case "setup.checklist.choose":
      world.notNeeded = payload.not_needed as OptionalSetupStep[];
      return receipt(operation, { not_needed: world.notNeeded });
    case "setup.opening.post": {
      if (world.posted) {
        return refuse(403, "FORBIDDEN", `opening_already_posted:${world.posted.batch_id}`);
      }
      const batch = payload as unknown as OpeningBatch;
      const checked = checkOpening(world, batch);
      if (!checked.can_post) {
        return refuse(
          403,
          "FORBIDDEN",
          `opening_has_problems:${checked.problems.length}:${checked.problems[0]}`,
        );
      }
      world.posted = record(world, batch, `batch-${world.reversed.length + 1}`);
      return receipt(operation, { batch_id: world.posted.batch_id });
    }
    case "setup.opening.reverse": {
      if (!world.posted) return refuse(403, "FORBIDDEN", "opening_already_reversed");
      const used = world.posted.items.filter((item) => world.paid.includes(item.reference));
      if (used.length > 0) {
        const numbers = used.map((item) => item.reference).join(",");
        return refuse(403, "FORBIDDEN", `opening_items_in_use:${numbers}`);
      }
      world.reversed.unshift({
        ...world.posted,
        status: "REVERSED",
        reversed_at: "2026-12-25T10:00:00Z",
        reversal_date: world.posted.as_of_date,
        reversal_reason: String(payload.reason),
      });
      world.posted = null;
      return receipt(operation, {});
    }
    case "setup.template.apply": {
      const template = world.templates[String(payload.firm_id)]?.find(
        (known) => known.id === payload.template_id,
      );
      if (!template) return refuse(403, "FORBIDDEN", "template_not_available");
      const rows = template.accounts.map((account, index) =>
        planRow(world, index + 1, { ...account, number: account.code }, "replace"),
      );
      const applied = applyPlan(world, rows);
      world.notNeeded = template.not_needed;
      const { id, name, version } = template;
      return receipt(operation, {
        ...applied,
        template: { id, name, version, firm_id: payload.firm_id },
        not_needed: template.not_needed,
      });
    }
    default:
      return refuse(404, "NOT_FOUND", `no handler for ${operation}`);
  }
}

function readFinance(world: SetupWorld, name: string, url: URL, body: Call["body"]) {
  switch (name) {
    case "setup/checklist":
      return read(checklist(world));
    case "setup/starter_chart": {
      const mode = url.searchParams.get("replace_unused") === "true" ? "replace" : "add";
      const rows = world.starter.map((row, index) => planRow(world, index + 1, row, mode));
      return read({
        chart: "in",
        country: "IN",
        replace_unused: mode === "replace",
        rows,
        counts: counts(rows),
      });
    }
    case "accounts/preview_import":
      return read(planCsv(world, String(body?.csv)));
    case "setup/opening":
      return read({
        posted: world.posted,
        batches: [...(world.posted ? [world.posted] : []), ...world.reversed],
      });
    case "setup/preview_opening":
      return read(checkOpening(world, body as unknown as OpeningBatch));
    case "setup/chart_template":
      return read({
        accounts: world.accounts.map((account) => ({
          code: account.number,
          name: account.name,
          type: account.type,
          parent: null,
        })),
        not_needed: world.notNeeded,
      });
    case "context/active_primary_book":
      return read("book-1");
    case "context/get_entity_profile":
      return read({ entity_id: "e1", display_name: "Aster Studio", functional_currency: "INR" });
    case "core/accounts":
      return read({
        items: world.accounts.map((account) => ({
          id: `acc-${account.number}`,
          account_number: account.number,
          account_name: account.name,
          account_type: account.type,
          is_active: true,
          balance: "0.0000",
        })),
        next_cursor: null,
      });
    default:
      if (/part(y|ies)|contacts/.test(name)) {
        const role = url.searchParams.get("role") ?? url.searchParams.get("kind");
        const query = (url.searchParams.get("q") ?? "").toLowerCase();
        return read({
          items: world.parties.filter(
            (party) =>
              (!role || party.role === role) && party.display_name.toLowerCase().includes(query),
          ),
          next_cursor: null,
        });
      }
      return refuse(404, "NOT_FOUND", `no handler for ${name}`);
  }
}

function templates(world: SetupWorld, method: string, parts: string[], body: Call["body"]) {
  const firm = parts[1] ?? "";
  const held = (world.templates[firm] ??= []);
  const summary = ({ accounts, ...rest }: FirmTemplate) => ({
    ...rest,
    account_count: accounts.length,
  });
  if (parts.length === 3 && method === "GET") return json({ templates: held.map(summary) });
  const input = body as unknown as FirmTemplate & { expected_version: number };
  if (parts.length === 3) {
    const made: FirmTemplate = {
      id: `tpl-${held.length + 1}`,
      name: input.name,
      description: input.description ?? "",
      status: "ACTIVE",
      version: 1,
      not_needed: input.not_needed ?? [],
      created_at: "2026-12-25T09:00:00Z",
      updated_at: "2026-12-25T09:00:00Z",
      accounts: input.accounts,
    };
    held.push(made);
    return json(made, 201);
  }
  const template = held.find((known) => known.id === parts[3]);
  if (!template) return json({ error: { code: "NOT_FOUND", message: "not found" } }, 404);
  if (method === "GET") return json(template);
  if (method === "DELETE") {
    world.templates[firm] = held.filter((known) => known !== template);
    return new Response(null, { status: 204 });
  }
  if (input.expected_version !== template.version) {
    return json(
      { error: { code: "CONFLICT", message: "someone else changed this template" } },
      409,
    );
  }
  Object.assign(template, {
    accounts: input.accounts,
    not_needed: input.not_needed,
    version: template.version + 1,
  });
  return json(template);
}

/** Answer one request, recording it in `world.firm.calls`. */
export async function respondSetup(
  world: SetupWorld,
  input: RequestInfo | URL,
  init: RequestInit = {},
): Promise<Response> {
  const url = new URL(String(input));
  const method = (init.method ?? "GET").toUpperCase();
  const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
  const log = () => world.firm.calls.push({ method, path: url.pathname, body });
  const finance = "/api/v2/finance/";
  if (url.pathname === "/api/v1/preferences") {
    log();
    return json({
      base_currency: "INR",
      country: "IN",
      fiscal_year_start_month: 4,
      business_type: "service",
      version: 0,
      updated_at: "2026-12-01T00:00:00+00:00",
    });
  }
  if (url.pathname.startsWith(finance)) {
    log();
    const rest = url.pathname.slice(finance.length);
    const name = rest.replace(/^(reads|commands)\//, "");
    const refusal = world.refusals[name];
    if (refusal) {
      delete world.refusals[name];
      return refuse(refusal.status, refusal.code, refusal.reason);
    }
    if (rest.startsWith("reads/")) return readFinance(world, name, url, body);
    if (rest.startsWith("commands/")) {
      const key = String(body?.idempotency_key);
      const done = (world.receipts[key] ??= runCommand(
        world,
        name,
        body?.payload as Record<string, unknown>,
      ));
      if (done instanceof Response) {
        delete world.receipts[key];
        return done;
      }
      if (world.dropNext) {
        world.dropNext = false;
        throw new TypeError("Failed to fetch");
      }
      return json(done);
    }
    return refuse(404, "NOT_FOUND", `no handler for ${rest}`);
  }
  const parts = url.pathname.replace("/api/v2/firm/", "").split("/").map(decodeURIComponent);
  if (parts[0] === "firms" && parts[2] === "templates") {
    log();
    return templates(world, method, parts, body);
  }
  return respondFirm(world.firm, input, init);
}
