import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import * as saving from "../../lib/save-file";
import { data, json, mount, serve, type Call } from "../lists/testTransport";
import { AiRecordsPage } from "./AiRecordsPage";

const record = (over: Record<string, unknown> = {}) => ({
  id: "r-1",
  at: "2026-12-24T09:30:00Z",
  user_id: "u-2",
  purpose: "chat",
  run_id: null,
  conversation_id: null,
  model: "claude-opus-5-6",
  status: "answered",
  request_bytes: 10,
  answer_bytes: 10,
  prompt_tokens: 5,
  completion_tokens: 5,
  finished_at: "2026-12-24T09:30:05Z",
  ...over,
});
const TEXT = {
  request: {
    instructions: "Be brief.",
    messages: [{ role: "user", content: [{ type: "text", text: "<b>What do we owe?</b>" }] }],
  },
  answer: { content: [{ type: "text", text: "Two bills." }] },
};
const ROOT = "/api/v2/ai-activity";

let role: string;
let everyone: boolean;
let kept: { days: number; own_days: number | null; platform_days: number; min_days: number };
beforeEach(() => {
  role = "COMPANY_OWNER";
  everyone = true;
  kept = { days: 365, own_days: null, platform_days: 365, min_days: 90 };
});
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const start = (extra: (call: Call) => Response | undefined = () => undefined) =>
  serve((call) => {
    const own = extra(call);
    if (own) return own;
    const path = call.url.pathname;
    if (path === ROOT)
      return json({
        items: [record(), record({ id: "r-2", user_id: "u-1", status: "blocked" })],
        next_cursor: null,
        everyone,
      });
    if (path === `${ROOT}/retention`) {
      if (call.method === "PUT") {
        const days = (call.body as unknown as { days: number | null }).days;
        kept = { ...kept, own_days: days, days: days ?? kept.platform_days };
      }
      return json(kept);
    }
    if (path === `${ROOT}/r-1`) return json({ ...record(), ...TEXT });
    if (path === `${ROOT}/r-1/report`) return json({ report_id: "x" }, 201);
    if (path.endsWith("/members"))
      return data({
        items: [
          { user_id: "u-1", label: "Asha Rao", is_you: true },
          { user_id: "u-2", label: "Dev Patel", is_you: false },
        ],
      });
    if (path.endsWith("/capabilities")) return json({ scope: { role, granted_capabilities: [] } });
    return undefined;
  });
const asked = (server: ReturnType<typeof start>, path: string) =>
  server.calls.filter((call) => call.url.pathname === path);

describe("the list", () => {
  it("shows an owner everybody's requests without their text", async () => {
    const server = start();
    mount(<AiRecordsPage />);
    const list = await screen.findByRole("list", { name: "AI requests" });
    await waitFor(() => expect(list).toHaveTextContent("Chat · Dev Patel"));
    expect(list).toHaveTextContent("Chat · You");
    expect(list).toHaveTextContent("Stopped by a content check");
    expect(asked(server, `${ROOT}/r-1`)).toHaveLength(0);
    expect(screen.getByRole("combobox", { name: "Person" })).toBeVisible();
  });

  it("shows a member their own, with no choice of person and no say on how long", async () => {
    role = "ACCOUNTANT";
    everyone = false;
    start();
    mount(<AiRecordsPage />);
    await screen.findByRole("list", { name: "AI requests" });
    expect(await screen.findByText("Kept for 365 days")).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "Person" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Change" })).toBeNull();
  });

  it("asks for one person and whole days", async () => {
    const server = start();
    const user = userEvent.setup();
    mount(<AiRecordsPage />);
    await user.click(await screen.findByRole("combobox", { name: "Person" }));
    await user.click(await screen.findByRole("option", { name: "Dev Patel" }));
    await user.type(screen.getByRole("textbox", { name: "From" }), "2026-12-24");
    await user.type(screen.getByRole("textbox", { name: "To" }), "2026-12-24");
    await user.tab();
    await waitFor(() => {
      const sent = asked(server, ROOT).at(-1)!.url.searchParams;
      expect(sent.get("user_id")).toBe("u-2");
      const span = Date.parse(sent.get("to")!) - Date.parse(sent.get("from")!);
      expect(span).toBe(24 * 3600 * 1000);
    });
  });
});

