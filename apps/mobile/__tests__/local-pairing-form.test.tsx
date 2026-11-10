import React from "react";
import {
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";

const mockPair = jest.fn();
const mockRememberedServer = jest.fn();
jest.mock("../src/lib/local-pairing", () => ({
  pairLocalServer: (...args: unknown[]) => mockPair(...args),
  rememberedLocalServer: () => mockRememberedServer(),
}));
jest.mock("../src/lib/config", () => ({
  runtimeConfig: () => ({ apiBaseUrl: "http://192.168.1.20:8483" }),
}));

import { LocalPairingForm } from "../src/components/LocalPairingForm";

beforeEach(() => {
  jest.clearAllMocks();
  mockRememberedServer.mockResolvedValue(null);
});

it("prefills the configured local server and lets a saved address replace that default", async () => {
  mockRememberedServer.mockResolvedValue("http://192.168.1.21:8483");
  render(
    <ThemeProvider>
      <LocalPairingForm onBusyChange={() => undefined} />
    </ThemeProvider>,
  );
  expect(screen.getByLabelText("Mac server address").props.value).toBe(
    "http://192.168.1.20:8483",
  );
  await waitFor(() =>
    expect(screen.getByLabelText("Mac server address").props.value).toBe(
      "http://192.168.1.21:8483",
    ),
  );
});

it("uses manual pairing and clears a rejected one-time code while retaining the editable address", async () => {
  mockPair.mockRejectedValue(
    new Error(
      "That pairing code is invalid or expired. Generate a new code on your Mac.",
    ),
  );
  const busy = jest.fn();
  render(
    <ThemeProvider>
      <LocalPairingForm onBusyChange={busy} />
    </ThemeProvider>,
  );
  fireEvent.changeText(
    screen.getByLabelText("Mac server address"),
    "http://192.168.1.10:8482",
  );
  fireEvent.changeText(screen.getByLabelText("Pairing code"), "one-time-code");
  fireEvent.press(screen.getByText("Connect to local workspace"));
  await waitFor(() =>
    expect(screen.getByText(/invalid or expired/)).toBeTruthy(),
  );
  expect(mockPair).toHaveBeenCalledWith(
    "http://192.168.1.10:8482",
    "one-time-code",
  );
  expect(screen.getByLabelText("Pairing code").props.value).toBe("");
  expect(screen.getByLabelText("Mac server address").props.value).toBe(
    "http://192.168.1.10:8482",
  );
  expect(busy.mock.calls).toEqual([[true], [false]]);
});

it("does not let a second press redeem the same one-time code concurrently", async () => {
  let complete!: () => void;
  mockPair.mockReturnValue(
    new Promise<void>((resolve) => {
      complete = resolve;
    }),
  );
  render(
    <ThemeProvider>
      <LocalPairingForm onBusyChange={() => undefined} />
    </ThemeProvider>,
  );
  fireEvent.changeText(
    screen.getByLabelText("Mac server address"),
    "http://192.168.1.10:8482",
  );
  fireEvent.changeText(screen.getByLabelText("Pairing code"), "one-time-code");
  const button = screen.getByText("Connect to local workspace");
  fireEvent.press(button);
  fireEvent.press(screen.getByRole("button"));
  expect(screen.getByLabelText("Mac server address").props.editable).toBe(
    false,
  );
  expect(screen.getByLabelText("Pairing code").props.editable).toBe(false);
  expect(mockPair).toHaveBeenCalledTimes(1);
  complete();
  await waitFor(() =>
    expect(screen.getByLabelText("Mac server address").props.editable).toBe(
      true,
    ),
  );
});
