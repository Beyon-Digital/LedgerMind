import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";
import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { AskPage } from "./AskPage";
import {
  CHECK_FAILED_MESSAGE,
  DEMO_MODE_MESSAGE,
  NO_MODEL_MESSAGE,
} from "./CopilotConnectionNotice";

const TENANT = "connection-tenant";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

const model = (provider_id: string, model_id: string, available = true) => ({
  provider_id,
  model_id,
  available,
  auto_default: true,
  tools: true,
  structured_output: true,
  vision: false,
});

type ModelsAnswer = () => Response | Promise<Response>;
const transport = { modelsCalls: 0, runCalls: 0, answer: (() => json({})) as ModelsAnswer };

let client: QueryClient;
function mount() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <AskPage />
    </QueryClientProvider>,
  );
}
const sendButton = () => screen.getByRole("button", { name: "Send message" });
const composer = () => screen.getByRole("textbox", { name: "Message Copilot" });
const typeMessage = () => fireEvent.change(composer(), { target: { value: "Who owes me money?" } });

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", "/app/ask");
  transport.modelsCalls = 0;
  transport.runCalls = 0;
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init = {}) => {
      const path = new URL(String(input)).pathname;
      if (path === "/api/v1/copilot/conversations/conversation-1" && init.method !== "POST")
        return json({
          conversation: {
            id: "conversation-1",
            owner_user_id: "user-1",
            title: "Earlier conversation",
            status: "active",
            summary: null,
            archived_at: null,
            created_at: "2026-10-18T00:00:00+00:00",
            updated_at: "2026-10-18T00:00:00+00:00",
          },
          messages: [
            {
              id: "message-1",
              conversation_id: "conversation-1",
              run_id: null,
              role: "user",
              content: "What did I spend in September?",
              context_refs: [],
              attachment_ids: [],
              model_id: null,
              created_at: "2026-10-18T00:00:00+00:00",
            },
          ],
        });
      if (path === "/api/v1/copilot/models") {
        transport.modelsCalls += 1;
        return transport.answer();
      }
      if (path.startsWith("/api/v1/copilot/conversations")) {
        transport.runCalls += 1;
        return json({ error: "A send reached the server" }, 500);
      }
      throw new Error(`Unexpected transport call: ${path}`);
    }),
  });
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("Copilot language model connection", () => {
  it("shows no model name while the models request is still loading", async () => {
    let release!: (response: Response) => void;
    transport.answer = () => new Promise<Response>((resolve) => (release = resolve));
    mount();
    expect(await screen.findByText("Checking whether Copilot is connected.")).toBeVisible();
    expect(screen.queryByText("Workspace default")).toBeNull();
    expect(screen.queryByRole("combobox", { name: "AI model" })).toBeNull();
    release(json({ models: [model("azure_openai", "gpt-real")], auto: null }));
    await screen.findByRole("combobox", { name: "AI model" });
    expect(screen.queryByText("Checking whether Copilot is connected.")).toBeNull();
  });

  it("blocks Send with an accessible reason when no language model is configured", async () => {
    transport.answer = () => json({ models: [], auto: null });
    mount();
    const notice = await screen.findByText(NO_MODEL_MESSAGE);
    typeMessage();
    expect(sendButton()).toBeDisabled();
    expect(notice).toHaveAttribute("id");
    const reason = notice.getAttribute("id")!;
    expect(composer().getAttribute("aria-describedby")).toContain(reason);
    expect(sendButton().getAttribute("aria-describedby")).toBe(reason);
    // Enter in the composer must not start a run either, and the draft is kept.
    fireEvent.keyDown(composer(), { key: "Enter" });
    expect(transport.runCalls).toBe(0);
    expect(composer()).toHaveValue("Who owes me money?");
  });

  it("treats models that are not available as no language model", async () => {
    transport.answer = () =>
      json({ models: [model("azure_openai", "gpt-real", false)], auto: null });
    mount();
    await screen.findByText(NO_MODEL_MESSAGE);
    typeMessage();
    expect(sendButton()).toBeDisabled();
  });

  it("keeps history readable when no language model is configured", async () => {
    window.history.replaceState({}, "", "/app/ask?conversation=conversation-1");
    transport.answer = () => json({ models: [], auto: null });
    mount();
    await screen.findByText(NO_MODEL_MESSAGE);
    expect(await screen.findByText("What did I spend in September?")).toBeVisible();
    expect(composer()).toBeEnabled();
  });

  it("warns about demo mode but keeps Send enabled when only the mock model exists", async () => {
    transport.answer = () => json({ models: [model("mock", "mock-script")], auto: null });
    mount();
    expect(await screen.findByText(DEMO_MODE_MESSAGE)).toBeVisible();
    expect(screen.queryByText(NO_MODEL_MESSAGE)).toBeNull();
    typeMessage();
    await waitFor(() => expect(sendButton()).toBeEnabled());
    fireEvent.click(sendButton());
    await waitFor(() => expect(transport.runCalls).toBe(1));
  });

  it("shows no notice and enables Send when a real model is connected", async () => {
    transport.answer = () => json({ models: [model("azure_openai", "gpt-real")], auto: null });
    mount();
    await screen.findByRole("combobox", { name: "AI model" });
    expect(screen.queryByText(NO_MODEL_MESSAGE)).toBeNull();
    expect(screen.queryByText(DEMO_MODE_MESSAGE)).toBeNull();
    typeMessage();
    await waitFor(() => expect(sendButton()).toBeEnabled());
  });

  it("offers Try again when the models request fails, without disabling Send", async () => {
    transport.answer = () => json({ error: "Upstream down" }, 503);
    mount();
    expect(await screen.findByText(CHECK_FAILED_MESSAGE)).toBeVisible();
    typeMessage();
    expect(sendButton()).toBeEnabled();
    transport.answer = () => json({ models: [model("azure_openai", "gpt-real")], auto: null });
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await screen.findByRole("combobox", { name: "AI model" });
    expect(screen.queryByText(CHECK_FAILED_MESSAGE)).toBeNull();
    expect(transport.modelsCalls).toBe(2);
  });
});
