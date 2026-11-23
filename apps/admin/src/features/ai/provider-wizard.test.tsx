import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { MODEL_ROW_LIMIT } from "@/features/ai/ModelPicker";
import { type FakeBackend, createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";
import { setViewportWidth } from "@/test/viewport";

const API = "/api/v2/admin";

async function openAdd(backend: FakeBackend = createFakeBackend()) {
  const view = renderApp({ backend, path: "/ai-providers" });
  await userEvent.click(await screen.findByRole("button", { name: "Add provider" }));
  const dialog = await screen.findByRole("dialog");
  return { view, backend, dialog };
}

async function pickPreset(dialog: HTMLElement, id: string) {
  const row = await waitFor(() => {
    const found = dialog.querySelector<HTMLElement>(`[data-preset="${id}"]`);
    if (!found) throw new Error(`preset ${id} not listed yet`);
    return found;
  });
  await userEvent.click(row);
  await within(dialog).findByRole("heading", { name: "Connect" });
}

const field = (dialog: HTMLElement, name: RegExp) =>
  within(dialog).getByRole("textbox", { name }) as HTMLInputElement;
const keyInput = (dialog: HTMLElement) =>
  dialog.querySelector('input[type="password"]') as HTMLInputElement | null;
const button = (dialog: HTMLElement, name: string | RegExp) =>
  within(dialog).getByRole("button", { name });

async function fetchModels(dialog: HTMLElement) {
  await userEvent.click(button(dialog, "Fetch models"));
  await within(dialog).findByRole("heading", { name: "Choose models" });
}

function discoverCalls(backend: FakeBackend) {
  return backend.calls.filter((c) => c.path === "/ai/models/discover");
}

function createCalls(backend: FakeBackend) {
  return backend.calls.filter((c) => c.method === "POST" && c.path === "/ai/providers");
}

describe("Add provider: choose a provider", () => {
  it("lists presets as plain monogram tiles with badges, no brand marks", async () => {
    const { dialog } = await openAdd();
    await within(dialog).findByRole("list", { name: "Providers" });
    const openai = dialog.querySelector('[data-preset="openai"]') as HTMLElement;
    expect(within(openai).getByText("Responses API")).toBeInTheDocument();
    expect(openai.querySelector(".monogram")?.textContent).toBe("OA");
    expect(openai.querySelector("img")).toBeNull();
    const ollama = dialog.querySelector('[data-preset="ollama"]') as HTMLElement;
    expect(within(ollama).getByText("No key needed")).toBeInTheDocument();
    expect(within(ollama).getByText("Local")).toBeInTheDocument();
    expect(dialog.querySelector('[data-preset="mock"]')).not.toBeNull();
    expect(dialog.querySelector('[data-preset="custom-openai-compatible"]')).not.toBeNull();
    const progress = within(dialog).getByRole("list", { name: "Progress" });
    expect(progress.querySelector('[aria-current="step"]')?.textContent).toBe("1. Provider");
  });

  it("filters by search and shows an empty state with a way back", async () => {
    const { dialog } = await openAdd();
    await within(dialog).findByRole("list", { name: "Providers" });
    const search = within(dialog).getByRole("searchbox", { name: "Search providers" });
    await userEvent.type(search, "router");
    expect(dialog.querySelectorAll("[data-preset]")).toHaveLength(1);
    expect(dialog.querySelector('[data-preset="openrouter"]')).not.toBeNull();
    await userEvent.clear(search);
    await userEvent.type(search, "zzzz");
    expect(await within(dialog).findByText('No provider matches "zzzz".')).toBeInTheDocument();
    await userEvent.click(button(dialog, "Clear search"));
    expect(dialog.querySelectorAll("[data-preset]").length).toBeGreaterThan(10);
  });

  it("selecting a preset prefills the form, with a code made unique against existing ones", async () => {
    const backend = createFakeBackend();
    backend.handle(
      "POST",
      `${API}/ai/providers`,
      { code: "openrouter", kind: "openai", label: "Taken", model_ids: ["x"] },
      "t",
    );
    const { dialog } = await openAdd(backend);
    await pickPreset(dialog, "openrouter");
    expect(field(dialog, /^label/i).value).toBe("OpenRouter");
    expect(field(dialog, /^endpoint/i).value).toBe("https://openrouter.ai/api/v1");
    expect(field(dialog, /^code/i).value).toBe("openrouter-2");
    expect(
      within(dialog).getByRole("list", { name: "Progress" }).querySelector('[aria-current="step"]')
        ?.textContent,
    ).toBe("2. Connect");
    // The step heading takes focus so a screen reader announces the change.
    expect(within(dialog).getByRole("heading", { name: "Connect" })).toHaveFocus();
  });

  it("is one Tab stop and navigable with the arrow keys, Home and End", async () => {
    const { dialog } = await openAdd();
    const list = await within(dialog).findByRole("list", { name: "Providers" });
    const rows = () => Array.from(list.querySelectorAll<HTMLElement>("[data-preset]"));
    expect(rows().filter((row) => row.tabIndex === 0)).toHaveLength(1);

    const search = within(dialog).getByRole("searchbox", { name: "Search providers" });
    search.focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(rows()[0]).toHaveFocus();
    await userEvent.keyboard("{ArrowDown}{ArrowDown}");
    expect(rows()[2]).toHaveFocus();
    expect(rows().filter((row) => row.tabIndex === 0)).toEqual([rows()[2]]);
    await userEvent.keyboard("{ArrowUp}");
    expect(rows()[1]).toHaveFocus();
    await userEvent.keyboard("{End}");
    expect(rows().at(-1)).toHaveFocus();
    await userEvent.keyboard("{Home}");
    expect(rows()[0]).toHaveFocus();
    await userEvent.keyboard("{ArrowUp}");
    expect(search).toHaveFocus();

    // Enter picks the focused row and moves on.
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(await within(dialog).findByRole("heading", { name: "Connect" })).toBeInTheDocument();
    expect(field(dialog, /^label/i).value).toBe("OpenAI");
  });

  it("offers a retry when the preset list cannot load", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    let failing = true;
    backend.handle = (method, target, body, bearer) =>
      target.includes("/ai/presets") && failing
        ? {
            status: 500,
            body: { error: { code: "INTERNAL", message: "Presets are unavailable." } },
          }
        : original(method, target, body, bearer);
    const { dialog } = await openAdd(backend);
    await expectMessage(within(dialog), "Presets are unavailable.");
    failing = false;
    await userEvent.click(button(dialog, "Try again"));
    expect(await within(dialog).findByRole("list", { name: "Providers" })).toBeInTheDocument();
  });
});

