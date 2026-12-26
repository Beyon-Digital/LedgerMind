import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react-native";
import { Share, StyleSheet } from "react-native";
import { ThemeProvider } from "@finops/ui-native";
import { ApiError } from "@finops/api-client";

import { CopilotScreen } from "../CopilotScreen";

jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => false }),
  useLocalSearchParams: () => ({ conversation: "conv-1" }),
  useFocusEffect: jest.fn(),
}));
jest.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 0, bottom: 0, left: 0, right: 0 }),
}));
jest.mock("../../../components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../../../lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../../../lib/ui-hooks", () => ({
  queryError: (e: Error) => e.message,
  shortDate: () => "today",
}));
jest.mock("../../../lib/workspace", () => ({
  activeTenantId: () => "fixture-tenant",
  onWorkspaceChange: () => () => {},
}));
jest.mock("../../../lib/copilot-events", () => ({
  subscribeRunEvents: jest.fn(() => new Promise(() => {})),
}));

const mockApi = {
  conversationsPage: jest.fn(),
  conversation: jest.fn(),
  run: jest.fn(),
  retryRun: jest.fn(),
  setMessageFeedback: jest.fn(),
  clearMessageFeedback: jest.fn(),
};
jest.mock("../../../lib/copilot-api", () => ({
  copilotApi: {
    conversationsPage: () => mockApi.conversationsPage(),
    conversation: () => mockApi.conversation(),
    run: (id: string) => mockApi.run(id),
    retryRun: (id: string) => mockApi.retryRun(id),
    setMessageFeedback: (id: string, rating: string) =>
      mockApi.setMessageFeedback(id, rating),
    clearMessageFeedback: (id: string) => mockApi.clearMessageFeedback(id),
  },
  isTerminalRunEvent: () => false,
}));

const message = (id: string, run_id: string, role: string, text: string) => ({
  id,
  conversation_id: "conv-1",
  run_id,
  role,
  content: { type: "text", text } as Record<string, unknown>,
  context_refs: [],
  attachment_ids: [],
  model_id: null,
  created_at: "2026-12-01T07:00:00+00:00",
});

const THREAD = [
  message("q1", "run-0", "user", "Who owes me?"),
  message("a1", "run-0", "assistant", "Two customers do."),
  message("q2", "run-1", "user", "And bills?"),
  message("a2", "run-1", "assistant", "Three bills are due."),
];

let thread = THREAD;
let feedback: Record<string, { rating: string; comment: null }> = {};
let statuses: Record<string, string> = {};

beforeEach(() => {
  jest.clearAllMocks();
  thread = THREAD;
  feedback = {};
  statuses = { "run-1": "completed" };
  mockApi.conversationsPage.mockResolvedValue({
    conversations: [{ id: "conv-1", title: "Cash", updated_at: null }],
  });
  mockApi.conversation.mockImplementation(async () => ({
    conversation: { id: "conv-1" },
    messages: thread,
    feedback,
  }));
  mockApi.run.mockImplementation(async (id: string) => ({
    run: { id, status: statuses[id] ?? "running", error: null },
  }));
  mockApi.setMessageFeedback.mockResolvedValue({});
  mockApi.clearMessageFeedback.mockResolvedValue({});
  mockApi.retryRun.mockImplementation(async () => ({
    run: { id: "run-2", status: "running", error: null },
  }));
});

function mount() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: Infinity } },
  });
  const view = render(
    <QueryClientProvider client={client}>
      <ThemeProvider>
        <CopilotScreen />
      </ThemeProvider>
    </QueryClientProvider>,
  );
  return { client, ...view };
}

const button = (name: string, at = 0) =>
  screen.getAllByRole("button", { name })[at]!;
const selected = (name: string, at = 0) =>
  button(name, at).props.accessibilityState?.selected;

it("puts rate and share under each answer, and retry under the latest only", async () => {
  mount();
  await screen.findByRole("button", { name: "Retry" });
  for (const name of ["Good reply", "Bad reply", "Share reply"])
    expect(screen.getAllByRole("button", { name })).toHaveLength(2);
  expect(screen.getAllByRole("button", { name: "Retry" })).toHaveLength(1);
  const style = StyleSheet.flatten(button("Share reply").props.style);
  expect(style.width).toBeGreaterThanOrEqual(44);
  expect(style.height).toBeGreaterThanOrEqual(44);
  expect(screen.getByText("Three bills are due.")).toBeTruthy();
});

it("saves a rating at once and clears it when the pressed thumb is tapped", async () => {
  mount();
  await screen.findByRole("button", { name: "Retry" });
  fireEvent.press(button("Bad reply", 1));
  await waitFor(() => expect(selected("Bad reply", 1)).toBe(true));
  expect(mockApi.setMessageFeedback).toHaveBeenCalledWith("a2", "down");
  expect(selected("Good reply", 1)).toBe(false);
  expect(selected("Bad reply", 0)).toBe(false);

  fireEvent.press(button("Bad reply", 1));
  await waitFor(() => expect(selected("Bad reply", 1)).toBe(false));
  expect(mockApi.clearMessageFeedback).toHaveBeenCalledWith("a2");
});

