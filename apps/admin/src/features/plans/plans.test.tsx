import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

async function openAddPrice(planName: string) {
  const table = await screen.findByRole("table", { name: `${planName} prices` });
  const section = table.closest("section") as HTMLElement;
  await userEvent.click(within(section).getByRole("button", { name: "Add price" }));
  return screen.findByRole("dialog");
}

describe("plans and prices", () => {
  it("lists plans with exact prices", async () => {
    renderApp({ path: "/plans" });
    expect(
      await screen.findByRole("heading", { name: "Plans and prices", level: 1 }),
    ).toBeInTheDocument();
    const table = await screen.findByRole("table", { name: "Scale prices" });
    // 99999.5000 is shown exactly, with the trailing zeros trimmed to 2 dp.
    expect(within(table).getByText("99,999.50")).toBeInTheDocument();
  });

  it("validates the price amount client-side and sends nothing until it is valid", async () => {
    const { backend } = renderApp({ path: "/plans" });
    const dialog = await openAddPrice("Starter");
    const amount = within(dialog).getByRole("textbox", { name: /amount/i });
    const submit = within(dialog).getByRole("button", { name: "Add price" });

    await userEvent.click(submit);
    await expectMessage(within(dialog), "Enter an amount.");

    for (const [value, message] of [
      ["12.34567", "Use at most 4 decimal places."],
      ["0", "Amount must be greater than zero."],
      ["1,000", "Use digits and an optional decimal point, for example 499.00."],
    ] as const) {
      await userEvent.clear(amount);
      await userEvent.type(amount, value);
      await expectMessage(within(dialog), message);
    }
    await userEvent.clear(amount);
    await userEvent.click(within(dialog).getByRole("textbox", { name: /currency/i }));
    await userEvent.clear(within(dialog).getByRole("textbox", { name: /currency/i }));
    await userEvent.type(within(dialog).getByRole("textbox", { name: /currency/i }), "ru");
    await expectMessage(within(dialog), /3-letter ISO currency code/);
    expect(
      backend.calls.some((call) => call.method === "POST" && call.path.includes("/prices")),
    ).toBe(false);
  });

  it("posts the amount as the exact string the admin typed, with currency upper-cased", async () => {
    const { backend } = renderApp({ path: "/plans" });
    const dialog = await openAddPrice("Starter");
    const currency = within(dialog).getByRole("textbox", { name: /currency/i });
    await userEvent.clear(currency);
    await userEvent.type(currency, "usd");
    await userEvent.type(within(dialog).getByRole("textbox", { name: /amount/i }), "12.3456");
    await userEvent.click(within(dialog).getByRole("button", { name: "Add price" }));

    await waitFor(() =>
      expect(backend.calls.some((call) => call.path.endsWith("/prices"))).toBe(true),
    );
    const call = backend.calls.find((c) => c.path.endsWith("/prices") && c.method === "POST");
    expect(call?.body).toEqual({ currency: "USD", interval: "MONTH", amount: "12.3456" });
    expect(typeof (call?.body as { amount: unknown }).amount).toBe("string");
    // The new price appears (4 dp kept because the tail is significant).
    expect(await screen.findByText("12.3456")).toBeInTheDocument();
  });

  it("sends the billing interval picked in the segmented control", async () => {
    const { backend } = renderApp({ path: "/plans" });
    const dialog = await openAddPrice("Starter");
    const interval = within(dialog).getByRole("radiogroup", { name: "Billing interval" });
    expect(within(interval).getByRole("radio", { name: "Month" })).toBeChecked();
    await userEvent.click(within(interval).getByRole("radio", { name: "Year" }));
    await userEvent.type(within(dialog).getByRole("textbox", { name: /amount/i }), "5990");
    await userEvent.click(within(dialog).getByRole("button", { name: "Add price" }));
    await waitFor(() =>
      expect(
        backend.calls.find((c) => c.method === "POST" && c.path.endsWith("/prices"))?.body,
      ).toEqual({ currency: "INR", interval: "YEAR", amount: "5990" }),
    );
  });

  it("surfaces a 409 when an active price already exists", async () => {
    renderApp({ path: "/plans" });
    const dialog = await openAddPrice("Starter");
    await userEvent.type(within(dialog).getByRole("textbox", { name: /amount/i }), "599");
    await userEvent.click(within(dialog).getByRole("button", { name: "Add price" }));
    await expectMessage(
      within(dialog),
      "An active price already exists for this currency and interval.",
    );
    // The failure also raises a toast that stays until it is dismissed.
    await expectMessage(screen, /^Could not add the price\. An active price already exists/);
  });

  it("creates a plan and rejects a bad code before calling the API", async () => {
    const { backend } = renderApp({ path: "/plans" });
    await userEvent.click(await screen.findByRole("button", { name: "New plan" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByRole("textbox", { name: /code/i }), "Bad Code");
    await userEvent.type(within(dialog).getByRole("textbox", { name: /^name/i }), "Pro");
    await userEvent.click(within(dialog).getByRole("button", { name: "Create plan" }));
    await expectMessage(within(dialog), /lower-case letters, digits/);
    expect(backend.calls.some((call) => call.method === "POST" && call.path === "/plans")).toBe(
      false,
    );

    const code = within(dialog).getByRole("textbox", { name: /code/i });
    await userEvent.clear(code);
    await userEvent.type(code, "pro-plan");
    await userEvent.click(within(dialog).getByRole("button", { name: "Create plan" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await screen.findByText("pro-plan")).toBeInTheDocument();
    await expectMessage(screen, "Plan created");
    expect(backend.calls.find((c) => c.method === "POST" && c.path === "/plans")?.body).toEqual({
      code: "pro-plan",
      name: "Pro",
      description: "",
    });
  });

  it("archives a price only after confirmation", async () => {
    const { backend } = renderApp({ path: "/plans" });
    const table = await screen.findByRole("table", { name: "Scale prices" });
    await userEvent.click(
      within(table).getAllByRole("button", { name: /Archive .* price/ })[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    // Immutability is stated where it matters: at the point of archiving.
    expect(within(dialog).getByText(/Prices cannot be edited or restored/)).toBeInTheDocument();
    expect(backend.calls.some((call) => call.path.startsWith("/prices"))).toBe(false);
    await userEvent.click(within(dialog).getByRole("button", { name: "Archive price" }));
    await waitFor(() =>
      expect(backend.calls.some((call) => call.path.endsWith("/archive"))).toBe(true),
    );
  });

  it("explains a refused plan archive using the server message", async () => {
    renderApp({ path: "/plans" });
    const table = await screen.findByRole("table", { name: "Starter prices" });
    const section = table.closest("section") as HTMLElement;
    await userEvent.click(within(section).getByRole("button", { name: "Archive plan" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Archive plan" }));
    await expectMessage(within(dialog), "Plan is used by a live subscription.");
  });
});