describe("Add provider: connect", () => {
  it("enforces the Azure requirements, with Required markers, and sends nothing", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "azure-openai");
    for (const name of [/^endpoint/i, /^deployment/i, /^label/i, /^code/i]) {
      const input = field(dialog, name);
      expect(input).toHaveAttribute("aria-required", "true");
      expect(dialog.querySelector(`label[for="${input.id}"]`)?.textContent).toMatch(/required/i);
    }
    await userEvent.clear(field(dialog, /^label/i));
    // Azure lists base models, not deployments, so there is nothing to fetch.
    expect(within(dialog).queryByRole("button", { name: "Fetch models" })).toBeNull();
    await userEvent.click(button(dialog, "Next"));
    await expectMessage(within(dialog), "Enter the endpoint URL.");
    await expectMessage(within(dialog), "Enter the deployment name.");
    await expectMessage(within(dialog), "Enter a label.");
    await expectMessage(within(dialog), "Enter the API key.");
    expect(within(dialog).getByRole("heading", { name: "Connect" })).toBeInTheDocument();
    expect(discoverCalls(backend)).toHaveLength(0);
    expect(createCalls(backend)).toHaveLength(0);
    expect(document.body.textContent).not.toMatch(/unreachable/i);

    await userEvent.type(field(dialog, /^deployment/i), "gpt 4o");
    await userEvent.click(button(dialog, "Next"));
    await expectMessage(within(dialog), "The deployment name cannot contain spaces.");
  });

  it("creates an Azure provider from the whole flow with its chosen models and API style", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "azure-openai");
    await userEvent.type(field(dialog, /^endpoint/i), "https://eu.openai.azure.com/openai/v1");
    await userEvent.type(field(dialog, /^deployment/i), "gpt-4o");
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-created-1234");
    await userEvent.click(
      within(within(dialog).getByRole("radiogroup", { name: "API style" })).getByRole("radio", {
        name: "Responses",
      }),
    );
    await userEvent.click(button(dialog, "Next"));
    await within(dialog).findByRole("heading", { name: "Choose models" });
    expect(discoverCalls(backend)).toHaveLength(0);
    expect(within(dialog).getByText("Azure OpenAI has no model list to fetch")).toBeInTheDocument();
    await userEvent.type(
      within(dialog).getByRole("textbox", { name: /add a model id manually/i }),
      "gpt-4o{Enter}",
    );
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(createCalls(backend)[0]?.body).toMatchObject({
      code: "azure-openai",
      kind: "azure_openai",
      label: "Azure OpenAI",
      endpoint: "https://eu.openai.azure.com/openai/v1",
      deployment: "gpt-4o",
      model_ids: ["gpt-4o"],
      wire_api: "responses",
      preset: "azure-openai",
      api_key: "sk-created-1234",
    });
    expect(await screen.findByText("Stored, ends in 1234")).toBeInTheDocument();
    expect(document.body.textContent).not.toContain("sk-created-1234");
  });

  it("shows the API style control only when the preset allows both, and sends the choice", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "openai");
    const style = within(dialog).getByRole("radiogroup", { name: "API style" });
    // The preset's own default is preselected.
    expect(within(style).getByRole("radio", { name: "Chat Completions" })).toBeChecked();
    expect(
      within(dialog).getByText(/Responses \(recommended\) is OpenAI's newer API/),
    ).toBeInTheDocument();
    await userEvent.click(within(style).getByRole("radio", { name: "Responses" }));
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-style");
    await fetchModels(dialog);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "gpt-4o" }));
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(createCalls(backend)[0]?.body).toMatchObject({
      wire_api: "responses",
      preset: "openai",
      model_ids: ["gpt-4o"],
    });
  });

  it("hides the API style control for a preset with one choice and sends its fixed value", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "deepseek");
    expect(within(dialog).queryByRole("radiogroup", { name: "API style" })).toBeNull();
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-ant");
    await fetchModels(dialog);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "gpt-4o" }));
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(createCalls(backend)[0]?.body).toMatchObject({
      wire_api: "chat_completions",
      preset: "deepseek",
    });
  });

  it("offers the native Anthropic Messages API for the Anthropic preset and sends the choice", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "anthropic");
    const style = within(dialog).getByRole("radiogroup", { name: "API style" });
    await userEvent.click(within(style).getByRole("radio", { name: "Anthropic Messages" }));
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-ant");
    await fetchModels(dialog);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "gpt-4o" }));
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(createCalls(backend)[0]?.body).toMatchObject({
      wire_api: "anthropic_messages",
      preset: "anthropic",
    });
  });

  it("sends token limits and only the capability flags that differ from their defaults", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "openai");
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-limits");
    await userEvent.type(field(dialog, /^max output tokens/i), "16000");
    await userEvent.type(field(dialog, /^context window/i), "200000");
    await userEvent.click(within(dialog).getByRole("checkbox", { name: /image input/i }));
    await userEvent.click(within(dialog).getByRole("checkbox", { name: /streaming/i }));
    await fetchModels(dialog);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "gpt-4o" }));
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const body = createCalls(backend)[0]?.body as Record<string, unknown>;
    expect(body).toMatchObject({
      max_output_tokens: 16000,
      context_window: 200000,
      capabilities: { vision: true, streaming: false },
    });
    // Tools stayed at its default, so it is not sent.
    expect(body.capabilities).not.toHaveProperty("tools");
  });

  it("refuses an output limit above the context window before sending anything", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "openai");
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-limits");
    await userEvent.type(field(dialog, /^max output tokens/i), "9000");
    await userEvent.type(field(dialog, /^context window/i), "4096");
    await userEvent.click(button(dialog, "Fetch models"));
    expect(
      await within(dialog).findByText("The output limit cannot be larger than the context window."),
    ).toBeInTheDocument();
    expect(createCalls(backend)).toHaveLength(0);
  });


  it("needs no key field for a local preset and discovers without one", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "ollama");
    expect(keyInput(dialog)).toBeNull();
    expect(within(dialog).getByText("This provider needs no API key.")).toBeInTheDocument();
    expect(field(dialog, /^endpoint/i).value).toBe("http://host.docker.internal:11434/v1");
    await fetchModels(dialog);
    expect(
      await within(dialog).findByRole("checkbox", { name: "mistral-nemo" }),
    ).toBeInTheDocument();
    expect(discoverCalls(backend)[0]?.body).toEqual({
      kind: "openai",
      endpoint: "http://host.docker.internal:11434/v1",
    });
  });

  it("requires an endpoint for the custom preset and accepts an http localhost one", async () => {
    const { dialog } = await openAdd();
    await pickPreset(dialog, "custom-openai-compatible");
    await userEvent.click(button(dialog, "Fetch models"));
    await expectMessage(within(dialog), "Enter the endpoint URL.");
    await userEvent.type(field(dialog, /^endpoint/i), "http://example.com/v1");
    await userEvent.click(button(dialog, "Fetch models"));
    await expectMessage(within(dialog), /must use https/);
  });

  it("keeps the form when going Back from the models step", async () => {
    const { dialog } = await openAdd();
    await pickPreset(dialog, "openrouter");
    await userEvent.clear(field(dialog, /^label/i));
    await userEvent.type(field(dialog, /^label/i), "Router EU");
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-keep");
    await fetchModels(dialog);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "openai/gpt-5" }));
    await userEvent.click(button(dialog, "Back"));
    await within(dialog).findByRole("heading", { name: "Connect" });
    expect(field(dialog, /^label/i).value).toBe("Router EU");
    expect(keyInput(dialog)?.value).toBe("sk-keep");
    // Nothing changed, so the next step reuses the fetched list instead of asking again.
    await userEvent.click(button(dialog, "Next"));
    expect(await within(dialog).findByRole("checkbox", { name: "openai/gpt-5" })).toBeChecked();
  });

  it("drops the key and selection when a different provider is chosen", async () => {
    const { dialog } = await openAdd();
    await pickPreset(dialog, "openai");
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-openai-only");
    await userEvent.click(button(dialog, "Back"));
    await userEvent.click(dialog.querySelector('[data-preset="groq"]') as HTMLElement);
    await within(dialog).findByRole("heading", { name: "Connect" });
    expect(keyInput(dialog)?.value).toBe("");
  });
});

