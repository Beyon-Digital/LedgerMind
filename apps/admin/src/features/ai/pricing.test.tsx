import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { type FakeBackend, createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

import { pricingSummary } from "./presets";

const field = (dialog: HTMLElement, name: RegExp) =>
  within(dialog).getByRole("textbox", { name }) as HTMLInputElement;
const button = (dialog: HTMLElement, name: string | RegExp) =>
  within(dialog).getByRole("button", { name });

async function openEdit(label: string, backend: FakeBackend = createFakeBackend()) {
  renderApp({ backend, path: "/ai-providers" });
  const trigger = await screen.findByRole("button", { name: `Actions for ${label}` });
  await userEvent.click(trigger);
  const menu = document.getElementById(trigger.getAttribute("aria-controls") ?? "") as HTMLElement;
  await userEvent.click(await within(menu).findByRole("menuitem", { name: "Edit" }));
  return { backend, dialog: await screen.findByRole("dialog") };
}

async function retype(input: HTMLInputElement, text: string) {
  await userEvent.clear(input);
  if (text) await userEvent.type(input, text);
}

const sample = (dialog: HTMLElement) =>
  (within(dialog).getByText(/^Cost for 1,000 prompt/).parentElement as HTMLElement).textContent;

const patches = (backend: FakeBackend) => backend.calls.filter((c) => c.method === "PATCH");

describe("pricing summary", () => {
  it("is compact, and drops a multiplier of one", () => {
    expect(
      pricingSummary({
        input_credits_per_1k: "1.200000",
        output_credits_per_1k: "3.600000",
        credit_multiplier: "2.000000",
      }),
    ).toBe("in 1.2 · out 3.6 · ×2");
    expect(
      pricingSummary({
        input_credits_per_1k: "1.000000",
        output_credits_per_1k: "10.000000",
        credit_multiplier: "1.000000",
      }),
    ).toBe("in 1 · out 10");
    expect(
      pricingSummary({
        input_credits_per_1k: "0.500000",
        output_credits_per_1k: null,
        credit_multiplier: "1.5",
      }),
    ).toBe("in 0.5 · out none · ×1.5");
  });

  it("calls a provider without rates unpriced, whatever its multiplier", () => {
    expect(pricingSummary({})).toBe("Unpriced");
    expect(
      pricingSummary({
        input_credits_per_1k: null,
        output_credits_per_1k: null,
        credit_multiplier: "4",
      }),
    ).toBe("Unpriced");
  });
});

describe("AI providers: credits column", () => {
  it("shows each provider's rates and multiplier in one compact cell", async () => {
    renderApp({ path: "/ai-providers" });
    const table = await screen.findByRole("table", { name: "AI providers" });
    expect(
      within(table).getByRole("columnheader", { name: "Credits per 1k tokens" }),
    ).toBeVisible();
    expect(within(table).getByText("in 1.2 · out 3.6 · ×2")).toBeInTheDocument();
    expect(within(table).getByText("Unpriced")).toBeInTheDocument();
  });
});

describe("Edit provider: credits", () => {
  it("fills the stored rates and works out the cost of 1,000 + 1,000 tokens as you type", async () => {
    const { dialog } = await openEdit("Azure OpenAI production");
    expect(field(dialog, /^input credits per 1k tokens/i).value).toBe("1.2");
    expect(field(dialog, /^output credits per 1k tokens/i).value).toBe("3.6");
    expect(field(dialog, /^multiplier/i).value).toBe("2");
    // (1.2 + 3.6) x 2
    expect(sample(dialog)).toBe("Cost for 1,000 prompt + 1,000 completion tokens9.60 credits");

    await retype(field(dialog, /^multiplier/i), "1.5");
    expect(sample(dialog)).toContain("7.20 credits");
    await retype(field(dialog, /^output credits per 1k tokens/i), "");
    expect(sample(dialog)).toContain("1.80 credits");
    await retype(field(dialog, /^input credits per 1k tokens/i), "0.000125");
    // 0.0001875 rounds half up at the sixth decimal.
    expect(sample(dialog)).toContain("0.000188 credits");
    await retype(field(dialog, /^input credits per 1k tokens/i), "");
    expect(sample(dialog)).toContain("Unpriced");
  });

  it("shows no figure for an invalid entry", async () => {
    const { dialog } = await openEdit("Azure OpenAI production");
    await retype(field(dialog, /^multiplier/i), "0");
    expect(sample(dialog)).toContain("Unavailable");
  });

  it("refuses bad rates and multipliers before sending anything", async () => {
    const { dialog, backend } = await openEdit("Azure OpenAI production");
    await retype(field(dialog, /^input credits per 1k tokens/i), "-1");
    await retype(field(dialog, /^output credits per 1k tokens/i), "1.1234567");
    await retype(field(dialog, /^multiplier/i), "0");
    await userEvent.click(button(dialog, "Save changes"));
    await expectMessage(
      within(dialog),
      "Use digits and an optional decimal point, for example 1.25.",
    );
    await expectMessage(within(dialog), "Use at most 6 decimal places.");
    await expectMessage(within(dialog), "Multiplier must be greater than zero.");

    await retype(field(dialog, /^multiplier/i), "1001");
    await expectMessage(within(dialog), "Multiplier cannot be more than 1000.");
    await retype(field(dialog, /^multiplier/i), "");
    await expectMessage(within(dialog), "Enter a multiplier.");
    expect(patches(backend)).toHaveLength(0);
  });

  it("sends decimal strings, and null for an emptied rate", async () => {
    const { dialog, backend } = await openEdit("Azure OpenAI production");
    await retype(field(dialog, /^input credits per 1k tokens/i), "2.50");
    await retype(field(dialog, /^output credits per 1k tokens/i), "");
    await retype(field(dialog, /^multiplier/i), "1.5");
    await userEvent.click(button(dialog, "Save changes"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    const body = patches(backend)[0]?.body as Record<string, unknown>;
    expect(body).toMatchObject({
      input_credits_per_1k: "2.50",
      output_credits_per_1k: null,
      credit_multiplier: "1.5",
    });
    expect(typeof body.input_credits_per_1k).toBe("string");
    expect(typeof body.credit_multiplier).toBe("string");
    expect(backend.state.providers[0]?.input_credits_per_1k).toBe("2.500000");
    expect(backend.state.providers[0]?.output_credits_per_1k).toBeNull();
    expect(await screen.findByText("in 2.5 · out none · ×1.5")).toBeInTheDocument();
  });

  it("keeps an unchanged price exactly as stored", async () => {
    const { dialog, backend } = await openEdit("Azure OpenAI production");
    await userEvent.click(button(dialog, "Save changes"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(patches(backend)[0]?.body).toMatchObject({
      input_credits_per_1k: "1.2",
      output_credits_per_1k: "3.6",
      credit_multiplier: "2",
    });
    expect(backend.state.providers[0]).toMatchObject({
      input_credits_per_1k: "1.200000",
      output_credits_per_1k: "3.600000",
      credit_multiplier: "2.000000",
    });
  });

  it("shows the server's refusal inline when it rejects the multiplier", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      method === "PATCH"
        ? {
            status: 422,
            body: {
              error: { code: "INVALID", message: "credit_multiplier must be at most 1000." },
            },
          }
        : original(method, target, body, bearer);
    const { dialog } = await openEdit("Azure OpenAI production", backend);
    await userEvent.click(button(dialog, "Save changes"));
    await expectMessage(within(dialog), "credit_multiplier must be at most 1000.");
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});

describe("Add provider: credits", () => {
  async function openCustom(backend: FakeBackend = createFakeBackend()) {
    renderApp({ backend, path: "/ai-providers" });
    await userEvent.click(await screen.findByRole("button", { name: "Add provider" }));
    const dialog = await screen.findByRole("dialog");
    const row = await waitFor(() => {
      const found = dialog.querySelector<HTMLElement>('[data-preset="custom-openai-compatible"]');
      if (!found) throw new Error("preset not listed yet");
      return found;
    });
    await userEvent.click(row);
    await within(dialog).findByRole("heading", { name: "Connect" });
    await userEvent.type(field(dialog, /^endpoint/i), "https://llm.example.com/v1");
    return { backend, dialog };
  }

  async function finish(dialog: HTMLElement) {
    await userEvent.click(button(dialog, "Enter models manually"));
    await within(dialog).findByRole("heading", { name: "Choose models" });
    await userEvent.type(
      within(dialog).getByRole("textbox", { name: /add a model id manually/i }),
      "house-model{Enter}",
    );
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  }

  const created = (backend: FakeBackend) =>
    backend.calls.find((c) => c.method === "POST" && c.path === "/ai/providers")?.body as Record<
      string,
      unknown
    >;

  it("starts at a multiplier of one with no rates, which is unpriced", async () => {
    const { dialog, backend } = await openCustom();
    expect(field(dialog, /^input credits per 1k tokens/i).value).toBe("");
    expect(field(dialog, /^multiplier/i).value).toBe("1");
    expect(sample(dialog)).toContain("Unpriced");
    await finish(dialog);
    const body = created(backend);
    expect(body).toMatchObject({ credit_multiplier: "1" });
    expect(body).not.toHaveProperty("input_credits_per_1k");
    expect(body).not.toHaveProperty("output_credits_per_1k");
  });

  it("sends typed rates and the multiplier as decimal strings", async () => {
    const { dialog, backend } = await openCustom();
    await userEvent.type(field(dialog, /^input credits per 1k tokens/i), "0.5");
    await userEvent.type(field(dialog, /^output credits per 1k tokens/i), "1.5");
    await retype(field(dialog, /^multiplier/i), "1.25");
    expect(sample(dialog)).toContain("2.50 credits");
    await finish(dialog);
    const body = created(backend);
    expect(body).toMatchObject({
      input_credits_per_1k: "0.5",
      output_credits_per_1k: "1.5",
      credit_multiplier: "1.25",
    });
    expect(typeof body.credit_multiplier).toBe("string");
    expect(await screen.findByText("in 0.5 · out 1.5 · ×1.25")).toBeInTheDocument();
  });

  it("stops at the Connect step on an invalid rate", async () => {
    const { dialog, backend } = await openCustom();
    await userEvent.type(field(dialog, /^input credits per 1k tokens/i), "abc");
    await userEvent.click(button(dialog, "Enter models manually"));
    await expectMessage(
      within(dialog),
      "Use digits and an optional decimal point, for example 1.25.",
    );
    expect(within(dialog).queryByRole("heading", { name: "Choose models" })).toBeNull();
    expect(created(backend)).toBeUndefined();
  });
});
