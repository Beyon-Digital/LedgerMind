import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment, type GstReturnRef } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { clearWorkspace } from "../../lib/active-workspace";
import * as saving from "../../lib/save-file";
import { data, done, json, mount, page, serve, type Call } from "../lists/testTransport";
import { gstMessage, periodWords, returnHref, returnRoute } from "./api";
import {
  calendar,
  calendarReturn,
  FILING,
  heads,
  NOVEMBER,
  prepared,
  row,
  settlement,
  statement,
} from "./fixtures";
import { comparePaid } from "./PaymentDialogs";
import { nextStep, ReturnPage } from "./ReturnPage";
import { ReturnsCalendar } from "./ReturnsCalendar";
import { StatementPage } from "./StatementPage";

const MEDIA = {
  id: "m-1",
  bucket: "media",
  object_key: "k",
  checksum_sha256: "c".repeat(64),
  size_bytes: 9,
  original_filename: "ack.pdf",
};

afterEach(() => {
  toast.clear();
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
  window.history.replaceState({}, "", "/");
});

const ALL = ["entity:manage", "journal:post", "report:export"];

function world(
  handler: (call: Call) => Response | undefined = () => undefined,
  granted: string[] = ALL,
) {
  return serve((call) => {
    const own = handler(call);
    if (own) return own;
    if (call.name === "/api/v2/finance/capabilities")
      return json({ scope: { role: "X", granted_capabilities: granted } });
    if (call.name === "evidence.register") return done({ evidence_id: "ev-7" });
    if (call.name === "core/search_accounts")
      return page([
        { id: "a-bank", account_number: "1000", account_name: "Bank", is_active: true },
      ]);
    if (call.name === "tax/calendar") return data(calendar([]));
    return undefined;
  });
}
const returnWorld = (detail: () => unknown, more?: Parameters<typeof world>[0]) =>
  world((call) => more?.(call) ?? (call.name === "tax/return" ? data(detail()) : undefined));

const attach = (name = "ack.pdf") => {
  vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue(MEDIA as never);
  const input = screen.getByRole("dialog").querySelector<HTMLInputElement>('input[type="file"]')!;
  fireEvent.change(input, {
    target: { files: [new File(["x"], name, { type: "application/pdf" })] },
  });
};

describe("addresses and periods", () => {
  it("round-trip, for a month and a quarter", () => {
    const quarter: GstReturnRef = {
      registration_id: "reg/1",
      form: "GSTR1",
      period_start: "2026-10",
      period_months: 3,
    };
    expect(returnRoute(returnHref(quarter))).toEqual({ kind: "return", ref: quarter });
    expect(returnRoute(returnHref(NOVEMBER))).toEqual({ kind: "return", ref: NOVEMBER });
    expect(periodWords(quarter)).toBe("Oct to Dec 2026");
    expect(returnRoute("/app/tools/tax/returns/r/gstr1/2026-13")).toBeNull();
    expect(returnRoute("/app/tools/tax/returns/r/gstr2b/2026-10-quarter")).toBeNull();
  });
  it("never answers with a bare code", () => {
    expect(gstMessage(new Error("strange_code"))).toBe("That could not be done. Try again.");
  });
});

