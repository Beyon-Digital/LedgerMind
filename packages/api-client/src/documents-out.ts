//! What a customer receives: the sender's details, PDFs, links, email,
//! reminders, statements and recurring invoices.
//!
//! Every amount in a `DocumentView` or `StatementView` is text already printed
//! with two decimals (ADR-0019). Show it as it is; never parse or add it.
//! Every other amount is the usual four-decimal text.

import { ApiError } from "./errors";
import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type { JsonRecord, Paged } from "./finance-v2";
import { rawRequest, requestJson } from "./http";
import type { CallOptions } from "./http";

// ---------------------------------------------------------------------------
// what a customer sees
// ---------------------------------------------------------------------------

export interface DocumentContact {
  name: string;
  /** Only when it is not the name used on documents. */
  legal_name: string | null;
  address_lines: string[];
  tax_id_label: string | null;
  tax_id: string | null;
  phone: string | null;
  email: string | null;
}

export interface DocumentBank {
  account_name: string | null;
  account_number: string;
  bank_name: string | null;
  branch: string | null;
  routing_label: string;
  routing_code: string | null;
}

export interface NamedAmount {
  label: string;
  amount: string;
}

export interface DocumentLineView {
  description: string;
  hsn_sac: string | null;
  quantity: string;
  unit: string | null;
  unit_price: string;
  discount: string | null;
  tax_rate: string | null;
  amount: string;
}

/** Subtotal + taxes + rounding is always the total. */
export interface DocumentView {
  kind: "INVOICE" | "QUOTE" | "CREDIT_NOTE";
  title: string;
  number: string;
  issue_date: string;
  /** When payment is due, or how long a quote is valid. */
  due_date: string | null;
  currency: string;
  seller: DocumentContact;
  buyer: DocumentContact;
  place_of_supply: string | null;
  original: { number: string; issue_date: string | null } | null;
  reason: string | null;
  lines: DocumentLineView[];
  prices_include_tax: boolean;
  subtotal: string;
  taxes: NamedAmount[];
  rounding: string | null;
  total: string;
  /** The four-decimal total in the books, when it is not the printed one. */
  exact_total: string | null;
  /** The customer accounts for the tax on this supply (reverse charge). */
  tax_payable_by_recipient: boolean;
  /** Those taxes, when stated; not part of the total. */
  reverse_charge: NamedAmount[];
  tax_summary: {
    hsn_sac: string | null;
    taxable: string;
    taxes: NamedAmount[];
  }[];
  memo: string | null;
  footer_note: string | null;
  /** Always null here: `payment` says where to pay, while something is owed. */
  bank: DocumentBank | null;
  upi_id: string | null;
}

export interface StatementSection {
  currency: string;
  opening: string;
  lines: {
    date: string;
    detail: string;
    reference: string;
    amount: string;
    balance: string;
  }[];
  closing: string;
  exact_closing: string | null;
}

export interface StatementView {
  kind: "STATEMENT";
  title: string;
  from: string;
  to: string;
  seller: DocumentContact;
  buyer: DocumentContact;
  /** One for each currency; never add them together. */
  sections: StatementSection[];
  footer_note: string | null;
  bank: DocumentBank | null;
  upi_id: string | null;
}

export type DocumentPayment =
  | {
      state: "OPEN";
      amount_due: string;
      bank: DocumentBank | null;
      upi_id: string | null;
      /** Draw this as a QR code; it is also a link on a phone. */
      upi_payload: string | null;
    }
  | {
      state: "SETTLED";
      amount_due: null;
      bank: null;
      upi_id: null;
      upi_payload: null;
    };

export interface DocumentImage {
  mime: "image/png" | "image/jpeg";
  base64: string;
}

export interface PublicDocument {
  document: DocumentView | StatementView;
  /** Null for anything but an invoice. */
  payment: DocumentPayment | null;
  logo: DocumentImage | null;
  expires_at: string;
  /** Null when this link cannot stop reminders. */
  reminders: "ON" | "STOPPED" | null;
}