describe("Add provider: choose models", () => {
  async function toModels(preset = "openai", key = "sk-good") {
    const opened = await openAdd();
    await pickPreset(opened.dialog, preset);
    await userEvent.type(keyInput(opened.dialog) as HTMLInputElement, key);
    await fetchModels(opened.dialog);
    return opened;
  }

  it("fetches into a searchable checklist and sends the chosen ids as model_ids", async () => {
    const { dialog, backend } = await toModels();
    expect(await within(dialog).findByText(/9 models from api\.openai\.com/)).toBeInTheDocument();
    expect(discoverCalls(backend)[0]?.body).toEqual({
      kind: "openai",
      endpoint: "https://api.openai.com/v1",
      api_key: "sk-good",
    });
    const search = within(dialog).getByRole("searchbox", { name: "Search models" });
    await userEvent.type(search, "mini");
    expect(within(dialog).queryByRole("checkbox", { name: "o3" })).toBeNull();
    await userEvent.click(button(dialog, "Select all shown"));
    // gpt-4.1-mini, gpt-4o-mini, gpt-5-mini and o4-mini
    expect(within(dialog).getByText("4 selected")).toBeInTheDocument();
    const chips = within(dialog).getByRole("list", { name: "Selected models" });
    expect(within(chips).getAllByRole("listitem")).toHaveLength(4);

    await userEvent.click(within(dialog).getByRole("checkbox", { name: "gpt-5-mini" }));
    expect(within(dialog).getByText("3 selected")).toBeInTheDocument();
    await userEvent.click(button(dialog, "Clear"));
    expect(within(dialog).getByText("0 selected")).toBeInTheDocument();

    await userEvent.clear(search);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "o3" }));
    await userEvent.click(within(dialog).getByRole("checkbox", { name: "gpt-4o" }));
    // A chip can be removed on its own.
    await userEvent.click(within(dialog).getByRole("button", { name: /remove.*o3/i }));
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect((createCalls(backend)[0]?.body as { model_ids: string[] }).model_ids).toEqual([
      "gpt-4o",
    ]);
  });

  it("requires at least one model for an OpenAI-compatible provider", async () => {
    const { dialog, backend } = await toModels();
    await userEvent.click(button(dialog, "Add provider"));
    expect(
      await within(dialog).findByText("Add at least one model ID, for example gpt-4o-mini."),
    ).toBeInTheDocument();
    expect(createCalls(backend)).toHaveLength(0);
  });

  it("shows the reason inline with a retry, then falls back to manual entry without losing input", async () => {
    const { dialog, backend } = await toModels("openai", "sk-bad");
    await expectMessage(within(dialog), "The provider rejected the API key (401 Unauthorized).");
    expect(within(dialog).getByText("Could not fetch models")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/unreachable/i);
    // Failure is inline, not a persistent toast.
    expect(document.body.textContent).not.toContain("Could not save the change");

    await userEvent.click(button(dialog, "Try again"));
    await waitFor(() => expect(discoverCalls(backend)).toHaveLength(2));
    await expectMessage(within(dialog), "The provider rejected the API key (401 Unauthorized).");

    // Manual entry still works and saving is not blocked.
    await userEvent.type(
      within(dialog).getByRole("textbox", { name: /add a model id manually/i }),
      "gpt-5, gpt-5-mini{Enter}",
    );
    expect(within(dialog).getByText("Selected models (2)")).toBeInTheDocument();
    expect(createCalls(backend)).toHaveLength(0);

    // Back keeps everything that was typed.
    await userEvent.click(button(dialog, "Back"));
    await within(dialog).findByRole("heading", { name: "Connect" });
    expect(field(dialog, /^label/i).value).toBe("OpenAI");
    expect(keyInput(dialog)?.value).toBe("sk-bad");
    await userEvent.clear(keyInput(dialog) as HTMLInputElement);
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-fixed");
    await userEvent.click(button(dialog, "Fetch models"));
    expect(await within(dialog).findByRole("checkbox", { name: "gpt-5" })).toBeChecked();
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect((createCalls(backend)[0]?.body as { model_ids: string[] }).model_ids).toEqual([
      "gpt-5",
      "gpt-5-mini",
    ]);
  });

  it("explains a timeout with the server's own reason", async () => {
    const { dialog } = await toModels("openai", "sk-timeout");
    await expectMessage(within(dialog), "The provider did not answer within 10 seconds.");
  });

  it("can skip discovery and add models by hand", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "groq");
    await userEvent.type(keyInput(dialog) as HTMLInputElement, "sk-groq");
    await userEvent.click(button(dialog, "Enter models manually"));
    await within(dialog).findByRole("heading", { name: "Choose models" });
    expect(discoverCalls(backend)).toHaveLength(0);
    expect(within(dialog).getByText("No models fetched yet.")).toBeInTheDocument();
    await userEvent.type(
      within(dialog).getByRole("textbox", { name: /add a model id manually/i }),
      "llama-3.3-70b-versatile",
    );
    await userEvent.click(button(dialog, "Add"));
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect((createCalls(backend)[0]?.body as { model_ids: string[] }).model_ids).toEqual([
      "llama-3.3-70b-versatile",
    ]);
  });

  it("shows a calm notice when the provider has no model list, and still saves", async () => {
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "mock");
    expect(keyInput(dialog)).toBeNull();
    expect(within(dialog).queryByRole("radiogroup", { name: "API style" })).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Fetch models" })).toBeNull();
    await userEvent.click(button(dialog, "Next"));
    await within(dialog).findByRole("heading", { name: "Choose models" });
    expect(within(dialog).getByText("Mock has no model list to fetch")).toBeInTheDocument();
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const body = createCalls(backend)[0]?.body as Record<string, unknown>;
    expect(body).toMatchObject({ kind: "mock", model_ids: [], preset: "mock" });
    expect(body).not.toHaveProperty("wire_api");
    expect(discoverCalls(backend)).toHaveLength(0);
  });

  it("caps the rendered rows for a 1000-model list and says so", async () => {
    const { dialog } = await toModels("openai", "sk-many");
    const group = await within(dialog).findByRole("group", { name: "Discovered models" });
    expect(within(group).getAllByRole("checkbox")).toHaveLength(MODEL_ROW_LIMIT);
    expect(within(dialog).getByText(/1000 models from/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Showing the first 100 of 1000 matches/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Only the first 1000 models are listed/)).toBeInTheDocument();

    await userEvent.click(button(dialog, "Select all shown"));
    expect(within(dialog).getByText("100 selected")).toBeInTheDocument();
    // 100 chips would flood a phone; the rest collapse into a count.
    expect(within(dialog).getByText("and 70 more")).toBeInTheDocument();

    await userEvent.type(within(dialog).getByRole("searchbox", { name: "Search models" }), "0999");
    await waitFor(() => expect(within(group).getAllByRole("checkbox")).toHaveLength(1));
    await userEvent.clear(within(dialog).getByRole("searchbox", { name: "Search models" }));
    await userEvent.type(within(dialog).getByRole("searchbox", { name: "Search models" }), "nope");
    expect(await within(dialog).findByText('No model matches "nope".')).toBeInTheDocument();
  });
});

