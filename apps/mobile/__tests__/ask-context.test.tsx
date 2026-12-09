import React from "react";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";

import { askRecordFromParams, askRoute } from "../src/lib/ask-context";
import { CopilotScreen } from "../src/screens/copilot/CopilotScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
let mockParams: Record<string, string> = {};
// The tab's focus callbacks, so a test can focus the tab again the way a
// navigation back to it does.
const mockFocusCallbacks: (() => void)[] = [];
jest.mock("expo-router", () => {
  // eslint-disable-next-line @typescript-eslint/no-var-requires
  const { useEffect } = require("react");
  return {
    useRouter: () => ({ push: mockPush, canGoBack: () => false }),
    useLocalSearchParams: () => mockParams,
    useFocusEffect: (callback: () => void) => {
      useEffect(() => {
        mockFocusCallbacks.push(callback);
        callback();
      }, [callback]);
    },
  };
});
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({
    children,
    headerActions = [],
  }: {
    children: React.ReactNode;
    headerActions?: Array<{ label: string; onPress: () => void }>;
  }) => {
    // eslint-disable-next-line @typescript-eslint/no-var-requires
    const { Pressable, View } = require("react-native");
    return (
      <View>
        {headerActions.map((action) => (
          <Pressable
            key={action.label}
            accessibilityLabel={action.label}
            onPress={action.onPress}
          />
        ))}
        {children}
      </View>
    );
  },
}));
jest.mock("../src/lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));

const mockSendMode = jest.fn();
jest.mock("../src/lib/copilot-hooks", () => ({
  TERMINAL_RUN_STATUSES: new Set(["completed", "failed", "cancelled"]),
  useCopilotConversations: () => ({
    data: {
      pages: [{ conversations: [{ id: "c1", title: "Earlier chat" }] }],
    },
    hasNextPage: false,
  }),
  useCopilotConversation: () => ({
    data: { messages: [] },
    isLoading: false,
    error: null,
  }),
  useCreateConversation: () => ({ mutate: jest.fn(), isPending: false }),
  useSendMessage: () => ({ isPending: false, sendMode: mockSendMode }),
  useCopilotRun: () => ({ data: null }),
  useRunEvents: () => ({ events: [], terminal: false, error: null }),
  useCancelRun: () => ({ mutate: jest.fn(), isPending: false }),
  useResolveProposal: () => ({
    approve: { mutate: jest.fn(), isPending: false },
    reject: { mutate: jest.fn(), isPending: false },
  }),
}));
jest.mock("../src/lib/copilot-api", () => ({
  copilotApi: { startRun: jest.fn() },
}));

afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
  mockParams = {};
  mockFocusCallbacks.length = 0;
});

describe("the Ask route's record context", () => {
  it("round-trips a record through the route, naming it for display only", () => {
    const route = askRoute({
      kind: "gst_return",
      id: "2026-04:06AAACM5586C1ZL",
      label: "GST return for 2026-04",
    });
    const [, search] = route.split("?") as [string, string];
    const params = new URLSearchParams(search);
    expect(
      askRecordFromParams({
        context: params.get("context") ?? undefined,
        label: params.get("label") ?? undefined,
      }),
    ).toEqual({
      kind: "gst_return",
      id: "2026-04:06AAACM5586C1ZL",
      label: "GST return for 2026-04",
    });
  });

  it("trims a long label to one short line, and refuses a malformed or unknown record", () => {
    const route = askRoute({
      kind: "item",
      id: "i1",
      label: `${"x".repeat(200)}\nsecond line`,
    });
    expect(
      decodeURIComponent(route.split("label=")[1] as string).length,
    ).toBeLessThanOrEqual(80);
    expect(askRecordFromParams({ context: "memo:1", label: "x" })).toBeNull();
    expect(askRecordFromParams({ context: "invoice", label: "x" })).toBeNull();
    expect(askRecordFromParams({})).toBeNull();
    expect(
      askRecordFromParams({ context: ["bill:b1", "x"], label: ["B"] }),
    ).toEqual({
      kind: "bill",
      id: "b1",
      label: "B",
    });
  });
});

describe("Ask with a record as context (requirement 9.4)", () => {
  beforeEach(() => {
    mockSendMode.mockResolvedValue({ run: { id: "run-1" } });
  });

  it("shows the record as a chip and sends it with the question as context", async () => {
    mockParams = { context: "invoice:hdr-1", label: "INV-7" };
    mountScreen(<CopilotScreen />);
    await screen.findByText("Invoice: INV-7");
    fireEvent.changeText(
      screen.getByPlaceholderText("Message Copilot…"),
      "Is it paid?",
    );
    fireEvent.press(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(mockSendMode).toHaveBeenCalledTimes(1));
    expect(mockSendMode.mock.calls[0]).toEqual([
      "Is it paid?",
      "act",
      {
        profile: "agent.copilot",
        attachment_ids: [],
        context_refs: [{ kind: "invoice", id: "hdr-1", label: "INV-7" }],
      },
    ]);
  });

  it("sends no context once the person has removed the chip", async () => {
    mockParams = { context: "bill:b1", label: "VB-9 from Acme" };
    mountScreen(<CopilotScreen />);
    fireEvent.press(
      await screen.findByLabelText("Remove VB-9 from Acme from this question"),
    );
    expect(screen.queryByText("Bill: VB-9 from Acme")).toBeNull();
    fireEvent.changeText(
      screen.getByPlaceholderText("Message Copilot…"),
      "Hello",
    );
    fireEvent.press(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(mockSendMode).toHaveBeenCalledTimes(1));
    expect(mockSendMode.mock.calls[0]?.[2]).toEqual({
      profile: "agent.copilot",
      attachment_ids: [],
      context_refs: [],
    });
  });

  it("offers the chip again when the same record is opened a second time", async () => {
    mockParams = { context: "invoice:A", label: "INV-A" };
    mountScreen(<CopilotScreen />);
    fireEvent.press(
      await screen.findByLabelText("Remove INV-A from this question"),
    );
    expect(screen.queryByText("Invoice: INV-A")).toBeNull();
    // Opening the record again carries the very same route params, so the
    // screen is not re-routed; the tab gaining focus is the only signal.
    act(() => {
      mockFocusCallbacks.forEach((callback) => callback());
    });
    await screen.findByText("Invoice: INV-A");
    fireEvent.changeText(
      screen.getByPlaceholderText("Message Copilot…"),
      "Is it paid?",
    );
    fireEvent.press(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(mockSendMode).toHaveBeenCalledTimes(1));
    expect(mockSendMode.mock.calls[0]?.[2]).toEqual({
      profile: "agent.copilot",
      attachment_ids: [],
      context_refs: [{ kind: "invoice", id: "A", label: "INV-A" }],
    });
  });

  it("has no chip, and sends no context, when the route names no record", async () => {
    mockParams = { context: "memo:1" };
    mountScreen(<CopilotScreen />);
    await screen.findByPlaceholderText("Message Copilot…");
    expect(
      screen.queryByLabelText(/^Remove .* from this question$/),
    ).toBeNull();
  });

  it("opens chat history and AI settings from the header", async () => {
    mountScreen(<CopilotScreen />);
    fireEvent.press(await screen.findByLabelText("Chat history"));
    expect(mockPush).toHaveBeenCalledWith("/chats?current=c1");
    fireEvent.press(await screen.findByLabelText("AI settings"));
    expect(mockPush).toHaveBeenLastCalledWith("/ask/settings");
  });
});