/** What a page can say about a link that did not open. */
export type PublicDocumentFailure =
  | "closed"
  | "busy"
  | "no_pdf"
  | "unavailable";

export type PublicDocumentResult<T> =
  | { ok: true; data: T }
  | { ok: false; failure: PublicDocumentFailure };

function publicPath(token: string, rest = ""): string {
  return `/api/v2/public/documents/${encodeURIComponent(token)}${rest}`;
}

function publicFailure(status: number): PublicDocumentFailure {
  if (status === 404) return "closed";
  if (status === 429) return "busy";
  if (status === 422) return "no_pdf";
  return "unavailable";
}

async function publicCall<T>(
  baseUrl: string,
  token: string,
  rest: string,
  method: "GET" | "POST",
  fetchImpl: typeof fetch,
): Promise<PublicDocumentResult<T>> {
  try {
    const response = await fetchImpl(`${baseUrl}${publicPath(token, rest)}`, {
      method,
      // A customer has no session; one that exists in this browser stays out.
      credentials: "omit",
      cache: "no-store",
      referrerPolicy: "no-referrer",
    });
    if (!response.ok)
      return { ok: false, failure: publicFailure(response.status) };
    const body = (await response.json()) as { data: T };
    return { ok: true, data: body.data };
  } catch {
    return { ok: false, failure: "unavailable" };
  }
}

/** The page at `/d/{token}`. These calls send no sign-in and no workspace. */
export const publicDocumentApi = {
  get: (baseUrl: string, token: string, fetchImpl: typeof fetch = fetch) =>
    publicCall<PublicDocument>(baseUrl, token, "", "GET", fetchImpl),
  /** Only on a click: mail scanners open every link in an email. */
  stopReminders: (
    baseUrl: string,
    token: string,
    fetchImpl: typeof fetch = fetch,
  ) =>
    publicCall<{ reminders: "STOPPED" }>(
      baseUrl,
      token,
      "/stop-reminders",
      "POST",
      fetchImpl,
    ),
  /** An address for a plain link or button. */
  pdfUrl: (baseUrl: string, token: string) =>
    `${baseUrl}${publicPath(token, "/pdf")}`,
};

// ---------------------------------------------------------------------------
// sender profile
// ---------------------------------------------------------------------------

export interface SenderProfile {
  business_name: string;
  address_lines?: string[];
  city?: string | null;
  state?: string | null;
  postal_code?: string | null;
  /** Two letters, such as IN. */
  country?: string | null;
  phone?: string | null;
  tax_id_label?: string | null;
  tax_id?: string | null;
  bank?: {
    account_name?: string | null;
    account_number: string;
    bank_name?: string | null;
    branch?: string | null;
    routing_label?: string | null;
    routing_code?: string | null;
  } | null;
  /** name@handle */
  upi_id?: string | null;
  reply_to_email?: string | null;
  footer_note?: string | null;
}

export interface SenderProfileRead {
  /** 0 before the first save. */
  revision: number;
  profile: SenderProfile | null;
  logo: DocumentImage | null;
}

/** Leave both out to keep the logo. A new one is a PNG or JPEG of at most
 * 40 KB, as base64 without a data: prefix. */
export type SenderLogoChange =
  | { logo_base64: string; remove_logo?: never }
  | { remove_logo: true; logo_base64?: never }
  | { logo_base64?: never; remove_logo?: never };

export const MAX_SENDER_LOGO_BYTES = 40 * 1024;

export type PresentationGap =
  | "sender_profile"
  | "seller_address"
  | "seller_tax_id"
  | "buyer"
  | "buyer_address"
  | "place_of_supply"
  | "hsn_sac";

// ---------------------------------------------------------------------------
// links, delivery, reminders
// ---------------------------------------------------------------------------

export type LinkTarget = { header_id: string } | { statement_id: string };

export interface DocumentLink {
  link_id: string;
  state: "LIVE" | "EXPIRED" | "REVOKED";
  /** Only for a live link. */
  url: string | null;
  created_at: string;
  created_by_kind: string;
  created_by_id: string;
  expires_at: string;
  revoked_at: string | null;
  views: number;
  last_viewed_at: string | null;
}