describe("Add provider: secrets", () => {
  it("never renders the key, never puts it in a URL, and leaves nothing behind after close", async () => {
    const secret = "sk-typed-secret-4242";
    const { dialog, backend, view } = await openAdd();
    await pickPreset(dialog, "openai");
    const input = keyInput(dialog) as HTMLInputElement;
    expect(input.type).toBe("password");
    expect(input).toHaveAttribute("autocomplete", "new-password");
    await userEvent.type(input, secret);
    await fetchModels(dialog);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "gpt-4o" }));
    expect(document.body.textContent).not.toContain(secret);
    expect(
      Array.from(document.querySelectorAll("input"))
        .filter((el) => el.type !== "password")
        .map((el) => el.value)
        .join("|"),
    ).not.toContain(secret);

    await userEvent.click(button(dialog, "Cancel"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(document.body.innerHTML).not.toContain(secret);
    expect(
      Array.from(document.querySelectorAll("input"))
        .map((el) => el.value)
        .join("|"),
    ).not.toContain(secret);
    // Only request bodies carry it, never a path or query string.
    for (const call of backend.calls) {
      expect(call.path).not.toContain(secret);
      expect(JSON.stringify(call.query)).not.toContain(secret);
    }
    for (const [url] of view.fetchSpy.mock.calls) expect(String(url)).not.toContain(secret);
    expect(window.location.href).not.toContain(secret);
    expect(JSON.stringify(backend.state.audit)).not.toContain(secret);
    // Reopening starts blank.
    await userEvent.click(
      screen.getAllByRole("button", { name: "Add provider" })[0] as HTMLElement,
    );
    const again = await screen.findByRole("dialog");
    await pickPreset(again, "openai");
    expect(keyInput(again)?.value).toBe("");
  });
});

