//! What a customer opens from an email or a message: one document, on a phone,
//! without an account. It answers "how much, by when, how do I pay", offers the
//! PDF, and shows the document itself. `/stop` turns payment reminders off, and
//! only on a tap: mail scanners open every link in an email.
//!
//! Expression brief
//! - Context: someone else's customer, once, on a phone, often in a mail app.
//! - Personality: plain, trustworthy, brief.
//! - Baseline: low. It is a bill.
//! - Peaks: the amount due with its date, and the one way to pay beside it.
//! - Quiet zones: lines, taxes, addresses, the small print.
//! - Levers: one large figure, one contained block to pay from.
//! - Guardrails: the sender leads, not this app; money never moves; a link that
//!   does not open says the same thing whatever the reason; 44px targets.

import { useCallback, useEffect, useState } from "react";
import {
  publicDocumentApi,
  type DocumentBank,
  type DocumentContact,
  type DocumentPayment,
  type DocumentView,
  type NamedAmount,
  type PublicDocument,
  type PublicDocumentFailure,
  type StatementView,
} from "@finops/api-client";

import { formatDate } from "../lib/dates";
import { QrCode } from "./QrCode";
import { documentHref, stopHref, type PublicLink } from "./link";
import { printed } from "./money";
import { downloadPdf } from "./pdf";

const PAGE = "mx-auto flex w-full max-w-2xl flex-col gap-8 px-4 py-8 sm:px-6";
const BUTTON =
  "inline-flex h-11 items-center justify-center rounded-control border px-5 text-base font-medium no-underline";
const PRIMARY = `${BUTTON} border-transparent bg-accent text-accent-fg hover:bg-accent-hover`;
const SECONDARY = `${BUTTON} border-border-strong bg-transparent text-text hover:bg-surface-2`;

const day = (iso: string): string => formatDate(iso, { dateStyle: "medium" }) ?? iso;

function useTitle(title: string): void {
  useEffect(() => {
    document.title = title;
  }, [title]);
}

// ---------------------------------------------------------------------------
// a link that did not open
// ---------------------------------------------------------------------------

const FAILURES: Record<PublicDocumentFailure, { title: string; body: string; retry: boolean }> = {
  // One answer for a link that is unknown, expired, turned off or whose
  // document was cancelled.
  closed: {
    title: "This link isn’t available",
    body: "Ask the sender for a new one.",
    retry: false,
  },
  busy: { title: "Too many tries", body: "Wait a minute, then try again.", retry: true },
  no_pdf: { title: "There is no PDF", body: "This page has everything on it.", retry: false },
  unavailable: { title: "This didn’t load", body: "Check your connection.", retry: true },
};

function Failure({
  failure,
  onRetry,
}: {
  failure: PublicDocumentFailure;
  onRetry: () => void;
}): React.JSX.Element {
  const { title, body, retry } = FAILURES[failure];
  useTitle(title);
  return (
    <main className={PAGE}>
      <div role="alert" className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold">{title}</h1>
        <p className="text-text-2">{body}</p>
      </div>
      {retry ? (
        <div>
          <button type="button" className={SECONDARY} onClick={onRetry}>
            Try again
          </button>
        </div>
      ) : null}
    </main>
  );
}

// ---------------------------------------------------------------------------
// paying
// ---------------------------------------------------------------------------

/** One fact a person types into a bank app, with a way to copy it. */
function Copyable({ label, value }: { label: string; value: string }): React.JSX.Element {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      /* the value is on screen to select */
    }
  };
  return (
    <div className="flex items-center justify-between gap-3 border-t border-border py-1">
      <div className="min-w-0">
        <dt className="text-xs text-text-3">{label}</dt>
        <dd className="break-words font-medium tabular-nums">{value}</dd>
      </div>
      <button
        type="button"
        aria-label={`Copy ${label}`}
        className="h-11 shrink-0 border-0 bg-transparent px-2 text-sm font-medium text-accent"
        onClick={() => void copy()}
      >
        <span aria-live="polite">{copied ? "Copied" : "Copy"}</span>
      </button>
    </div>
  );
}