export interface DocumentDelivery {
  intent_id: string;
  status: "QUEUED" | "DELIVERED" | "DEAD" | "CANCELLED";
  recipient_address: string | null;
  /** Null for one queued before emails were pinned. */
  purpose: "DOCUMENT" | "REMINDER" | null;
  subject: string | null;
  created_at: string;
  created_by_kind: string;
  created_by_id: string;
  delivered_at: string | null;
  attempt_count: number;
  reason: string | null;
  needs_decision: boolean;
  link_id: string | null;
  link_expires_at: string | null;
  link_revoked_at: string | null;
  link_views: number;
  last_viewed_at: string | null;
}

export type EmailScope = "REMINDERS" | "ALL";

export interface EmailPreferences {
  reminders_blocked: boolean;
  all_blocked: boolean;
  events: {
    scope: EmailScope;
    action: "OPT_OUT" | "OPT_IN";
    reason: string | null;
    recorded_at: string;
    recorded_by_id: string | null;
    /** The customer did it from a link. */
    by_customer: boolean;
    party_id: string;
    party_name: string;
    /** Recorded on a customer since merged into this one. */
    inherited: boolean;
  }[];
}

export type ReminderTone = "FRIENDLY" | "FIRM" | "FINAL";

export interface DunningPolicy {
  /** 1 to 6, earliest first; days from the due date, negative before it. */
  stages: { offset_days: number; tone: ReminderTone }[];
  /** Four-decimal text; nothing at or below it is chased. */
  minimum_open_amount: string;
  /** 0 to 23 in the business's own time zone. */
  send_hour: number;
}

export interface DunningPolicyRead {
  revision: number;
  policy: DunningPolicy | null;
  /** Off until a person turns it on. */
  active: boolean;
  suggested: DunningPolicy;
  /** Why mail cannot be sent from here, if it cannot. */
  unavailable_reason: string | null;
}

export interface DunningNotice {
  notice_id: string;
  open_item_id: string;
  header_id: string;
  document_number: string;
  party_id: string;
  /** Null for one a person sent. */
  offset_days: number | null;
  run_date: string;
  status: "QUEUED" | "SKIPPED";
  skip_reason: string | null;
  tone: ReminderTone;
  open_amount: string;
  currency: string;
  due_date: string;
  intent_id: string | null;
  recipient_address: string | null;
  delivery_status: DocumentDelivery["status"] | null;
  delivery_reason: string | null;
  delivered_at: string | null;
  created_by_kind: string;
  created_by_id: string;
  created_at: string;
}

export interface DunningPreview {
  today: string;
  items: {
    open_item_id: string;
    header_id: string;
    document_number: string;
    party_id: string;
    party_name: string;
    currency: string;
    open_amount: string;
    due_date: string;
    send: { offset_days: number; tone: ReminderTone } | null;
    skip_reason: string | null;
  }[];
  has_more: boolean;
}

export interface PreparedStatement {
  statement_id: string;
  period_start: string;
  period_end: string;
  created_at: string;
  created_by_id: string;
}

const REASONS: Record<string, string> = {
  email_not_configured: "Email is not set up for this app yet.",
  public_url_not_configured: "The address customers open is not set up yet.",
  document_links_not_configured: "Customer links are not set up yet.",
  recipient_opted_out: "This customer asked not to receive this email.",
  recipient_missing: "This customer has no email address.",
  invoice_paid: "The invoice was paid first.",
  invoice_disputed: "The invoice is in dispute.",
  nothing_is_owed: "Nothing is owed on this invoice.",
  payment_promised: "The customer promised to pay by a later date.",
  below_minimum: "The amount is too small to chase.",
  superseded: "A later reminder was sent instead.",
  document_state: "The document was cancelled first.",
  document_void: "The document was cancelled.",
  document_not_issued: "Issue the document first.",
  content_not_pinned: "It was queued before this email existed. Send it again.",
  link_not_live: "Its link has expired or was turned off. Send it again.",
  mail_gateway_refused: "The email address was refused.",
  mail_gateway_unreachable: "The email service could not be reached.",
  statement_too_long: "Choose a shorter period.",
  dunning_policy_missing: "Save a reminder schedule first.",
};

