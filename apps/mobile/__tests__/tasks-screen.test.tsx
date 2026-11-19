import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";
import type { TriggerRun } from "@finops/api-client";

import { accountingApi } from "../src/lib/api";
import { copilotApi } from "../src/lib/copilot-api";
import { listApprovals } from "../src/lib/payments";
import { TasksScreen } from "../src/screens/tasks/TasksScreen";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => false }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/api", () => ({
  accountingApi: { pendingSuggestions: jest.fn() },
}));
jest.mock("../src/lib/payments", () => ({ listApprovals: jest.fn() }));
jest.mock("../src/lib/copilot-api", () => ({
  copilotApi: { triggerRunsNeedingAttention: jest.fn() },
}));

const clients: QueryClient[] = [];
afterEach(() => {
  clients.forEach((c) => c.clear());
  clients.length = 0;
  jest.resetAllMocks();
});

function mount() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <ThemeProvider>
        <TasksScreen />
      </ThemeProvider>
    </QueryClientProvider>,
  );
}

const hoursFromNow = (h: number) =>
  new Date(Date.now() + h * 3_600_000).toISOString();

const runs: TriggerRun[] = [
  {
    run_id: "run-draft",
    conversation_id: "conv-draft",
    kind: "DOCUMENT_REGISTERED",
    status: "awaiting_approval",
    created_at: hoursFromNow(-1),
    updated_at: hoursFromNow(-1),
    error_code: null,
    proposal: {
      id: "p1",
      status: "pending",
      headline: "Draft a bill for Acme",
      expires_at: hoursFromNow(5),
    },
  },
  {
    run_id: "run-failed",
    conversation_id: "conv-failed",
    kind: "DAILY_SWEEP",
    status: "failed",
    created_at: hoursFromNow(-3),
    updated_at: hoursFromNow(-2),
    error_code: "deadline_exceeded",
    proposal: null,
  },
];

it("lists the automatic runs that need you, with text status labels, and opens them", async () => {
  jest.mocked(accountingApi.pendingSuggestions).mockResolvedValue([]);
  jest.mocked(listApprovals).mockResolvedValue({ items: [] } as never);
  jest
    .mocked(copilotApi.triggerRunsNeedingAttention)
    .mockResolvedValue(runs as never);
  mount();

  await screen.findByText("Review what the AI drafted");
  expect(screen.getByText("To review")).toBeTruthy();
  expect(screen.getByText("An automatic AI task failed")).toBeTruthy();
  expect(screen.getByText("Failed")).toBeTruthy();
  expect(
    screen.getByText(/The task took too long and was stopped\./),
  ).toBeTruthy();
  expect(screen.queryByText(/deadline_exceeded/)).toBeNull();
  expect(screen.queryByText("You’re all caught up")).toBeNull();

  fireEvent.press(screen.getByText("Review what the AI drafted"));
  expect(mockPush).toHaveBeenLastCalledWith("/ask/proposal?run=run-draft");
  fireEvent.press(screen.getByText("An automatic AI task failed"));
  expect(mockPush).toHaveBeenLastCalledWith("/ask?conversation=conv-failed");
});

it("says all caught up only when nothing, including automatic runs, is waiting", async () => {
  jest.mocked(accountingApi.pendingSuggestions).mockResolvedValue([]);
  jest.mocked(listApprovals).mockResolvedValue({ items: [] } as never);
  jest
    .mocked(copilotApi.triggerRunsNeedingAttention)
    .mockResolvedValue([] as never);
  mount();
  await screen.findByText("You’re all caught up");
});

it("keeps the other tasks and offers a retry when only the automatic runs fail to load", async () => {
  jest.mocked(accountingApi.pendingSuggestions).mockResolvedValue([
    {
      id: "s1",
      suggestion_type: "bill",
      status: "PENDING",
      payload: { title: "Check this bill" },
    },
  ] as never);
  jest.mocked(listApprovals).mockResolvedValue({ items: [] } as never);
  jest
    .mocked(copilotApi.triggerRunsNeedingAttention)
    .mockRejectedValue(new Error("down"));
  mount();
  await screen.findByText("Approve a bill");
  await screen.findByText(/Some tasks couldn’t load\. down/);
  expect(screen.getByText("Retry tasks")).toBeTruthy();
});