describe("the calendar", () => {
  it("lists what is due first, with its state in words, and folds away what is done", async () => {
    world((call) =>
      call.name === "tax/calendar"
        ? data(
            calendar([
              calendarReturn({ form: "GSTR3B", due_on: "2026-12-20", status: "DUE_SOON" }),
              calendarReturn({
                latest_version: { version: 1, prepared_at: "", blocking: 2, warnings: 0 },
              }),
              calendarReturn({
                period: "2026-10",
                period_start: "2026-10",
                status: "FILED",
                filing: { version: 1, arn: "A", filed_on: "2026-11-10", recorded_at: "" },
              }),
            ]),
          )
        : undefined,
    );
    mount(<ReturnsCalendar onSetUp={() => undefined} />);
    const rows = within(await screen.findByRole("list", { name: "To file" })).getAllByRole(
      "listitem",
    );
    expect(rows[0]).toHaveTextContent(
      "GSTR-1 · Nov 2026Due Dec 11, 2026 · 2 problems to resolveOverdue",
    );
    expect(rows[1]).toHaveTextContent("GSTR-3B · Nov 2026Due Dec 20, 2026Due soon");
    expect(within(rows[0]!).getByRole("link")).toHaveAttribute(
      "href",
      "/app/tools/tax/returns/reg-1/gstr1/2026-11",
    );
    expect(screen.getByText("Filed every month, until you say otherwise")).toBeVisible();
    // One GSTIN: nothing names it.
    expect(screen.queryByText(/27AAACM5586C1Z6/)).toBeNull();
    expect(screen.getByRole("button", { name: "Done · 1" })).toBeVisible();
  });

  it("keeps several GSTINs apart", async () => {
    world((call) =>
      call.name === "tax/calendar"
        ? data(calendar([calendarReturn()], ["29AAACM5586C1Z2"]))
        : undefined,
    );
    mount(<ReturnsCalendar onSetUp={() => undefined} />);
    const other = await screen.findByRole("region", { name: "Returns for 29AAACM5586C1Z2" });
    expect(within(other).getByText("29AAACM5586C1Z2 · Karnataka")).toBeVisible();
    expect(within(other).getByRole("link")).toHaveAttribute(
      "href",
      "/app/tools/tax/returns/reg-2/gstr1/2026-11",
    );
  });

  it("changes to quarterly only from the start of a quarter", async () => {
    const server = world((call) =>
      call.name === "tax/calendar"
        ? data(calendar([calendarReturn()]))
        : call.name === "tax.filing.preferences.save"
          ? done({ version: 1 })
          : undefined,
    );
    const user = userEvent.setup();
    mount(<ReturnsCalendar onSetUp={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Change how often you file" }));
    const dialog = within(await screen.findByRole("dialog", { name: "How often you file" }));
    await user.click(dialog.getByRole("radio", { name: /Every quarter/ }));
    await user.click(dialog.getByRole("button", { name: "Save" }));
    expect(dialog.getByText("Choose the first period.")).toBeVisible();
    await user.click(dialog.getByRole("combobox", { name: /Starting with/ }));
    const options = screen.getAllByRole("option").map((option) => option.textContent);
    expect(options.every((text) => /^(Jan|Apr|Jul|Oct) to/.test(text ?? ""))).toBe(true);
    await user.click(screen.getByRole("option", { name: "Jan to Mar 2027" }));
    await user.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands()[0]!.body!.payload).toEqual({
      registration_id: "reg-1",
      expected_version: 0,
      frequency: "QUARTERLY",
      effective_from: "2027-01",
    });
  });
});

describe("the next step", () => {
  const blocked = (code: string) => ({
    ready_to_export: false,
    not_ready: ["blocking_exceptions"],
    exceptions: [{ severity: "BLOCKING" as const, code, message: "x" }],
  });
  it("is one thing, chosen by where the return stands", () => {
    const stale = { ...prepared().conditions, stale: true };
    expect(nextStep(prepared({ conditions: stale }))).toBe("PREPARE");
    expect(nextStep(prepared({ ready_to_export: false, not_ready: ["sales_not_confirmed"] }))).toBe(
      "REVIEW",
    );
    expect(nextStep(prepared(blocked("no_gst_code")))).toBe("REVIEW");
    expect(nextStep(prepared(blocked("hsn_missing")))).toBeNull();
    expect(nextStep(prepared())).toBe("DOWNLOAD");
    expect(nextStep(prepared({ filing: FILING }))).toBe("PAY");
    expect(nextStep(prepared({ filing: FILING, conditions: stale }))).toBe("PAY");
    expect(nextStep(prepared({ filing: FILING, settlement: settlement() }))).toBeNull();
    expect(nextStep(prepared({ form: "GSTR1", filing: FILING }))).toBeNull();
  });
});

describe("a return", () => {
  it("is prepared from the books when nobody has", async () => {
    let ready = false;
    const server = returnWorld(
      () => (ready ? prepared() : { ...prepared(), version: null }),
      (call) => {
        if (call.name !== "tax.return.prepare") return undefined;
        ready = true;
        return done({ version: 1, unchanged: false });
      },
    );
    const user = userEvent.setup();
    mount(<ReturnPage returnRef={NOVEMBER} />);
    await user.click(await screen.findByRole("button", { name: "Prepare from the books" }));
    expect(await screen.findByRole("table", { name: "Tax to pay" })).toBeVisible();
    expect(server.commands("tax.return.prepare")[0]!.body!.payload).toEqual({
      ...NOVEMBER,
      expected_version: 0,
    });
  });

  it.each([
    [{ decision_id: "d-1", revision: null }, "Prepared automatically under your policy"],
    [null, "Prepared automatically, after a person approved it"],
  ])("says when no person prepared it", async (policy, words) => {
    const base = prepared();
    returnWorld(() => ({
      ...base,
      version: { ...base.version, preparer_kind: "AUTOMATION", automation_id: "a-1", policy },
    }));
    mount(<ReturnPage returnRef={NOVEMBER} />);
    expect(await screen.findByText(words)).toBeVisible();
    cleanup();
    returnWorld(() => base);
    mount(<ReturnPage returnRef={NOVEMBER} />);
    expect(await screen.findByText(/^Version 2, prepared/)).toBeVisible();
    expect(screen.queryByText(/automatically/)).toBeNull();
  });

  it("shows the server's figures and what stands in the way, with a way to each document", async () => {
    const server = returnWorld(
      () =>
        prepared({
          ready_to_export: false,
          not_ready: ["blocking_exceptions"],
          credit_claim_by: "2027-11-30",
          exceptions: [
            {
              severity: "WARNING",
              code: "credit_time_limit_near",
              message: "It can only be taken in a return furnished by 2027-11-30.",
            },
            {
              severity: "BLOCKING",
              code: "hsn_missing",
              header_id: "h-1",
              reference: "INV-1042",
              message: "Line 1 has no HSN or SAC code of at least four digits.",
            },
          ],
          exception_counts: { blocking: 1, warnings: 1 },
        }),
      (call) =>
        call.name === "commercial/get_header"
          ? data({ header_id: "h-1", kind: "BILL" })
          : call.name === "payables/get_bill_by_header"
            ? data({ bill_id: "bill-9" })
            : undefined,
    );
    const user = userEvent.setup();
    mount(<ReturnPage returnRef={NOVEMBER} />);
    const stops = await screen.findByRole("list", { name: "To resolve" });
    expect(stops).toHaveTextContent("INV-1042Line 1 has no HSN");
    expect(screen.getByRole("list", { name: "Worth knowing" })).toHaveTextContent("2027-11-30");
    expect(screen.getByText(/File by Nov 30, 2027 to keep all of the credit/)).toBeVisible();
    const cash = within(screen.getByRole("table", { name: "Tax to pay" })).getByRole("row", {
      name: /To pay in cash/,
    });
    expect(cash).toHaveTextContent("₹1,800.00₹87,888.6388");
    // Fixed in the document, so no one action is offered here.
    expect(screen.queryByRole("button", { name: "Download portal file" })).toBeNull();
    await user.click(within(stops).getByRole("button", { name: "Open INV-1042" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-9"));
    expect(server.commands()).toHaveLength(0);
  });

  it("downloads the portal file, and says every reason when there is none", async () => {
    const save = vi.spyOn(saving, "saveFile").mockImplementation(() => undefined);
    const answer = {
      not_ready: [] as string[],
      exceptions: [],
      file_refusals: [] as unknown[],
      files: [
        { filename: "GSTR3B.json", media_type: "application/json", sha256: "", content: "{}" },
      ],
    };
    let exported = false;
    const server = returnWorld(
      () => prepared(),
      (call) =>
        call.name === "tax/return-export"
          ? data(
              exported
                ? { ...answer, exported }
                : {
                    ...answer,
                    exported,
                    files: [],
                    not_ready: ["stale"],
                    file_refusals: [{ reference: "INV-7", reason: "A value is missing." }],
                  },
            )
          : undefined,
    );
    const user = userEvent.setup();
    mount(<ReturnPage returnRef={NOVEMBER} />);
    await user.click(await screen.findByRole("button", { name: "Download portal file" }));
    const dialog = within(
      await screen.findByRole("dialog", { name: "The file can’t be made yet" }),
    );
    expect(dialog.getByText("The books changed, so prepare it again")).toBeVisible();
    expect(dialog.getByText("INV-7: A value is missing.")).toBeVisible();
    expect(save).not.toHaveBeenCalled();
    await user.click(dialog.getAllByRole("button", { name: "Close" })[0]!);
    exported = true;
    await user.click(screen.getByRole("button", { name: "Download portal file" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("GSTR3B.json", expect.any(Blob)));
    expect(server.reads("tax/return-export")[0]!.url.searchParams.get("version")).toBe("2");
  });

  it("offers no step to someone who may only read", async () => {
    world(
      (call) =>
        call.name === "tax/return"
          ? data(prepared({ ready_to_export: false, not_ready: ["sales_not_confirmed"] }))
          : undefined,
      [],
    );
    mount(<ReturnPage returnRef={NOVEMBER} />);
    await screen.findByRole("table", { name: "Tax to pay" });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Review" })).toBeNull());
  });
});

describe("the review", () => {
  it("sends only what changed, and needs every condition before credit is claimed", async () => {
    const digest = "d".repeat(64);
    const server = returnWorld(
      () =>
        prepared({
          ready_to_export: false,
          not_ready: ["purchases_not_confirmed", "rounding_not_accepted"],
          exceptions: [
            {
              severity: "BLOCKING",
              code: "zero_rate_nature_unknown",
              header_id: "h-1",
              reference: "INV-1042",
              message: "Line 1 is at 0%.",
            },
          ],
          exception_counts: { blocking: 1, warnings: 0 },
          review: {
            version: 3,
            decisions: { ...prepared().review.decisions, purchases_complete: false },
          },
          rounding: {
            count: 1,
            difference: "0.0012",
            digest,
            accepted: false,
            rows: [
              { table: "3.1(a)", row: "", field: "cgst", exact: "88888.8888", rounded: "88888.89" },
            ],
          },
        }),
      (call) => (call.name === "tax.return.review" ? done({ version: 4 }) : undefined),
    );
    const user = userEvent.setup();
    mount(<ReturnPage returnRef={NOVEMBER} />);
    await user.click(await screen.findByRole("button", { name: "Review" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Review Nov 2026" }));
    expect(dialog.getByRole("button", { name: "Save review" })).toBeDisabled();
    expect(dialog.getByRole("checkbox", { name: /Every sale/ })).toBeChecked();
    await user.click(dialog.getByRole("checkbox", { name: /Every purchase/ }));
    await user.click(dialog.getByRole("combobox", { name: "INV-1042" }));
    await user.click(await screen.findByRole("option", { name: "Exempt" }));
    await user.click(dialog.getByRole("radio", { name: /Claim it on matched purchases/ }));
    await user.click(dialog.getByRole("checkbox", { name: /Accept rounding 1 amount/ }));
    await user.click(dialog.getByRole("button", { name: "Save review" }));
    expect(dialog.getByText("Confirm each one, or claim none.")).toBeVisible();
    expect(server.commands()).toHaveLength(0);
    const conditions = within(dialog.getByRole("group", { name: /You confirm/ }));
    for (const box of conditions.getAllByRole("checkbox")) await user.click(box);
    await user.click(dialog.getByRole("button", { name: "Save review" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const payload = server.commands("tax.return.review")[0]!.body!.payload as {
      changes: { itc_attestation: { conditions: Record<string, boolean> } };
    };
    expect(payload).toMatchObject({ registration_id: "reg-1", expected_version: 3 });
    expect(Object.keys(payload.changes).sort()).toEqual([
      "itc_attestation",
      "outward_treatments",
      "purchases_complete",
      "rounding_accepted",
    ]);
    expect(payload.changes).toMatchObject({
      purchases_complete: true,
      outward_treatments: { "h-1": "EXEMPT" },
      rounding_accepted: { GSTR3B: digest },
    });
    expect(Object.values(payload.changes.itc_attestation.conditions)).toEqual(Array(8).fill(true));
  });
});

describe("recording a filing", () => {
  it("says the app files nothing, and keeps the number, the date and the acknowledgment", async () => {
    const server = returnWorld(
      () => prepared(),
      (call) => (call.name === "tax.return.mark_filed" ? done({}) : undefined),
    );
    const user = userEvent.setup();
    mount(<ReturnPage returnRef={NOVEMBER} />);
    await user.click(await screen.findByRole("button", { name: "Record filing" }));
    const element = await screen.findByRole("dialog", { name: "Record filing" });
    const dialog = within(element);
    expect(element).toHaveTextContent("LedgerMind does not file with the GST portal.");
    expect(element).toHaveTextContent("Version 2 · a1b2c3d4e5f6");
    // Its GSTR-1 is not recorded here, so the person says it was filed.
    const elsewhere = await dialog.findByRole("checkbox", { name: /filed outside LedgerMind/ });
    await user.type(dialog.getByRole("textbox", { name: /ARN/ }), "aa271126");
    await user.click(dialog.getByRole("button", { name: "Record filing" }));
    expect(dialog.getByText("Enter the 15 letters and digits of the ARN.")).toBeVisible();
    expect(dialog.getByText("Attach the acknowledgment from the portal.")).toBeVisible();
    expect(dialog.getByText("Confirm that GSTR-1 was filed.")).toBeVisible();
    await user.type(dialog.getByRole("textbox", { name: /ARN/ }), "000001a");
    fireEvent.change(dialog.getByLabelText(/Filed on/), { target: { value: "2026-12-18" } });
    await user.click(elsewhere);
    attach();
    await dialog.findByRole("button", { name: "Remove ack.pdf" });
    await user.click(dialog.getByRole("button", { name: "Record filing" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands("tax.return.mark_filed")[0]!.body!.payload).toEqual({
      ...NOVEMBER,
      version: 2,
      payload_digest: "a1b2c3d4e5f6".padEnd(64, "0"),
      arn: "AA271126000001A",
      filed_on: "2026-12-18",
      evidence_ids: ["ev-7"],
      gstr1_filed_elsewhere: true,
    });
  });
});

describe("recording the payment", () => {
  it("compares paid with worked out exactly", () => {
    const due = heads("0.0000", "87888.6388");
    expect(comparePaid(due, due)).toBe("SAME");
    expect(comparePaid(heads("", "87889"), due)).toBe("ROUNDED");
    expect(comparePaid(heads("1", "87888.6388"), due)).toBe("DIFFERENT");
  });

  it("explains whole rupees, asks for a reason beyond them, and sends exact text", async () => {
    const server = returnWorld(
      () => prepared({ filing: FILING }),
      (call) => (call.name === "tax.return.settle" ? done({}) : undefined),
    );
    const user = userEvent.setup();
    mount(<ReturnPage returnRef={NOVEMBER} />);
    await user.click(await screen.findByRole("button", { name: "Record payment" }));
    const element = await screen.findByRole("dialog", { name: "Record payment for Nov 2026" });
    const dialog = within(element);
    expect(element).toHaveTextContent("LedgerMind pays nothing.");
    const why = () => dialog.queryByRole("textbox", { name: /Why it is not the amount/ });
    expect(why()).toBeNull();
    const cgst = dialog.getByRole("textbox", { name: "Cash paid, CGST" });
    expect(cgst).toHaveValue("87888.6388");
    await user.clear(cgst);
    await user.type(cgst, "87889");
    expect(why()).toHaveValue("The portal takes whole rupees.");
    await user.clear(cgst);
    await user.type(cgst, "90000");
    expect(why()).toHaveValue("");
    await user.click(dialog.getByRole("button", { name: "Record payment" }));
    expect(dialog.getByText("Say why the amounts differ.")).toBeVisible();
    expect(dialog.getByText("Choose the account it was paid from.")).toBeVisible();
    await user.clear(cgst);
    await user.type(cgst, "87889");
    fireEvent.change(dialog.getByLabelText(/Paid on/), { target: { value: "2026-12-18" } });
    await user.click(dialog.getByRole("combobox", { name: /Paid from/ }));
    await user.click(await screen.findByRole("option", { name: /Bank/ }));
    attach("challan.pdf");
    await dialog.findByRole("button", { name: "Remove challan.pdf" });
    await user.click(dialog.getByRole("button", { name: "Record payment" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands("tax.return.settle")[0]!.body!.payload).toEqual({
      registration_id: "reg-1",
      period_start: "2026-11",
      period_months: 1,
      payment_date: "2026-12-18",
      cash_account_id: "a-bank",
      evidence_ids: ["ev-7"],
      cash_paid: { igst: "1800", cgst: "87889", sgst: "87888.6388" },
      difference_reason: "The portal takes whole rupees.",
    });
  });

  it("can be undone, with a reason", async () => {
    const server = returnWorld(
      () => prepared({ filing: FILING, settlement: settlement() }),
      (call) => (call.name === "tax.return.settlement.reverse" ? done({}) : undefined),
    );
    const user = userEvent.setup();
    mount(<ReturnPage returnRef={NOVEMBER} />);
    expect(await screen.findByText("Paid on Dec 18, 2026")).toBeVisible();
    await user.click(await screen.findByRole("button", { name: "Undo payment record" }));
    const dialog = within(await screen.findByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Undo record" }));
    expect(dialog.getByText("Say why.")).toBeVisible();
    await user.type(dialog.getByRole("textbox", { name: /Reason/ }), "Wrong account");
    await user.click(dialog.getByRole("button", { name: "Undo record" }));
    await waitFor(() => expect(server.commands()).toHaveLength(1));
    expect(server.commands()[0]!.body!.payload).toMatchObject({
      settlement_id: "s-1",
      reversal_date: "2026-12-18",
      reason: "Wrong account",
    });
  });
});

describe("GSTR-2B", () => {
  const rows = [
    row(),
    row({
      outcome: "WAITING_FOR_SUPPLIER",
      header_id: "b-2",
      supplier: "Fig & Olive",
      statement: undefined,
      claim_by: "2027-11-30",
    }),
    row({
      outcome: "CREDIT_TIME_LIMIT_PASSED",
      header_id: "b-3",
      supplier: "Old Mill",
      claim_by: "2026-11-30",
    }),
    row({
      outcome: "IN_BOOKS_NOT_IN_2B",
      header_id: "b-4",
      supplier: "Asha Stationers",
      reference: undefined,
      statement: undefined,
    }),
  ];
  const statementWorld = (answer: () => unknown, more?: Parameters<typeof world>[0]) =>
    world(
      (call) =>
        more?.(call) ??
        (call.name === "tax/gstr2b"
          ? data(answer())
          : call.name === "tax/return"
            ? data(prepared())
            : undefined),
    );

  it("says who is waited for and until when, and what is lost", async () => {
    statementWorld(() => statement(rows));
    mount(<StatementPage registrationId="reg-1" month="2026-11" />);
    expect(await screen.findByRole("list", { name: "Waiting for the supplier" })).toHaveTextContent(
      "Claim by Nov 30, 2027",
    );
    expect(screen.getByRole("list", { name: "Last day has passed" })).toHaveTextContent(
      "Credit had to be claimed by Nov 30, 2026",
    );
    expect(screen.getByRole("button", { name: "Matched · 1" })).toBeVisible();
  });

  it("imports the portal's file as evidence, over the version on screen", async () => {
    let imported = false;
    const server = statementWorld(
      () => (imported ? statement(rows) : statement([], { statement: null })),
      (call) => {
        if (call.name !== "tax.gst.gstr2b.import") return undefined;
        imported = true;
        return done({ rows: 41, unchanged: false });
      },
    );
    vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue(MEDIA as never);
    mount(<StatementPage registrationId="reg-1" month="2026-11" />);
    expect(await screen.findByText(/Download the GSTR-2B JSON from the GST portal/)).toBeVisible();
    fireEvent.change(document.querySelector('input[type="file"]')!, {
      target: { files: [new File(["{}"], "2b.json", { type: "application/json" })] },
    });
    expect(await screen.findByRole("list", { name: "Waiting for the supplier" })).toBeVisible();
    expect(server.commands("evidence.register")[0]!.body!.payload).toMatchObject({
      document_type: "GSTR2B_STATEMENT",
    });
    expect(server.commands("tax.gst.gstr2b.import")[0]!.body!.payload).toEqual({
      registration_id: "reg-1",
      period: "2026-11",
      evidence_id: "ev-7",
      expected_version: 0,
    });
  });

  it("puts a refused file in words", async () => {
    statementWorld(
      () => statement([], { statement: null }),
      (call) =>
        call.name === "tax.gst.gstr2b.import"
          ? json({ error: { code: "FORBIDDEN", message: "gstr2b_other_gstin" } }, 403)
          : undefined,
    );
    vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue(MEDIA as never);
    mount(<StatementPage registrationId="reg-1" month="2026-11" />);
    await screen.findByText(/Download the GSTR-2B JSON/);
    fireEvent.change(document.querySelector('input[type="file"]')!, {
      target: { files: [new File(["{}"], "2b.json", { type: "application/json" })] },
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("That file is for another GSTIN.");
  });

  it("leaves a bill out and names a supplier's invoice through the period's review", async () => {
    const server = statementWorld(
      () => statement(rows),
      (call) => (call.name === "tax.return.review" ? done({ version: 4 }) : undefined),
    );
    const user = userEvent.setup();
    mount(<StatementPage registrationId="reg-1" month="2026-11" />);
    const waiting = await screen.findByRole("list", { name: "Waiting for the supplier" });
    await user.click(await within(waiting).findByRole("button", { name: "Leave BILL-104 out" }));
    await waitFor(() => expect(server.commands()).toHaveLength(1));
    await user.click(
      await screen.findByRole("button", { name: "Add the supplier’s number for BILL-104" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "Supplier’s invoice" }));
    await user.click(dialog.getByRole("button", { name: "Save" }));
    expect(dialog.getByText("Enter the number on the supplier’s document.")).toBeVisible();
    await user.type(dialog.getByRole("textbox", { name: /Invoice number/ }), "AS/9");
    fireEvent.change(dialog.getByLabelText(/Date/), { target: { value: "2026-11-09" } });
    await user.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(server.commands()).toHaveLength(2));
    expect(server.commands().map((c) => (c.body!.payload as { changes: unknown }).changes)).toEqual(
      [
        { itc_attestation: { excluded: { "b-2": true } } },
        { supplier_refs: { "b-4": { number: "AS/9", date: "2026-11-09" } } },
      ],
    );
  });

  it("changes nothing in a period that is filed", async () => {
    world((call) =>
      call.name === "tax/gstr2b"
        ? data(statement(rows))
        : call.name === "tax/return"
          ? data(prepared({ filing: FILING }))
          : undefined,
    );
    mount(<StatementPage registrationId="reg-1" month="2026-11" />);
    expect(await screen.findByText(/The return for this period is filed/)).toBeVisible();
    expect(screen.queryByRole("button", { name: /Leave .* out/ })).toBeNull();
  });
});