/** A reason code from a refusal, a delivery or a notice, in words. Codes may
 * carry a prefix (`send_failed:`) or detail (`recipient_invalid:domain`). */
export function documentsOutReason(code: string | null | undefined): string {
  if (!code) return "";
  if (code.includes("unsupported_glyphs"))
    return "The PDF cannot show some of these letters. The online page can.";
  if (code.includes("recipient_invalid"))
    return "The email address is not valid.";
  for (const part of code.split(":")) {
    const words = REASONS[part.trim()];
    if (words) return words;
  }
  return "It could not be sent.";
}

// ---------------------------------------------------------------------------
// recurring invoices
// ---------------------------------------------------------------------------

export interface RecurringLine {
  description: string;
  quantity: string;
  unit_price: string;
  uom_code?: string | null;
  discount_percent?: string | null;
  tax_code?: string | null;
  catalog_item_id?: string | null;
  account_id?: string | null;
}

export interface RecurringTemplate {
  template_id: string;
  code: string;
  document_kind: "INVOICE" | "BILL";
  generation_mode: "DRAFT" | "APPROVAL_INTENT";
  party_id: string;
  party_name: string;
  currency: string;
  frequency: string;
  lifecycle: "ACTIVE" | "SUSPENDED" | "COMPLETED" | "CANCELLED";
  start_date: string;
  end_date: string | null;
  cycles_total: number | null;
  renewal: string;
  next_period_start: string;
  generated_count: number;
  row_version: number;
  created_at: string;
  /** The version in force; null when its lines were never saved. */
  version_no: number | null;
  effective_from: string | null;
  amount_kind: "FIXED" | "METERED";
  /** Before tax. */
  amount: string | null;
  lines: RecurringLine[] | null;
}

export interface RecurringOccurrence {
  occurrence_id: string;
  occurrence_key: string;
  occurrence_index: number;
  period_start: string;
  period_end: string;
  state: "PENDING" | "GENERATED" | "FAILED" | "SKIPPED";
  template_version_no: number | null;
  expected_amount: string | null;
  currency: string | null;
  failure_reason: string | null;
  generated_at: string | null;
  header_id: string | null;
  document_status: "DRAFT" | "ISSUED" | "VOID" | null;
  document_number: string | null;
  approval_id: string | null;
}

export interface NewRecurringInvoice {
  code: string;
  book_id: string;
  party_id: string;
  currency: string;
  frequency: "MONTHLY" | "QUARTERLY" | "ANNUAL";
  start_date: string;
  end_date?: string | null;
  cycles_total?: number | null;
  lines: RecurringLine[];
}

// ---------------------------------------------------------------------------
// calls
// ---------------------------------------------------------------------------

type Query = Record<string, string | number | null | undefined>;

function readPath(name: string, query: Query = {}): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query))
    if (value !== null && value !== undefined && value !== "")
      params.set(key, String(value));
  const text = params.toString();
  return `/api/v2/finance/reads/${name}${text ? `?${text}` : ""}`;
}

async function read<T>(
  name: string,
  query: Query,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(await requestJson(readPath(name, query), {}, options));
}

async function run<T>(
  operation: string,
  payload: object,
  key: string,
  options: CallOptions,
): Promise<T> {
  const done = await financeV2Api.commandWithRecovery(
    operation,
    payload as JsonRecord,
    key,
    options,
  );
  return done.receipt.result as T;
}

/** `needs` names the document whose facts must be frozen before its PDF can be
 * drawn: one issued before the app recorded them. A read never writes, so the
 * command runs once and the read is repeated. */