function BankDetails({
  bank,
  upiId,
}: {
  bank: DocumentBank | null;
  upiId: string | null;
}): React.JSX.Element | null {
  if (!bank && !upiId) return null;
  return (
    <dl className="flex flex-col">
      {upiId ? <Copyable label="UPI ID" value={upiId} /> : null}
      {bank ? (
        <>
          {bank.account_name ? <Copyable label="Account name" value={bank.account_name} /> : null}
          <Copyable label="Account number" value={bank.account_number} />
          {bank.routing_code ? (
            <Copyable label={bank.routing_label} value={bank.routing_code} />
          ) : null}
          {bank.bank_name || bank.branch ? (
            <div className="border-t border-border py-3">
              <dt className="text-xs text-text-3">Bank</dt>
              <dd>{[bank.bank_name, bank.branch].filter(Boolean).join(", ")}</dd>
            </div>
          ) : null}
        </>
      ) : null}
    </dl>
  );
}

function PayBlock({ payment }: { payment: DocumentPayment }): React.JSX.Element | null {
  if (payment.state !== "OPEN" || (!payment.upi_payload && !payment.bank && !payment.upi_id)) {
    return null;
  }
  return (
    <section
      aria-labelledby="pay"
      className="flex flex-col gap-5 rounded-card border border-border bg-surface p-5 sm:p-6"
    >
      <h2 id="pay" className="text-lg font-semibold">
        How to pay
      </h2>
      <div className="flex flex-col gap-5 sm:flex-row sm:items-start sm:gap-8">
        {payment.upi_payload ? (
          <div className="flex w-full flex-col items-center gap-3 sm:w-1/3">
            {/* A phone opens its own UPI app; another screen is scanned. */}
            <a
              href={payment.upi_payload}
              className={`${PRIMARY} hidden w-full pointer-coarse:inline-flex`}
            >
              Pay with UPI
            </a>
            <div className="w-2/3 sm:w-full">
              <QrCode text={payment.upi_payload} label="UPI QR code" />
            </div>
          </div>
        ) : null}
        <div className="min-w-0 flex-1">
          <BankDetails bank={payment.bank} upiId={payment.upi_id} />
        </div>
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------
// the document
// ---------------------------------------------------------------------------

function Contact({
  label,
  contact,
}: {
  label: string;
  contact: DocumentContact;
}): React.JSX.Element {
  return (
    <div className="flex min-w-0 flex-col text-sm text-text-2">
      <h3 className="text-xs font-medium text-text-3">{label}</h3>
      <p className="text-base font-medium text-text">{contact.name}</p>
      {contact.legal_name ? <p>{contact.legal_name}</p> : null}
      {contact.address_lines.map((line) => (
        <p key={line}>{line}</p>
      ))}
      {contact.tax_id ? (
        <p>{[contact.tax_id_label, contact.tax_id].filter(Boolean).join(" ")}</p>
      ) : null}
      {contact.phone ? (
        <p>
          <a href={`tel:${contact.phone.replace(/[^+\d]/g, "")}`} className="inline-block py-1">
            {contact.phone}
          </a>
        </p>
      ) : null}
      {contact.email ? (
        <p className="break-words">
          <a href={`mailto:${contact.email}`} className="inline-block py-1">
            {contact.email}
          </a>
        </p>
      ) : null}
    </div>
  );
}

function Amount({
  label,
  amount,
  currency,
  strong = false,
}: {
  label: string;
  amount: string;
  currency: string;
  strong?: boolean;
}): React.JSX.Element {
  return (
    <div className={`flex justify-between gap-4 ${strong ? "text-lg font-semibold" : ""}`}>
      <dt className={strong ? undefined : "text-text-2"}>{label}</dt>
      <dd className="whitespace-nowrap tabular-nums">{printed(amount, currency)}</dd>
    </div>
  );
}

const amounts = (rows: readonly NamedAmount[], currency: string) =>
  rows.map((row) => (
    <Amount key={row.label} label={row.label} amount={row.amount} currency={currency} />
  ));

function Lines({ view }: { view: DocumentView }): React.JSX.Element {
  const { currency } = view;
  return (
    <ul aria-label="Lines" className="flex flex-col border-t border-border">
      {view.lines.map((line, index) => (
        <li key={index} className="flex justify-between gap-4 border-b border-border py-3">
          <div className="min-w-0">
            <p className="break-words font-medium">{line.description}</p>
            <p className="text-sm text-text-2">
              {[
                `${[line.quantity, line.unit].filter(Boolean).join(" ")} × ${printed(line.unit_price, currency)}`,
                line.discount ? `Discount ${printed(line.discount, currency)}` : null,
                line.tax_rate ? `Tax ${line.tax_rate}` : null,
                line.hsn_sac ? `HSN/SAC ${line.hsn_sac}` : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          </div>
          <p className="whitespace-nowrap font-medium tabular-nums">
            {printed(line.amount, currency)}
          </p>
        </li>
      ))}
    </ul>
  );
}

function Totals({ view }: { view: DocumentView }): React.JSX.Element {
  const { currency } = view;
  return (
    <dl className="flex w-full flex-col gap-2 sm:ml-auto sm:max-w-sm">
      <Amount label="Subtotal" amount={view.subtotal} currency={currency} />
      {amounts(view.taxes, currency)}
      {view.rounding ? (
        <Amount label="Rounding" amount={view.rounding} currency={currency} />
      ) : null}
      <Amount label="Total" amount={view.total} currency={currency} strong />
      {view.prices_include_tax ? <p className="text-sm text-text-2">Prices include tax.</p> : null}
    </dl>
  );
}

function ReverseCharge({ view }: { view: DocumentView }): React.JSX.Element | null {
  if (!view.tax_payable_by_recipient) return null;
  return (
    <section className="flex flex-col gap-2 text-sm">
      <h2 className="text-base font-semibold">Tax is payable by the customer (reverse charge)</h2>
      {view.reverse_charge.length > 0 ? (
        <dl className="flex flex-col gap-1">{amounts(view.reverse_charge, view.currency)}</dl>
      ) : null}
    </section>
  );
}

function TaxSummary({ view }: { view: DocumentView }): React.JSX.Element | null {
  if (view.tax_summary.length === 0) return null;
  return (
    <details>
      <summary className="py-3 font-medium">Tax summary</summary>
      <ul className="flex flex-col gap-3 text-sm">
        {view.tax_summary.map((group, index) => (
          <li key={index} className="border-t border-border pt-3">
            {group.hsn_sac ? <p className="font-medium">{`HSN/SAC ${group.hsn_sac}`}</p> : null}
            <dl className="flex flex-col gap-1">
              <Amount label="Taxable" amount={group.taxable} currency={view.currency} />
              {amounts(group.taxes, view.currency)}
            </dl>
          </li>
        ))}
      </ul>
    </details>
  );
}

function StatementSections({ view }: { view: StatementView }): React.JSX.Element {
  return (
    <>
      {view.sections.map((section) => (
        <section
          key={section.currency}
          aria-label={`Statement in ${section.currency}`}
          className="flex flex-col gap-3"
        >
          <dl>
            <Amount label="Opening balance" amount={section.opening} currency={section.currency} />
          </dl>
          <ul className="flex flex-col border-t border-border">
            {section.lines.map((line, index) => (
              <li key={index} className="flex justify-between gap-4 border-b border-border py-3">
                <div className="min-w-0">
                  <p className="break-words font-medium">
                    {[line.detail, line.reference].filter(Boolean).join(" ")}
                  </p>
                  <p className="text-sm text-text-2">{day(line.date)}</p>
                </div>
                <div className="text-right tabular-nums">
                  <p className="whitespace-nowrap font-medium">
                    {printed(line.amount, section.currency)}
                  </p>
                  <p className="whitespace-nowrap text-sm text-text-2">
                    {`Balance ${printed(line.balance, section.currency)}`}
                  </p>
                </div>
              </li>
            ))}
          </ul>
          <dl>
            <Amount
              label="Closing balance"
              amount={section.closing}
              currency={section.currency}
              strong
            />
          </dl>
        </section>
      ))}
    </>
  );
}

function PdfButton({
  baseUrl,
  token,
  name,
  primary,
}: {
  baseUrl: string;
  token: string;
  name: string;
  primary: boolean;
}): React.JSX.Element {
  const [state, setState] = useState<"idle" | "busy" | PublicDocumentFailure>("idle");
  const get = async () => {
    if (state === "busy") return;
    setState("busy");
    const failure = await downloadPdf(baseUrl, token, name);
    setState(failure ?? "idle");
  };
  const failed = state !== "idle" && state !== "busy" ? FAILURES[state] : null;
  return (
    <div className="flex flex-col items-start gap-2 print:hidden">
      <button
        type="button"
        className={primary ? PRIMARY : SECONDARY}
        aria-busy={state === "busy" || undefined}
        onClick={() => void get()}
      >
        {state === "busy" ? "Getting the PDF…" : "Download PDF"}
      </button>
      {failed ? (
        <p role="alert" className="text-sm text-danger">{`${failed.title}. ${failed.body}`}</p>
      ) : null}
    </div>
  );
}

/** The figure a person came for, in words and large. */
function Lead({ data }: { data: PublicDocument }): React.JSX.Element | null {
  const { document: view, payment } = data;
  if (view.kind === "STATEMENT") {
    return <p className="text-text-2">{`${day(view.from)} to ${day(view.to)}`}</p>;
  }
  const figure = (label: string, amount: string, note: string | null) => (
    <div className="flex flex-col gap-1">
      <p className="text-text-2">{label}</p>
      <p className="text-3xl font-semibold tabular-nums">{printed(amount, view.currency)}</p>
      {note ? <p className="text-text-2">{note}</p> : null}
    </div>
  );
  if (payment?.state === "OPEN") {
    return figure(
      "Amount due",
      payment.amount_due,
      view.due_date ? `Due ${day(view.due_date)}` : null,
    );
  }
  if (payment?.state === "SETTLED") return figure("Total", view.total, "Nothing left to pay");
  if (view.kind === "QUOTE") {
    return figure("Total", view.total, view.due_date ? `Valid until ${day(view.due_date)}` : null);
  }
  return figure("Total", view.total, null);
}

function DocumentScreen({
  baseUrl,
  token,
  data,
}: {
  baseUrl: string;
  token: string;
  data: PublicDocument;
}): React.JSX.Element {
  const { document: view, payment, logo, reminders } = data;
  const name = view.kind === "STATEMENT" ? view.title : `${view.title} ${view.number}`;
  useTitle(`${name} · ${view.seller.name}`);
  const owed = payment?.state === "OPEN";
  return (
    <main className={PAGE}>
      <header className="flex flex-col gap-6">
        <div className="flex items-center gap-3">
          {logo ? (
            <img
              src={`data:${logo.mime};base64,${logo.base64}`}
              alt=""
              className="h-12 w-auto max-w-full object-contain"
            />
          ) : null}
          <p className="min-w-0 break-words text-lg font-semibold">{view.seller.name}</p>
        </div>
        <div className="flex flex-col gap-4">
          <h1 className="text-xl font-semibold">{name}</h1>
          <Lead data={data} />
        </div>
        <PdfButton baseUrl={baseUrl} token={token} name={name} primary={!owed} />
      </header>
      {payment ? <PayBlock payment={payment} /> : null}
      {view.kind === "STATEMENT" ? (
        <StatementSections view={view} />
      ) : (
        <>
          <section aria-label="Details" className="flex flex-col gap-6">
            <dl className="flex flex-wrap gap-x-8 gap-y-3 text-sm">
              <div>
                <dt className="text-text-3">Date</dt>
                <dd>{day(view.issue_date)}</dd>
              </div>
              {view.place_of_supply ? (
                <div>
                  <dt className="text-text-3">Place of supply</dt>
                  <dd>{view.place_of_supply}</dd>
                </div>
              ) : null}
              {view.original ? (
                <div>
                  <dt className="text-text-3">For invoice</dt>
                  <dd>
                    {[
                      view.original.number,
                      view.original.issue_date ? day(view.original.issue_date) : null,
                    ]
                      .filter(Boolean)
                      .join(", ")}
                  </dd>
                </div>
              ) : null}
              {view.reason ? (
                <div>
                  <dt className="text-text-3">Reason</dt>
                  <dd>{view.reason}</dd>
                </div>
              ) : null}
            </dl>
            <Lines view={view} />
            <Totals view={view} />
            <ReverseCharge view={view} />
            <TaxSummary view={view} />
            {view.memo ? <p className="break-words">{view.memo}</p> : null}
          </section>
        </>
      )}
      <section aria-label="From and to" className="grid gap-6 sm:grid-cols-2">
        <Contact label="From" contact={view.seller} />
        <Contact label="To" contact={view.buyer} />
      </section>
      {view.kind === "STATEMENT" && (view.bank || view.upi_id) ? (
        <section aria-label="How to pay" className="flex flex-col gap-3">
          <h2 className="text-lg font-semibold">How to pay</h2>
          <BankDetails bank={view.bank} upiId={view.upi_id} />
        </section>
      ) : null}
      {view.footer_note || reminders ? (
        <footer className="flex flex-col gap-2 border-t border-border pt-4 text-sm text-text-2">
          {view.footer_note ? <p className="break-words">{view.footer_note}</p> : null}
          {reminders === "ON" ? (
            <p className="print:hidden">
              <a href={stopHref(token)} className="inline-flex min-h-11 items-center">
                Stop payment reminders
              </a>
            </p>
          ) : null}
          {reminders === "STOPPED" ? <p>Payment reminders are off.</p> : null}
        </footer>
      ) : null}
    </main>
  );
}

// ---------------------------------------------------------------------------
// stopping reminders
// ---------------------------------------------------------------------------

function StopScreen({
  baseUrl,
  token,
  data,
}: {
  baseUrl: string;
  token: string;
  data: PublicDocument;
}): React.JSX.Element {
  const [reminders, setReminders] = useState(data.reminders);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<PublicDocumentFailure | null>(null);
  const seller = data.document.seller.name;
  const stop = async () => {
    if (busy) return;
    setBusy(true);
    setFailure(null);
    const result = await publicDocumentApi.stopReminders(baseUrl, token);
    setBusy(false);
    if (result.ok) setReminders("STOPPED");
    else setFailure(result.failure);
  };
  const title =
    reminders === "ON"
      ? "Stop payment reminders?"
      : reminders === "STOPPED"
        ? "Payment reminders are off"
        : "There are no reminders to stop";
  useTitle(title);
  const failed = failure ? FAILURES[failure] : null;
  return (
    <main className={PAGE}>
      <div role="status" className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold">{title}</h1>
        <p className="text-text-2">{seller}</p>
      </div>
      {failed ? (
        <p role="alert" className="text-sm text-danger">{`${failed.title}. ${failed.body}`}</p>
      ) : null}
      <div className="flex flex-wrap gap-3">
        {reminders === "ON" ? (
          <button
            type="button"
            className={PRIMARY}
            aria-busy={busy || undefined}
            onClick={() => void stop()}
          >
            {busy ? "Stopping…" : "Stop reminders"}
          </button>
        ) : null}
        <a href={documentHref(token)} className={SECONDARY}>
          See the document
        </a>
      </div>
    </main>
  );
}

// ---------------------------------------------------------------------------

type State =
  | { kind: "loading" }
  | { kind: "ready"; data: PublicDocument }
  | { kind: "failed"; failure: PublicDocumentFailure };

export function PublicDocumentPage({
  baseUrl,
  link,
}: {
  baseUrl: string;
  /** `null` when the address is not a document link at all. */
  link: PublicLink | null;
}): React.JSX.Element {
  const [state, setState] = useState<State>(
    link ? { kind: "loading" } : { kind: "failed", failure: "closed" },
  );
  const token = link?.token ?? null;
  const load = useCallback(async () => {
    if (token === null) return;
    setState({ kind: "loading" });
    const result = await publicDocumentApi.get(baseUrl, token);
    setState(
      result.ok
        ? { kind: "ready", data: result.data }
        : { kind: "failed", failure: result.failure },
    );
  }, [baseUrl, token]);
  useEffect(() => {
    void load();
  }, [load]);

  if (state.kind === "loading") {
    return (
      <main className={PAGE}>
        <div role="status" aria-label="Loading the document" className="flex flex-col gap-4">
          <div className="h-6 w-1/2 rounded-md bg-surface-2" />
          <div className="h-10 w-1/3 rounded-md bg-surface-2" />
          <div className="h-16 w-full rounded-md bg-surface-2" />
        </div>
      </main>
    );
  }
  if (state.kind === "failed" || !link) {
    return (
      <Failure
        failure={state.kind === "failed" ? state.failure : "closed"}
        onRetry={() => void load()}
      />
    );
  }
  return link.stop ? (
    <StopScreen baseUrl={baseUrl} token={link.token} data={state.data} />
  ) : (
    <DocumentScreen baseUrl={baseUrl} token={link.token} data={state.data} />
  );
}
