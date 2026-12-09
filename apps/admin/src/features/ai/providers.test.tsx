import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

const SEEDED_KEY = "sk-seeded-secret-9f3a";

async function openMenu(label: string, item: string) {
  const trigger = await screen.findByRole("button", { name: `Actions for ${label}` });
  await userEvent.click(trigger);
  // jsdom has no popover support, so every row's closed menu is also in the DOM.
  // Scope to the menu this trigger controls.
  const menu = document.getElementById(trigger.getAttribute("aria-controls") ?? "") as HTMLElement;
  await userEvent.click(await within(menu).findByRole("menuitem", { name: item }));
}

function allFieldValues(root: HTMLElement): string[] {
  return Array.from(root.querySelectorAll("input, textarea")).map(
    (el) => (el as HTMLInputElement).value,
  );
}

describe("AI providers", () => {
  it("lists providers with key presence and hint, never the key", async () => {
    renderApp({ path: "/ai-providers" });
    const list = await screen.findByRole("list", { name: "AI providers" });
    expect(within(list).getByText("Stored, ends in 9f3a")).toBeInTheDocument();
    expect(within(list).getByText("Not set")).toBeInTheDocument();
    expect(document.body.textContent).not.toContain(SEEDED_KEY);
  });

  it("never renders or prefills an existing key when editing", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-providers" });
    await openMenu("Azure OpenAI production", "Edit");
    const dialog = await screen.findByRole("dialog");

    expect(within(dialog).getByText(/A key is stored, ending in 9f3a/)).toBeInTheDocument();
    // No key input exists until "Replace key" is chosen.
    expect(dialog.querySelector('input[type="password"]')).toBeNull();
    expect(dialog.textContent).not.toContain(SEEDED_KEY);
    expect(allFieldValues(dialog).join("|")).not.toContain("sk-");

    await userEvent.click(within(dialog).getByRole("button", { name: "Replace key" }));
    const keyInput = dialog.querySelector('input[type="password"]') as HTMLInputElement;
    expect(keyInput).not.toBeNull();
    expect(keyInput.value).toBe("");
    expect(keyInput).toHaveAttribute("autocomplete", "new-password");
    expect(document.body.textContent).not.toContain(SEEDED_KEY);
  });

  it("saves an edit without sending api_key unless the key was replaced", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-providers" });
    await openMenu("Azure OpenAI production", "Edit");
    const dialog = await screen.findByRole("dialog");
    const label = within(dialog).getByRole("textbox", { name: /^label/i });
    await userEvent.clear(label);
    await userEvent.type(label, "Azure OpenAI primary");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const patch = backend.calls.find((c) => c.method === "PATCH");
    expect(patch?.body).not.toHaveProperty("api_key");
    expect((patch?.body as { label: string }).label).toBe("Azure OpenAI primary");
    expect(await screen.findByText("Azure OpenAI primary")).toBeInTheDocument();
  });

  it("sends a replacement key once and shows only the new hint afterwards", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-providers" });
    await openMenu("Azure OpenAI production", "Edit");
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Replace key" }));
    await userEvent.type(
      dialog.querySelector('input[type="password"]') as HTMLInputElement,
      "sk-new-key-7777",
    );
    await userEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(
      (backend.calls.find((c) => c.method === "PATCH")?.body as { api_key: string }).api_key,
    ).toBe("sk-new-key-7777");
    expect(await screen.findByText("Stored, ends in 7777")).toBeInTheDocument();
    expect(document.body.textContent).not.toContain("sk-new-key-7777");
    // The audit log redacts it too.
    expect(JSON.stringify(backend.state.audit)).not.toContain("sk-new-key-7777");
  });

  it("tests a connection and shows ok, latency and detail", async () => {
    renderApp({ path: "/ai-providers" });
    const row = (await screen.findByText("Azure OpenAI production")).closest("li") as HTMLElement;
    await userEvent.click(within(row).getByRole("button", { name: "Test connection" }));
    expect(
      await screen.findByText("Azure OpenAI production: connection ok, 184 ms"),
    ).toBeInTheDocument();
    expect(screen.getByText("Completion returned in 184 ms.")).toBeInTheDocument();
  });

  it("reports a failed connection test with its detail", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      target.endsWith("/test")
        ? {
            status: 200,
            body: { ok: false, latency_ms: 12, detail: "401 from provider: invalid credentials" },
          }
        : original(method, target, body, bearer);
    renderApp({ backend, path: "/ai-providers" });
    const row = (await screen.findByText("Azure OpenAI production")).closest("li") as HTMLElement;
    await userEvent.click(within(row).getByRole("button", { name: "Test connection" }));
    expect(
      await screen.findByText("Azure OpenAI production: connection failed, 12 ms"),
    ).toBeInTheDocument();
    expect(screen.getByText("401 from provider: invalid credentials")).toBeInTheDocument();
  });

  it("says why a provider refused, once, in the provider's own words", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    const detail =
      'HttpError: Invalid status code 400 Bad Request with message: {"type":"error","error":{"type":"invalid_request_error","message":"`temperature` is deprecated for this model."},"request_id":"req_1"}';
    backend.handle = (method, target, body, bearer) =>
      target.endsWith("/test")
        ? { status: 200, body: { ok: false, latency_ms: 435, detail } }
        : original(method, target, body, bearer);
    renderApp({ backend, path: "/ai-providers" });
    const row = (await screen.findByText("Azure OpenAI production")).closest("li") as HTMLElement;
    await userEvent.click(within(row).getByRole("button", { name: "Test connection" }));
    expect(
      await screen.findByText("`temperature` is deprecated for this model. (400)"),
    ).toBeInTheDocument();
    expect(screen.queryByText(/request_id/)).not.toBeInTheDocument();
    // The banner is the only report: no second, pop-up one.
    expect(screen.queryByText(/Connection test failed/)).not.toBeInTheDocument();
  });

  it("sets the default only after confirmation, and only for enabled providers", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-providers" });
    await openMenu("Mock model", "Set as default");
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/applies to the running API immediately/)).toBeInTheDocument();
    expect(backend.calls.some((c) => c.path.endsWith("/set-default"))).toBe(false);
    await userEvent.click(within(dialog).getByRole("button", { name: "Set as default" }));
    await waitFor(() =>
      expect(backend.state.providers.find((p) => p.code === "mock-local")?.is_default).toBe(true),
    );
  });

  it("enables and disables a provider through PATCH", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-providers" });
    await openMenu("Mock model", "Disable");
    await waitFor(() =>
      expect(backend.calls.find((c) => c.method === "PATCH")?.body).toEqual({ enabled: false }),
    );
    await openMenu("Mock model", "Enable");
    await waitFor(() =>
      expect(backend.state.providers.find((p) => p.code === "mock-local")?.enabled).toBe(true),
    );
  });

  it("deletes after confirmation and explains the 409 for the default provider", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/ai-providers" });
    await openMenu("Azure OpenAI production", "Delete");
    let dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Delete provider" }));
    await expectMessage(within(dialog), "The default provider cannot be deleted.");
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    await openMenu("Mock model", "Delete");
    dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Delete provider" }));
    await waitFor(() => expect(screen.queryByText("Mock model")).not.toBeInTheDocument());
    expect(backend.state.providers).toHaveLength(1);
  });
});