async function pdf(path: string, options: CallOptions, needs?: string) {
  const get = () => rawRequest(path, {}, options).then((r) => r.blob());
  try {
    return await get();
  } catch (e) {
    const missing =
      e instanceof ApiError && e.message.includes("presentation_not_captured");
    if (!needs || !missing) throw e;
    const operation = "commercial.document.capture_presentation";
    await run(
      operation,
      { header_id: needs },
      `${operation}-${needs}`,
      options,
    );
    return get();
  }
}

/** `key` is the caller's idempotency key: one for each thing a person did, kept
 * across retries of it. */
export const documentsOutApi = {
  senderProfile: (options: CallOptions = {}) =>
    read<SenderProfileRead>("commercial/get_sender_profile", {}, options),
  /** `expectedRevision` is the one the person edited. */
  saveSenderProfile: (
    profile: SenderProfile,
    logo: SenderLogoChange,
    expectedRevision: number,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ revision: number; logo_sha256: string | null }>(
      "commercial.sender_profile.save",
      { ...profile, ...logo, expected_revision: expectedRevision },
      key,
      options,
    ),
  /** What issuing this draft would record as not on file. */
  presentationGaps: async (headerId: string, options: CallOptions = {}) =>
    (
      await read<{ missing: PresentationGap[] }>(
        "commercial/preview_presentation_gaps",
        { header_id: headerId },
        options,
      )
    ).missing,

  documentPdf: (headerId: string, options: CallOptions = {}): Promise<Blob> =>
    pdf(
      readPath("commercial/document_pdf", { header_id: headerId }),
      options,
      headerId,
    ),

  prepareStatement: (
    input: { party_id: string; from: string; to: string },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ statement_id: string; missing: PresentationGap[] }>(
      "receivables.statement.prepare",
      input,
      key,
      options,
    ),
  statements: (partyId: string, options: CallOptions = {}) =>
    read<Paged<PreparedStatement>>(
      "receivables/list_statements",
      { party_id: partyId },
      options,
    ),
  statementPdf: (statementId: string, options: CallOptions = {}) =>
    pdf(
      readPath("receivables/statement_pdf", { statement_id: statementId }),
      options,
    ),

  links: (target: LinkTarget, options: CallOptions = {}) =>
    read<Paged<DocumentLink>>(
      "commercial/list_document_links",
      { ...target },
      options,
    ),
  /** Makes a link and returns it with its address, which the command itself
   * never returns (it would be kept in the receipt). */
  createLink: async (
    target: LinkTarget,
    expiresInDays: number,
    key: string,
    options: CallOptions = {},
  ): Promise<DocumentLink> => {
    const made = await run<{ link_id: string }>(
      "commercial.document_link.create",
      { ...target, expires_in_days: expiresInDays },
      key,
      options,
    );
    const all = await documentsOutApi.links(target, options);
    const link = all.items.find((l) => l.link_id === made.link_id);
    if (!link) throw new ApiError(404, "not_found", "The link was not found.");
    return link;
  },
  revokeLink: (linkId: string, key: string, options: CallOptions = {}) =>
    run<{ link_id: string }>(
      "commercial.document_link.revoke",
      { link_id: linkId },
      key,
      options,
    ),

  /** Emails an issued document. The same version is sent once however often
   * this is called; `again` (a number above any used before) sends another. */
  send: (
    input: { headerId: string; recipientChannelId?: string; again?: number },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{
      intent_id: string;
      deduplicated: boolean;
      recipient_address: string;
    }>(
      "document_delivery.dispatch",
      {
        header_id: input.headerId,
        channel: "EMAIL",
        recipient_channel_id: input.recipientChannelId ?? null,
        locale: null,
        purpose: input.again ? `RESEND-${input.again}` : null,
      },
      key,
      options,
    ),
  /** Tries again one that failed for good. */
  retryDelivery: (intentId: string, key: string, options: CallOptions = {}) =>
    run<{ intent_id: string }>(
      "document_delivery.requeue",
      { intent_id: intentId },
      key,
      options,
    ),
  deliveries: (headerId: string, options: CallOptions = {}) =>
    read<Paged<DocumentDelivery>>(
      "integrations/list_document_deliveries",
      { header_id: headerId },
      options,
    ),

  emailPreferences: (partyId: string, options: CallOptions = {}) =>
    read<EmailPreferences>(
      "commercial/get_email_preferences",
      { party_id: partyId },
      options,
    ),
  setEmailPreference: (
    input: {
      party_id: string;
      scope: EmailScope;
      action: "OPT_OUT" | "OPT_IN";
      reason: string;
    },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ blocked: boolean }>(
      "commercial.party.email_preference.set",
      input,
      key,
      options,
    ),

  /** One a day for each invoice; a second one that day is the first one. */
  sendReminder: (
    input: { open_item_id: string; recipient_channel_id?: string },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ intent_id: string; deduplicated: boolean }>(
      "receivables.reminder.send",
      input,
      key,
      options,
    ),
  dunningNotices: (
    of: { header_id: string } | { party_id: string },
    options: CallOptions = {},
  ) =>
    read<Paged<DunningNotice>>(
      "receivables/list_dunning_notices",
      { ...of },
      options,
    ),
  dunningPolicy: (options: CallOptions = {}) =>
    read<DunningPolicyRead>("receivables/get_dunning_policy", {}, options),
  previewDunning: (options: CallOptions = {}) =>
    read<DunningPreview>("receivables/preview_dunning", {}, options),
  saveDunningPolicy: (
    policy: DunningPolicy,
    expectedRevision: number,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ revision: number }>(
      "receivables.dunning.policy.save",
      { ...policy, expected_revision: expectedRevision },
      key,
      options,
    ),
  setDunningActive: (active: boolean, key: string, options: CallOptions = {}) =>
    run<{ active: boolean }>(
      `receivables.dunning.policy.${active ? "activate" : "deactivate"}`,
      {},
      key,
      options,
    ),

  recurringTemplates: (
    query: {
      kind?: "INVOICE" | "BILL";
      lifecycle?: RecurringTemplate["lifecycle"];
      party_id?: string;
      cursor?: string;
      limit?: number;
    } = {},
    options: CallOptions = {},
  ) =>
    read<Paged<RecurringTemplate>>(
      "projects/list_recurring_templates",
      query,
      options,
    ),
  recurringOccurrences: (
    query: { template_id: string; cursor?: string; limit?: number },
    options: CallOptions = {},
  ) =>
    read<Paged<RecurringOccurrence>>(
      "projects/list_recurring_occurrences",
      query,
      options,
    ),
  /** Makes drafts only; a person issues and sends each one. Creating a
   * recurring invoice does not store its lines, so they are added as its first
   * version. A retry with the same `key` finishes what is left. */
  createRecurringInvoice: async (
    input: NewRecurringInvoice,
    key: string,
    options: CallOptions = {},
  ): Promise<{ template_id: string }> => {
    const { lines, ...rest } = input;
    const spec = { kind: "FIXED", lines };
    const made = await run<{ template: { template_id: string } }>(
      "projects.recurring.create",
      {
        ...rest,
        end_date: input.end_date ?? null,
        cycles_total: input.cycles_total ?? null,
        project_id: null,
        document_kind: "INVOICE",
        generation_mode: "DRAFT",
        renewal: "NONE",
        renewal_cycles: null,
        max_renewals: null,
        spec,
      },
      `${key}-template`,
      options,
    );
    const template_id = made.template.template_id;
    await documentsOutApi.changeRecurringLines(
      { template_id, effective_from: input.start_date, lines },
      `${key}-lines`,
      options,
    );
    return { template_id };
  },
  /** New lines from a period on; earlier periods keep theirs. The server works
   * out the amount. */
  changeRecurringLines: (
    input: {
      template_id: string;
      effective_from: string;
      lines: RecurringLine[];
    },
    key: string,
    options: CallOptions = {},
  ) =>
    run<JsonRecord>(
      "projects.recurring.add_version",
      {
        template_id: input.template_id,
        effective_from: input.effective_from,
        spec: { kind: "FIXED", lines: input.lines },
      },
      key,
      options,
    ),
};