it("shows the saved rating, and puts it back with a short error when saving fails", async () => {
  feedback = { a2: { rating: "up", comment: null } };
  let refuse: (error: Error) => void = () => {};
  mockApi.setMessageFeedback.mockImplementation(
    () => new Promise((_resolve, reject) => (refuse = reject)),
  );
  mount();
  await screen.findByRole("button", { name: "Retry" });
  expect(selected("Good reply", 1)).toBe(true);

  fireEvent.press(button("Bad reply", 1));
  await waitFor(() => expect(selected("Bad reply", 1)).toBe(true));
  await act(async () => refuse(new Error("offline")));
  expect(await screen.findByText("Couldn't save your rating.")).toBeTruthy();
  await waitFor(() => expect(selected("Good reply", 1)).toBe(true));
  expect(selected("Bad reply", 1)).toBe(false);
});

it("shares the answer's text and lets it be selected", async () => {
  const share = jest
    .spyOn(Share, "share")
    .mockResolvedValue({ action: Share.dismissedAction });
  mount();
  await screen.findByRole("button", { name: "Retry" });
  await act(async () => fireEvent.press(button("Share reply", 1)));
  expect(share).toHaveBeenCalledWith(
    { message: "Three bills are due.", title: "Cash" },
    { dialogTitle: "Cash" },
  );
  let node = screen.getByText("Three bills are due.").parent;
  while (node && !node.props.selectable) node = node.parent;
  expect(node).not.toBeNull();
});

it("streams a retry in place of the answer it replaces", async () => {
  const view = mount();
  fireEvent.press(await screen.findByRole("button", { name: "Retry" }));
  await waitFor(() =>
    expect(screen.queryByText("Three bills are due.") === null).toBe(true),
  );
  expect(mockApi.retryRun).toHaveBeenCalledWith("run-1");
  expect(screen.getByText("Stop")).toBeTruthy();
  expect(screen.getByText("Two customers do.")).toBeTruthy();
  expect(screen.getByText("And bills?")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();

  // The server keeps both answers; only the new one is shown.
  thread = [...THREAD, message("a3", "run-2", "assistant", "Four are due.")];
  statuses["run-2"] = "completed";
  await act(async () => {
    await view.client.invalidateQueries();
  });
  expect(await screen.findByText("Four are due.")).toBeTruthy();
  expect(screen.queryByText("Three bills are due.")).toBeNull();
  expect(screen.getAllByRole("button", { name: "Retry" })).toHaveLength(1);
});

it.each(["failed", "cancelled"])(
  "offers one icon retry on a %s run, and again when the retry ends the same way",
  async (status) => {
    thread = THREAD.slice(0, 3);
    statuses = { "run-1": status, "run-2": status };
    mount();
    const retry = await screen.findByRole("button", { name: "Retry" });
    expect(screen.queryByText("Retry")).toBeNull();
    fireEvent.press(retry);
    await waitFor(() => expect(mockApi.retryRun).toHaveBeenCalledWith("run-1"));
    // The new run ended the same way: it can be retried in turn.
    mockApi.retryRun.mockClear();
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Retry" }).props.accessibilityState
          ?.disabled,
      ).toBeFalsy(),
    );
    fireEvent.press(button("Retry"));
    await waitFor(() => expect(mockApi.retryRun).toHaveBeenCalledWith("run-2"));
    expect(screen.getByText("Two customers do.")).toBeTruthy();
  },
);

it("brings the old answer back when its retry ends with nothing", async () => {
  statuses["run-2"] = "failed";
  mount();
  fireEvent.press(await screen.findByRole("button", { name: "Retry" }));
  expect(await screen.findByText(/couldn't finish this response/)).toBeTruthy();
  expect(screen.getByText("Three bills are due.")).toBeTruthy();
  expect(screen.getAllByRole("button", { name: "Retry" })).toHaveLength(1);
});

it.each([
  ["a refusal", new ApiError(409, "conflict", "Only the latest answer.")],
  [
    "no credits",
    new ApiError(
      402,
      "network",
      "You are out of AI credits.",
      "INSUFFICIENT_CREDITS",
    ),
  ],
])("keeps the answer and says why after %s", async (_name, error) => {
  mockApi.retryRun.mockRejectedValue(error);
  mount();
  fireEvent.press(await screen.findByRole("button", { name: "Retry" }));
  expect(await screen.findByText(error.message)).toBeTruthy();
  expect(screen.getByText("Three bills are due.")).toBeTruthy();
});

it("offers no retry while the run is going, or for a run the platform started", async () => {
  statuses = { "run-1": "running" };
  const first = mount();
  await screen.findByText("Three bills are due.");
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  first.unmount();

  statuses = { "run-1": "failed" };
  thread = [
    {
      ...THREAD[2]!,
      content: { type: "trigger", kind: "BANK_IMPORT_COMMITTED", text: "x" },
    },
  ];
  mount();
  await screen.findByText(/couldn't finish this response/);
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
});