describe("one request", () => {
  it("reads the text once, shows it as text, and reports it with a reason", async () => {
    const server = start();
    const user = userEvent.setup();
    mount(<AiRecordsPage />);
    await user.click(await screen.findByRole("button", { name: /Chat, Dev Patel/ }));
    const dialog = await screen.findByRole("dialog", { name: "Chat · Dev Patel" });
    expect(await within(dialog).findByText("<b>What do we owe?</b>")).toBeVisible();
    expect(within(dialog).getByText("Two bills.")).toBeVisible();
    expect(within(dialog).queryByText("Be brief.")).toBeNull();
    expect(asked(server, `${ROOT}/r-1`)).toHaveLength(1);

    await user.click(within(dialog).getByRole("button", { name: "Report" }));
    const report = await screen.findByRole("dialog", { name: "Report this answer?" });
    await user.click(within(report).getByRole("button", { name: "Report" }));
    expect(await within(report).findByText("Say what is wrong.")).toBeVisible();
    await user.type(within(report).getByLabelText(/What is wrong/), "Wrong total");
    await user.click(within(report).getByRole("button", { name: "Report" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(asked(server, `${ROOT}/r-1/report`)[0]!.body).toEqual({ reason: "Wrong total" });
  });
});

describe("exporting", () => {
  const part = (text: string, next?: string) =>
    new Response(text, { status: 200, headers: next ? { "x-next-cursor": next } : {} });

  it("saves every part as one file, only after a yes", async () => {
    const save = vi.spyOn(saving, "saveFile").mockImplementation(() => undefined);
    const server = start((call) =>
      call.url.pathname === `${ROOT}/export`
        ? call.url.searchParams.get("cursor")
          ? part('{"id":"r-2"}\n')
          : part('{"id":"r-1"}\n', "next")
        : undefined,
    );
    const user = userEvent.setup();
    mount(<AiRecordsPage />);
    await screen.findByRole("list", { name: "AI requests" });
    await user.click(screen.getByRole("button", { name: "Export" }));
    const dialog = await screen.findByRole("dialog", { name: "Export AI requests?" });
    expect(dialog).toHaveTextContent("Everybody’s requests.");
    expect(dialog).toHaveTextContent("the export is logged");
    expect(asked(server, `${ROOT}/export`)).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Export" }));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
    const [name, blob] = save.mock.calls[0]!;
    expect(name).toBe("ai-requests.ndjson");
    expect(blob.size).toBe('{"id":"r-1"}\n{"id":"r-2"}\n'.length);
  });

  it("saves nothing when a part cannot be read", async () => {
    const save = vi.spyOn(saving, "saveFile").mockImplementation(() => undefined);
    start((call) =>
      call.url.pathname === `${ROOT}/export`
        ? call.url.searchParams.get("cursor")
          ? json({ error: { code: "INTERNAL", message: "no key" } }, 500)
          : part('{"id":"r-1"}\n', "next")
        : undefined,
    );
    const user = userEvent.setup();
    mount(<AiRecordsPage />);
    await screen.findByRole("list", { name: "AI requests" });
    await user.click(screen.getByRole("button", { name: "Export" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Export" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Nothing was saved.");
    expect(save).not.toHaveBeenCalled();
  });
});

describe("how long they are kept", () => {
  it("keeps within the limits and says what a shorter time deletes", async () => {
    const server = start();
    const user = userEvent.setup();
    mount(<AiRecordsPage />);
    await user.click(await screen.findByRole("button", { name: "Change" }));
    const dialog = await screen.findByRole("dialog", { name: "How long requests are kept" });
    await user.click(within(dialog).getByRole("switch", { name: "Set our own period" }));
    const days = within(dialog).getByLabelText(/^Days/);
    await user.clear(days);
    await user.type(days, "30");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("Enter 90 to 36500 days.")).toBeVisible();
    await user.clear(days);
    await user.type(days, "120");
    expect(
      within(dialog).getByText("Requests older than 120 days are deleted for good."),
    ).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Kept for 120 days")).toBeVisible();
    expect(
      asked(server, `${ROOT}/retention`)
        .filter((call) => call.method === "PUT")
        .map((call) => call.body),
    ).toEqual([{ days: 120 }]);
  });
});
