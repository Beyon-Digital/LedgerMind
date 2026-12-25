//! A stand-in for the sending routes: one issued invoice, its emails and links,
//! the sender details, the reminder schedule and recurring invoices, answered
//! the way the server is specified to (`suite-docs-email-reports`). Reads it
//! does not know go to the setup stand-in. Not shipped: only tests import it.

import type {
  DocumentDelivery,
  DocumentLink,
  DunningNotice,
  DunningPolicyRead,
  DunningPreview,
  EmailPreferences,
  RecurringOccurrence,
  RecurringTemplate,
  SenderProfileRead,
} from "@finops/api-client";

import { json } from "../firm/standIn";
import { respondSetup, type SetupWorld } from "../setup/standIn";

export const HEADER = "inv-1";

export interface SendingWorld {
  setup: SetupWorld;
  customerEmail: string | null;
  invoiceStatus: "DRAFT" | "ISSUED";
  owed: boolean;
  deliveries: DocumentDelivery[];
  links: DocumentLink[];
  notices: DunningNotice[];
  preferences: EmailPreferences;
  sender: SenderProfileRead;
  policy: DunningPolicyRead;
  upcoming: DunningPreview;
  templates: RecurringTemplate[];
  occurrences: RecurringOccurrence[];
}

const SUGGESTED: DunningPolicyRead["suggested"] = {
  stages: [
    { offset_days: -3, tone: "FRIENDLY" },
    { offset_days: 7, tone: "FIRM" },
    { offset_days: 30, tone: "FINAL" },
  ],
  minimum_open_amount: "0.0000",
  send_hour: 10,
};

export const delivery = (over: Partial<DocumentDelivery> = {}): DocumentDelivery => ({
  intent_id: "d-1",
  status: "DELIVERED",
  recipient_address: "ap@orbit.example",
  purpose: "DOCUMENT",
  subject: "Invoice INV-7",
  created_at: "2026-12-20T06:00:00Z",
  created_by_kind: "HUMAN",
  created_by_id: "u1",
  delivered_at: "2026-12-20T06:01:00Z",
  attempt_count: 1,
  reason: null,
  needs_decision: false,
  link_id: "l-1",
  link_expires_at: "2027-03-20T06:00:00Z",
  link_revoked_at: null,
  link_views: 2,
  last_viewed_at: "2026-12-21T06:00:00Z",
  ...over,
});

export const link = (over: Partial<DocumentLink> = {}): DocumentLink => ({
  link_id: "l-1",
  state: "LIVE",
  url: "https://books.example/d/tok-1",
  created_at: "2026-12-20T06:00:00Z",
  created_by_kind: "HUMAN",
  created_by_id: "u1",
  expires_at: "2027-03-20T06:00:00Z",
  revoked_at: null,
  views: 2,
  last_viewed_at: null,
  ...over,
});

export const template = (over: Partial<RecurringTemplate> = {}): RecurringTemplate => ({
  template_id: "rt-1",
  code: "RI-1",
  document_kind: "INVOICE",
  generation_mode: "DRAFT",
  party_id: "p-orbit",
  party_name: "Orbit Traders",
  currency: "INR",
  frequency: "MONTHLY",
  lifecycle: "ACTIVE",
  start_date: "2026-10-01",
  end_date: null,
  cycles_total: null,
  renewal: "NONE",
  next_period_start: "2027-01-01",
  generated_count: 3,
  row_version: 4,
  created_at: "2026-10-01T06:00:00Z",
  version_no: 1,
  effective_from: "2026-10-01",
  amount_kind: "FIXED",
  amount: "25000.0000",
  lines: [
    {
      description: "Monthly retainer",
      quantity: "1.0000",
      unit_price: "25000.0000",
      tax_code: "GST18",
      account_id: "acc-4000",
    },
  ],
  ...over,
});

export function sendingWorld(setup: SetupWorld): SendingWorld {
  return {
    setup,
    customerEmail: "ap@orbit.example",
    invoiceStatus: "ISSUED",
    owed: true,
    deliveries: [],
    links: [],
    notices: [],
    preferences: { reminders_blocked: false, all_blocked: false, events: [] },
    sender: { revision: 0, profile: null, logo: null },
    policy: {
      revision: 0,
      policy: null,
      active: false,
      suggested: SUGGESTED,
      unavailable_reason: null,
    },
    upcoming: { today: "2026-12-25", items: [], has_more: false },
    templates: [],
    occurrences: [],
  };
}

const read = (data: unknown): Response => json({ ok: true, data });
const page = (items: unknown[]): Response => read({ items, next_cursor: null });

function readName(world: SendingWorld, name: string): Response | null {
  switch (name) {
    case "commercial/get_header":
      return read({
        header_id: HEADER,
        kind: "INVOICE",
        status: world.invoiceStatus,
        party_id: "p-orbit",
        document_number: world.invoiceStatus === "ISSUED" ? "INV-7" : null,
        currency: "INR",
        gross_total: "117705.0100",
        due_date: "2026-12-31",
      });
    case "commercial/list_contacts":
      return page([
        {
          id: "p-orbit",
          party_id: "p-orbit",
          kind: "CUSTOMER",
          name: "Orbit Traders",
          email: world.customerEmail,
          phone: null,
          notes: null,
          is_active: true,
          row_version: "1",
        },
      ]);
    case "receivables/get_open_item_by_header":
      return read({
        item: {
          open_item_id: "oi-1",
          origin_header_id: HEADER,
          party_id: "p-orbit",
          currency: "INR",
          due_date: "2026-12-31",
          lifecycle: world.owed ? "OPEN" : "SETTLED",
          open_amount: world.owed ? "117705.0100" : "0.0000",
        },
        allocations: [],
      });
    case "integrations/list_document_deliveries":
      return page(world.deliveries);
    case "commercial/list_document_links":
      return page(world.links);
    case "receivables/list_dunning_notices":
      return page(world.notices);
    case "commercial/get_email_preferences":
      return read(world.preferences);
    case "commercial/get_sender_profile":
      return read(world.sender);
    case "receivables/get_dunning_policy":
      return read(world.policy);
    case "receivables/preview_dunning":
      return read(world.upcoming);
    case "projects/list_recurring_templates":
      return page(world.templates);
    case "projects/list_recurring_occurrences":
      return page(world.occurrences);
    default:
      return null;
  }
}

