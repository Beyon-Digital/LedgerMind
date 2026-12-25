import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PublicDocument } from "@finops/api-client";

import { PublicDocumentPage } from "./PublicDocumentPage";
import { qrPath } from "./QrCode";
import { TOKEN, UPI, invoice, page, statement } from "./fixtures";
import { documentHref, linkOf, stopHref } from "./link";
import { printed } from "./money";
import { pdfName } from "./pdf";

const BASE = "https://api.example";
const ROOT = `${BASE}/api/v2/public/documents/${TOKEN}`;

let answers: Record<string, () => Response>;
const fetcher = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
  const answer = answers[`${init?.method ?? "GET"} ${String(input)}`];
  if (!answer) throw new TypeError("Failed to fetch");
  return answer();
});

const ok = (data: unknown) => () => Response.json({ ok: true, data });
const status = (code: number) => () => Response.json({ ok: false }, { status: code });

function show(data: PublicDocument | null, path = documentHref(TOKEN)): void {
  if (data) answers[`GET ${ROOT}`] = ok(data);
  render(<PublicDocumentPage baseUrl={BASE} link={linkOf(path)} />);
}

beforeEach(() => {
  answers = {};
  fetcher.mockClear();
  vi.stubGlobal("fetch", fetcher);
  localStorage.clear();
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("a customer's invoice", () => {
  it("leads with the sender, what is due and by when, in the server's own figures", async () => {
    show(page());
    expect(await screen.findByRole("heading", { name: "Tax invoice INV-7" })).toBeVisible();
    expect(screen.getByText("Amount due").nextSibling).toHaveTextContent(/^₹1,17,705\.01$/);
    expect(screen.getByText("Due Dec 31, 2026")).toBeVisible();
    const lines = within(screen.getByRole("list", { name: "Lines" })).getAllByRole("listitem");
    expect(lines[0]).toHaveTextContent("1 × ₹99,750.00 · Tax 18% · HSN/SAC 998391");
    expect(lines[1]).toHaveTextContent("2.5 box × ₹20.00 · Discount ₹50.00");
    expect(screen.getByText("Rounding").nextSibling).toHaveTextContent("₹0.01");
    expect(document.title).toBe("Tax invoice INV-7 · Aster Studio");
    expect(document.title).not.toContain(TOKEN);
  });

  it("sends no sign-in, no workspace and no referrer, even beside an open session", async () => {
    localStorage.setItem("ledgermind.access_token", "someone-elses-session");
    show(page());
    await screen.findByRole("heading", { name: "Tax invoice INV-7" });
    expect(fetcher).toHaveBeenCalledTimes(1);
    expect(fetcher.mock.calls[0]).toEqual([
      ROOT,
      { method: "GET", credentials: "omit", cache: "no-store", referrerPolicy: "no-referrer" },
    ]);
  });

  it("says how to pay: a UPI code, its link, and bank details to copy", async () => {
    const user = userEvent.setup();
    const copied = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
    show(page());
    const pay = within(await screen.findByRole("region", { name: "How to pay" }));
    expect(pay.getByRole("img", { name: "UPI QR code" })).toBeVisible();
    expect(pay.getByText("Pay with UPI")).toHaveAttribute("href", UPI);
    expect(pay.getByText("001234567890")).toBeVisible();
    await user.click(pay.getByRole("button", { name: "Copy Account number" }));
    expect(copied).toHaveBeenCalledWith("001234567890");
    expect(await pay.findByText("Copied")).toBeVisible();
    await user.click(pay.getByRole("button", { name: "Copy IFSC" }));
    expect(copied).toHaveBeenLastCalledWith("EXMP0001234");
  });

  it("asks for nothing once it is paid", async () => {
    show(
      page({
        payment: {
          state: "SETTLED",
          amount_due: null,
          bank: null,
          upi_id: null,
          upi_payload: null,
        },
      }),
    );
    expect(await screen.findByText("Nothing left to pay")).toBeVisible();
    expect(screen.queryByText("How to pay")).toBeNull();
    expect(screen.queryByText("Amount due")).toBeNull();
  });

  it("states reverse charge, apart from the total", async () => {
    show(
      page({
        document: invoice({
          tax_payable_by_recipient: true,
          reverse_charge: [{ label: "IGST 18%", amount: "17,955.00" }],
        }),
      }),
    );
    expect(
      await screen.findByRole("heading", {
        name: "Tax is payable by the customer (reverse charge)",
      }),
    ).toBeVisible();
    expect(screen.getByText("IGST 18%").nextSibling).toHaveTextContent("₹17,955.00");
  });
});

describe("other documents", () => {
  it("shows how long a quote is valid and asks for no payment", async () => {
    show(
      page({
        document: invoice({ kind: "QUOTE", title: "Quotation", number: "Q-3" }),
        payment: null,
        reminders: null,
      }),
    );
    expect(await screen.findByRole("heading", { name: "Quotation Q-3" })).toBeVisible();
    expect(screen.getByText("Valid until Dec 31, 2026")).toBeVisible();
    expect(screen.queryByText("How to pay")).toBeNull();
    expect(screen.queryByText(/reminders/)).toBeNull();
  });

  it("names the invoice a credit note is for", async () => {
    show(
      page({
        document: invoice({
          kind: "CREDIT_NOTE",
          title: "Credit note",
          number: "CN-1",
          original: { number: "INV-7", issue_date: "2026-12-01" },
          reason: "Returned goods",
        }),
        payment: null,
        reminders: null,
      }),
    );
    expect(await screen.findByText("INV-7, Dec 1, 2026")).toBeVisible();
    expect(screen.getByText("Returned goods")).toBeVisible();
  });

  it("keeps a statement's currencies apart", async () => {
    show(page({ document: statement(), payment: null, reminders: null }));
    const rupees = within(await screen.findByRole("region", { name: "Statement in INR" }));
    expect(rupees.getByText("-₹17,705.01")).toBeVisible();
    expect(rupees.getByText("Closing balance").nextSibling).toHaveTextContent("₹1,00,000.00");
    const dollars = within(screen.getByRole("region", { name: "Statement in USD" }));
    expect(dollars.getByText("Closing balance").nextSibling).toHaveTextContent("$40.00");
    expect(screen.getByRole("button", { name: "Copy Account number" })).toBeVisible();
  });
});

describe("a link that does not open", () => {
  const words = () => screen.getByRole("main").textContent;

  it("looks the same whether it is unknown, expired, turned off or not a link", async () => {
    answers[`GET ${ROOT}`] = status(404);
    show(null);
    expect(await screen.findByRole("heading", { name: "This link isn’t available" })).toBeVisible();
    const refused = words();
    expect(screen.queryByRole("button")).toBeNull();
    for (const path of ["/d/", "/d/a/b/c", "/d/%E0%A4%A"]) {
      document.body.innerHTML = "";
      fetcher.mockClear();
      show(null, path);
      expect(words(), path).toBe(refused);
      expect(fetcher, path).not.toHaveBeenCalled();
    }
  });

  it("offers another try when the server is busy or cannot be reached", async () => {
    const user = userEvent.setup();
    answers[`GET ${ROOT}`] = status(429);
    show(null);
    expect(await screen.findByText("Wait a minute, then try again.")).toBeVisible();
    delete answers[`GET ${ROOT}`];
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "This didn’t load" })).toBeVisible();
    answers[`GET ${ROOT}`] = ok(page());
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Tax invoice INV-7" })).toBeVisible();
  });
});

