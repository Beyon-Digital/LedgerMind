import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";

import { CopilotScreen } from "../src/screens/copilot/CopilotScreen";

const mockParams: { conversation?: string } = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => false }),
  useLocalSearchParams: () => mockParams,
  useFocusEffect: jest.fn(),
}));
jest.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 0, bottom: 0, left: 0, right: 0 }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: () => "today",
}));

const message = (over: Record<string, unknown>) => ({
  id: "m",
  conversation_id: "conv-1",
  run_id: null,
  role: "user",
  content: {},
  context_refs: [],
  attachment_ids: [],
  model_id: null,
  created_at: "2026-11-19T07:00:00+00:00",
  ...over,
});

const mockOpened: string[] = [];
jest.mock("../src/lib/copilot-hooks", () => ({
  TERMINAL_RUN_STATUSES: new Set(["completed", "failed", "cancelled"]),
  useCopilotConversations: () => ({
    data: { pages: [{ conversations: [] }] },
    hasNextPage: false,
  }),
  useCopilotConversation: (id: string | null) => {
    if (id) mockOpened.push(id);
    return {
      isLoading: false,
      error: null,
      data: {
        conversation: { id },
        messages: [
          message({
            id: "m1",
            content: {
              type: "trigger",
              kind: "BANK_IMPORT_COMMITTED",
              text: "A bank import was committed. Propose no write.",
            },
          }),
          message({
            id: "m2",
            role: "assistant",
            content: { type: "text", text: "Two lines look matched." },
          }),
        ],
      },
    };
  },
  useCopilotRun: () => ({ data: undefined }),
  useCreateConversation: () => ({ isPending: false, mutateAsync: jest.fn() }),
  useCancelRun: () => ({ mutate: jest.fn(), isPending: false }),
  useResolveProposal: () => ({
    approve: { mutate: jest.fn(), isPending: false },
    reject: { mutate: jest.fn(), isPending: false },
  }),
  useRunEvents: () => ({
    events: [],
    lastSequence: 0,
    terminal: true,
    error: null,
  }),
  useSendMessage: () => ({ isPending: false, mutate: jest.fn() }),
}));

afterEach(() => {
  mockOpened.length = 0;
  delete mockParams.conversation;
});

function mount() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return render(
    <QueryClientProvider client={client}>
      <ThemeProvider>
        <CopilotScreen />
      </ThemeProvider>
    </QueryClientProvider>,
  );
}

it("says what started an automatic run instead of showing its instruction as the person's words", () => {
  mount();
  expect(screen.getByText("Started automatically: bank import")).toBeTruthy();
  expect(screen.getByText("Two lines look matched.")).toBeTruthy();
  expect(screen.queryByText(/Propose no write/)).toBeNull();
});

it("opens the conversation Tasks links to", () => {
  mockParams.conversation = "conv-from-tasks";
  mount();
  expect(mockOpened).toContain("conv-from-tasks");
});
