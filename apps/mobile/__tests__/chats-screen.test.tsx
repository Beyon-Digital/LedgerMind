import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";

import { ChatsScreen } from "../src/screens/copilot/ChatsScreen";
import { chooseChat } from "../src/lib/chat-choice";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockBack = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ back: mockBack, canGoBack: () => true }),
  useLocalSearchParams: () => ({ current: "c1" }),
  Stack: { Screen: () => null },
}));
jest.mock("../src/lib/chat-choice", () => ({ chooseChat: jest.fn() }));
jest.mock("../src/lib/copilot-hooks", () => ({
  useCopilotConversations: () => ({
    data: {
      pages: [
        {
          conversations: [
            { id: "c1", title: "Open one" },
            { id: "c2", title: "Older one" },
          ],
        },
      ],
    },
    hasNextPage: false,
  }),
}));

afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
});

it("marks the open chat, and picking another hands it back and closes", () => {
  mountScreen(<ChatsScreen />);
  expect(screen.getByText("Open one")).toBeTruthy();
  expect(screen.getByText("Open")).toBeTruthy();
  fireEvent.press(screen.getByText("Older one"));
  expect(chooseChat).toHaveBeenCalledWith("c2");
  expect(mockBack).toHaveBeenCalled();
});