describe("the PDF", () => {
  it("is saved under the document's name", async () => {
    const user = userEvent.setup();
    const names: string[] = [];
    URL.createObjectURL = vi.fn(() => "blob:pdf");
    URL.revokeObjectURL = vi.fn();
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });
    answers[`GET ${ROOT}/pdf`] = () => new Response("%PDF-");
    show(page());
    await user.click(await screen.findByRole("button", { name: "Download PDF" }));
    await waitFor(() => expect(names).toEqual(["Tax-invoice-INV-7.pdf"]));
    expect(fetcher.mock.calls[1]?.[1]).toMatchObject({
      credentials: "omit",
      referrerPolicy: "no-referrer",
    });
  });

  it("says when there is none, and leaves the page", async () => {
    const user = userEvent.setup();
    answers[`GET ${ROOT}/pdf`] = status(422);
    show(page());
    await user.click(await screen.findByRole("button", { name: "Download PDF" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "There is no PDF. This page has everything on it.",
    );
    expect(screen.getByRole("heading", { name: "Tax invoice INV-7" })).toBeVisible();
  });
});

describe("stopping reminders", () => {
  it("does nothing until the customer taps, then says they are off", async () => {
    const user = userEvent.setup();
    answers[`POST ${ROOT}/stop-reminders`] = ok({ reminders: "STOPPED" });
    show(page(), stopHref(TOKEN));
    expect(await screen.findByRole("heading", { name: "Stop payment reminders?" })).toBeVisible();
    expect(fetcher).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Stop reminders" }));
    expect(await screen.findByRole("heading", { name: "Payment reminders are off" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Stop reminders" })).toBeNull();
    expect(screen.getByText("See the document")).toHaveAttribute("href", `/d/${TOKEN}`);
  });

  it("keeps the button when it did not work", async () => {
    const user = userEvent.setup();
    show(page(), stopHref(TOKEN));
    await user.click(await screen.findByRole("button", { name: "Stop reminders" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("This didn’t load.");
    expect(screen.getByRole("button", { name: "Stop reminders" })).toBeEnabled();
  });

  it("is reached from the document, and says when they are already off", async () => {
    show(page());
    expect(await screen.findByText("Stop payment reminders")).toHaveAttribute(
      "href",
      `/d/${TOKEN}/stop`,
    );
    document.body.innerHTML = "";
    show(page({ reminders: "STOPPED" }), stopHref(TOKEN));
    expect(await screen.findByRole("heading", { name: "Payment reminders are off" })).toBeVisible();
  });
});

describe("the small pieces", () => {
  it("adds only a currency's sign to a printed amount", () => {
    expect(printed("1,17,705.01", "INR")).toBe("₹1,17,705.01");
    expect(printed("-5.00", "USD")).toBe("-$5.00");
    expect(printed("5.00", "AED")).toBe("AED\u00a05.00");
    expect(printed("5.00", "??")).toBe("??\u00a05.00");
  });

  it("reads the address, and nothing else as one", () => {
    expect(linkOf("/d/abc")).toEqual({ token: "abc", stop: false });
    expect(linkOf("/d/abc/stop")).toEqual({ token: "abc", stop: true });
    expect(linkOf("/d/abc/pdf")).toBeNull();
    expect(linkOf("/app/d/abc")).toBeNull();
  });

  it("names a file a phone can save", () => {
    expect(pdfName("Tax invoice INV/7")).toBe("Tax-invoice-INV-7.pdf");
    expect(pdfName("चालान 7")).toMatch(/\.pdf$/);
    expect(pdfName("//")).toBe("document.pdf");
  });

  it("draws a square code with its quiet margin", () => {
    const { size, path } = qrPath(UPI);
    // A QR code is 17 + 4 x version cells wide, and has a margin of 4.
    expect((size - 8 - 17) % 4).toBe(0);
    expect(path.startsWith("M4 4h1v1h-1z")).toBe(true);
  });
});
