import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";

async function open() {
  const backend = createFakeBackend();
  renderApp({ backend, path: "/settings" });
  await screen.findByRole("heading", { name: "Settings" });
  await screen.findByRole("button", { name: "Edit billing service" });
  return backend;
}

describe("settings", () => {
  it("says which settings still come from the server's environment", async () => {
    await open();
    expect(screen.getAllByText("From the server environment")).toHaveLength(3);
  });

  it("saves an address and a write-only key, and never shows the key back", async () => {
    const backend = await open();
    await userEvent.click(screen.getByRole("button", { name: "Edit billing service" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/Address/), "https://billing.example.test");
    await userEvent.type(within(dialog).getByLabelText(/Access token/), "tok-secret-4321");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.getByText(/ends in 4321/)).toBeInTheDocument());
    const sent = backend.calls.find((call) => call.method === "PUT");
    expect(sent?.path).toBe("/settings/billing_service");
    expect(sent?.body).toEqual({
      value: { url: "https://billing.example.test" },
      secret: "tok-secret-4321",
    });
    expect(document.body.textContent).not.toContain("tok-secret");
  });

  it("keeps the stored key when the key box is left empty", async () => {
    const backend = await open();
    await userEvent.click(screen.getByRole("button", { name: "Edit relay limits" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/Requests a minute/), "30");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(backend.calls.some((call) => call.method === "PUT")).toBe(true));
    expect(backend.calls.find((call) => call.method === "PUT")?.body).toEqual({
      value: { rate_per_min: 30 },
    });
  });

  it("goes back to the environment", async () => {
    const backend = await open();
    await userEvent.click(screen.getByRole("button", { name: "Edit relay limits" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/Requests a minute/), "30");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await userEvent.click(await screen.findByRole("button", { name: "Reset relay limits" }));
    await waitFor(() => expect(screen.getAllByText("From the server environment")).toHaveLength(3));
    expect(backend.calls.some((call) => call.method === "DELETE")).toBe(true);
  });
});