type Payload = Record<string, unknown>;

/** Do a command; `null` for one this stand-in does not know. */
function run(world: SendingWorld, operation: string, payload: Payload): Payload | null {
  switch (operation) {
    case "document_delivery.dispatch": {
      const id = `d-${world.deliveries.length + 1}`;
      world.deliveries.unshift(
        delivery({ intent_id: id, status: "QUEUED", delivered_at: null, link_views: 0 }),
      );
      return { intent_id: id, deduplicated: false, recipient_address: world.customerEmail };
    }
    case "receivables.reminder.send":
      world.deliveries.unshift(
        delivery({
          intent_id: `d-${world.deliveries.length + 1}`,
          status: "QUEUED",
          purpose: "REMINDER",
          link_views: 0,
        }),
      );
      return { intent_id: "r-1", deduplicated: false };
    case "document_delivery.requeue": {
      const row = world.deliveries.find((known) => known.intent_id === payload.intent_id);
      if (row) Object.assign(row, { status: "QUEUED", reason: null });
      return { intent_id: String(payload.intent_id) };
    }
    case "commercial.document_link.create": {
      const id = `l-${world.links.length + 1}`;
      world.links.unshift(link({ link_id: id, url: `https://books.example/d/${id}`, views: 0 }));
      return { link_id: id };
    }
    case "commercial.document_link.revoke": {
      const row = world.links.find((known) => known.link_id === payload.link_id);
      if (row) Object.assign(row, { state: "REVOKED", url: null });
      return { link_id: String(payload.link_id) };
    }
    case "commercial.sender_profile.save": {
      const { logo_base64: logo, remove_logo: remove, ...profile } = payload;
      delete profile.expected_revision;
      world.sender = {
        revision: world.sender.revision + 1,
        profile: profile as unknown as SenderProfileRead["profile"],
        logo: logo
          ? { mime: "image/png", base64: String(logo) }
          : remove
            ? null
            : world.sender.logo,
      };
      return { revision: world.sender.revision, logo_sha256: null };
    }
    case "receivables.dunning.policy.save": {
      const policy = { ...payload };
      delete policy.expected_revision;
      world.policy = {
        ...world.policy,
        revision: world.policy.revision + 1,
        policy: policy as unknown as DunningPolicyRead["policy"],
      };
      return { revision: world.policy.revision };
    }
    case "receivables.dunning.policy.activate":
    case "receivables.dunning.policy.deactivate":
      world.policy = { ...world.policy, active: operation.endsWith(".activate") };
      return { active: world.policy.active };
    case "projects.recurring.create": {
      const id = `rt-${world.templates.length + 1}`;
      world.templates.push(
        template({
          template_id: id,
          frequency: String(payload.frequency),
          cycles_total: payload.cycles_total as number | null,
          generated_count: 0,
          lines: null,
          amount: null,
          version_no: null,
        }),
      );
      return { template: { template_id: id } };
    }
    case "projects.recurring.add_version": {
      const row = world.templates.find((known) => known.template_id === payload.template_id);
      const spec = payload.spec as { lines: RecurringTemplate["lines"] };
      if (row) Object.assign(row, { lines: spec.lines, version_no: (row.version_no ?? 0) + 1 });
      return {};
    }
    case "projects.recurring.transition":
    case "projects.recurring.cancel": {
      const row = world.templates.find((known) => known.template_id === payload.template_id);
      const next = operation.endsWith("cancel")
        ? "CANCELLED"
        : payload.transition === "SUSPEND"
          ? "SUSPENDED"
          : "ACTIVE";
      if (row) Object.assign(row, { lifecycle: next, row_version: row.row_version + 1 });
      return {};
    }
    default:
      return null;
  }
}

/** Answer one request, recording it with the rest. */
export async function respondSending(
  world: SendingWorld,
  input: RequestInfo | URL,
  init: RequestInit = {},
): Promise<Response> {
  const { pathname } = new URL(String(input));
  const { firm, refusals } = world.setup;
  const name = pathname.replace(/^\/api\/v2\/finance\/(reads|commands)\//, "");
  const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
  const record = () => firm.calls.push({ method: init.method ?? "GET", path: pathname, body });
  if (name !== pathname && !refusals[name]) {
    const answer = pathname.includes("/reads/") ? readName(world, name) : null;
    if (answer) {
      record();
      return answer;
    }
    if (pathname.includes("/commands/")) {
      const key = `${name} ${body?.idempotency_key}`;
      const result = world.setup.receipts[key] ?? run(world, name, body?.payload ?? {});
      if (result) {
        record();
        world.setup.receipts[key] = result;
        return json({ receipt: { operation: name, state: "SUCCEEDED", result }, effects: [] });
      }
    }
  }
  return respondSetup(world.setup, input, init);
}
