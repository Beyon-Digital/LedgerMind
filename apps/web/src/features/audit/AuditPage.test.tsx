import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import * as workbench from "../../lib/workbench";
import { AuditLog } from "./AuditPage";

const APPROVAL_ID = "11111111-1111-4111-8111-111111111111";
const COMMAND_ID = "22222222-2222-4222-8222-222222222222";

beforeEach(() => {
  vi.spyOn(workbench, "listApprovals").mockResolvedValue({
    items: [
      {
        approval_id: APPROVAL_ID,
        operation: "payments.release",
        requester: { kind: "USER", id: "33333333-3333-4333-8333-333333333333" },
        state: "approved",
        amount: "120.0000",
        created_at: "2026-10-01T10:00:00+00:00",
        consumed_command_id: COMMAND_ID,
      } as unknown as workbench.ApprovalRow,
    ],
    next_cursor: null,
  });
  vi.spyOn(workbench, "listDeadLetters").mockResolvedValue({ items: [], next_cursor: null });
  vi.spyOn(workbench, "getCommandReceipt").mockResolvedValue({
    operation: "payments.release",
    state: "SUCCEEDED",
    principal_id: "p",
    principal_kind: "USER",
    idempotency_key: "key-1",
    channel: "web",
  } as unknown as workbench.CommandReceiptRow);
  vi.spyOn(workbench, "listCommandAudit").mockResolvedValue({ items: [], next_cursor: null });
  vi.spyOn(workbench, "listCommandEffects").mockResolvedValue({ items: [], next_cursor: null });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <AuditLog />
    </QueryClientProvider>,
  );
}

it("is one list with a type filter, and reads only the chosen type", async () => {
  const user = userEvent.setup();
  mount();
  expect(await screen.findByText("payments.release")).toBeInTheDocument();
  expect(workbench.listDeadLetters).not.toHaveBeenCalled();
  await user.selectOptions(screen.getByRole("combobox", { name: "Type" }), "jobs");
  expect(await screen.findByText("No failed jobs")).toBeInTheDocument();
  expect(screen.queryByText("payments.release")).not.toBeInTheDocument();
});

it("keeps ids behind the row's details, which lead on to the command's history", async () => {
  const user = userEvent.setup();
  mount();
  const row = await screen.findByRole("button", { name: /payments\.release/ });
  expect(screen.queryByText(APPROVAL_ID)).not.toBeInTheDocument();
  await user.click(row);
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByText(APPROVAL_ID)).toBeInTheDocument();
  await user.click(within(dialog).getByRole("button", { name: "View history" }));
  expect(screen.getByRole("textbox", { name: "Command ID" })).toHaveValue(COMMAND_ID);
  expect(await screen.findByText("No audit events")).toBeInTheDocument();
  expect(workbench.getCommandReceipt).toHaveBeenCalledWith(COMMAND_ID, expect.anything());
});