describe("Edit provider", () => {
  async function openEdit(label: string, backend = createFakeBackend()) {
    renderApp({ backend, path: "/ai-providers" });
    const trigger = await screen.findByRole("button", { name: `Actions for ${label}` });
    await userEvent.click(trigger);
    const menu = document.getElementById(
      trigger.getAttribute("aria-controls") ?? "",
    ) as HTMLElement;
    await userEvent.click(await within(menu).findByRole("menuitem", { name: "Edit" }));
    return { backend, dialog: await screen.findByRole("dialog") };
  }

  function seedRouter() {
    const backend = createFakeBackend();
    // One saved model is still listed by the provider, one is not.
    const created = backend.handle(
      "POST",
      `${API}/ai/providers`,
      {
        code: "router",
        kind: "openai",
        label: "Router prod",
        endpoint: "https://openrouter.ai/api/v1",
        model_ids: ["openai/gpt-5", "legacy/retired-model"],
        wire_api: "chat_completions",
        preset: "openrouter",
        api_key: "sk-router-stored-5555",
      },
      "t",
    );
    return { backend, id: (created.body as { id: string }).id };
  }

  it("refreshes models with the stored key, never asking for it again", async () => {
    const { backend, id } = seedRouter();
    const { dialog } = await openEdit("Router prod", backend);
    expect(keyInput(dialog)).toBeNull();
    expect(within(dialog).getByRole("list", { name: "Selected models" })).toBeInTheDocument();
    await userEvent.click(button(dialog, "Refresh models"));
    expect(await within(dialog).findByRole("checkbox", { name: "openai/gpt-5" })).toBeChecked();
    expect(within(dialog).getByRole("checkbox", { name: "openai/gpt-5-mini" })).not.toBeChecked();
    expect(within(dialog).getByText("Not in provider list: 1 model")).toBeInTheDocument();
    expect(
      within(dialog).getByText(/^legacy\/retired-model\. They may have been retired/),
    ).toBeInTheDocument();

    const call = discoverCalls(backend)[0]?.body as Record<string, unknown>;
    expect(call).toMatchObject({
      kind: "openai",
      endpoint: "https://openrouter.ai/api/v1",
      provider_id: id,
    });
    expect(call).not.toHaveProperty("api_key");

    // The selection survives the refresh and is what gets saved.
    await userEvent.click(within(dialog).getByRole("checkbox", { name: "openai/gpt-5-mini" }));
    await userEvent.click(button(dialog, "Save changes"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const patch = backend.calls.find((c) => c.method === "PATCH");
    expect((patch?.body as { model_ids: string[] }).model_ids).toEqual([
      "openai/gpt-5",
      "legacy/retired-model",
      "openai/gpt-5-mini",
    ]);
    expect(patch?.body).not.toHaveProperty("api_key");
    expect(patch?.body).toMatchObject({ wire_api: "chat_completions" });
  });

  it("offers no model refresh for an Azure provider, whose list would show base models", async () => {
    const { dialog } = await openEdit("Azure OpenAI production");
    expect(within(dialog).queryByRole("button", { name: "Refresh models" })).toBeNull();
    expect(within(dialog).getByText("Azure OpenAI has no model list to fetch")).toBeInTheDocument();
    expect(within(dialog).getByText("gpt-4o-mini")).toBeInTheDocument();
  });

  it("clears a stored limit with null when the field is emptied on edit", async () => {
    const { dialog, backend } = await openEdit("Azure OpenAI production");
    await userEvent.type(field(dialog, /^max output tokens/i), "8192");
    await userEvent.click(button(dialog, "Save changes"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(backend.state.providers[0]?.max_output_tokens).toBe(8192);

    const again = await openEdit("Azure OpenAI production", backend);
    const input = field(again.dialog, /^max output tokens/i);
    expect(input.value).toBe("8192");
    await userEvent.clear(input);
    await userEvent.click(button(again.dialog, "Save changes"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const patches = backend.calls.filter((c) => c.method === "PATCH");
    expect(patches[patches.length - 1]?.body).toMatchObject({ max_output_tokens: null });
    expect(backend.state.providers[0]?.max_output_tokens).toBeNull();
  });

  it("lets a stored provider change its API style and sends it on save", async () => {
    const { dialog, backend } = await openEdit("Azure OpenAI production");
    const style = within(dialog).getByRole("radiogroup", { name: "API style" });
    expect(within(style).getByRole("radio", { name: "Chat Completions" })).toBeChecked();
    await userEvent.click(within(style).getByRole("radio", { name: "Responses" }));
    await userEvent.click(button(dialog, "Save changes"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(backend.calls.find((c) => c.method === "PATCH")?.body).toMatchObject({
      wire_api: "responses",
    });
    expect(backend.state.providers[0]?.wire_api).toBe("responses");
  });

  it("reports a refresh failure inline and keeps the saved models", async () => {
    const { backend } = seedRouter();
    backend.state.providers.find((p) => p.code === "router")!.endpoint =
      "https://nodiscovery.example.com/v1";
    const { dialog } = await openEdit("Router prod", backend);
    await userEvent.click(button(dialog, "Refresh models"));
    await expectMessage(
      within(dialog),
      "The provider does not offer a model list (404 Not Found).",
    );
    expect(within(dialog).getByRole("list", { name: "Selected models" })).toBeInTheDocument();
    expect(within(dialog).getByText("legacy/retired-model")).toBeInTheDocument();
    expect(button(dialog, "Try again")).toBeInTheDocument();
  });
});

describe("Provider list", () => {
  it("shows each provider's API style and preset label, also as phone cards", async () => {
    const backend = createFakeBackend();
    backend.handle(
      "POST",
      `${API}/ai/providers`,
      {
        code: "router",
        kind: "openai",
        label: "Router prod",
        model_ids: ["openai/gpt-5"],
        wire_api: "responses",
        preset: "openrouter",
      },
      "t",
    );
    renderApp({ backend, path: "/ai-providers" });
    const table = await screen.findByRole("table", { name: "AI providers" });
    const row = within(table).getByText("Router prod").closest("tr") as HTMLElement;
    expect(await within(row).findByText("OpenRouter")).toBeInTheDocument();
    expect(within(row).getByText("Responses")).toBeInTheDocument();
    const legacy = within(table).getByText("Azure OpenAI production").closest("tr") as HTMLElement;
    expect(within(legacy).getByText("Chat Completions")).toBeInTheDocument();
  });

  it("keeps the style and preset visible on phone cards", async () => {
    setViewportWidth(375);
    renderApp({ path: "/ai-providers" });
    const list = await screen.findByRole("list", { name: "AI providers" });
    expect(within(list).getAllByText("Chat Completions").length).toBeGreaterThan(0);
    expect(within(list).getByText("Not applicable")).toBeInTheDocument();
  });
});

describe("Phone sheet and motion", () => {
  it("runs the whole flow in a bottom sheet at phone width", async () => {
    setViewportWidth(375);
    const { dialog, backend } = await openAdd();
    await pickPreset(dialog, "ollama");
    await fetchModels(dialog);
    await userEvent.click(await within(dialog).findByRole("checkbox", { name: "mistral-nemo" }));
    await userEvent.click(button(dialog, "Add provider"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(createCalls(backend)[0]?.body).toMatchObject({
      preset: "ollama",
      model_ids: ["mistral-nemo"],
    });
  });

  it("works with reduced motion and moves focus without relying on animation", async () => {
    document.documentElement.classList.add("reduce-motion");
    try {
      const { dialog } = await openAdd();
      await pickPreset(dialog, "ollama");
      expect(within(dialog).getByRole("heading", { name: "Connect" })).toHaveFocus();
      await act(async () => {
        await userEvent.click(button(dialog, "Back"));
      });
      expect(
        await within(dialog).findByRole("heading", { name: "Choose a provider" }),
      ).toHaveFocus();
    } finally {
      document.documentElement.classList.remove("reduce-motion");
    }
  });

  it("animates the step change with opacity and transform only, from the motion tokens", () => {
    const css = readFileSync(resolve(__dirname, "../../styles/admin-theme.css"), "utf8");
    const rule = /\.wizard-step \{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(rule).toMatch(/animation: enter-fade-small var\(--motion-fast\) var\(--motion-ease\)/);
    const keyframes = /@keyframes enter-fade-small \{([\s\S]*?)\n\}\n/.exec(css)?.[1] ?? "";
    expect(keyframes.replace(/opacity|transform/g, "")).not.toMatch(/[a-z-]+:/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\) \{\s*\.wizard-step/);
  });
});
