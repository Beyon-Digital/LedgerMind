import React from "react";
import { Dimensions, Keyboard, Text, View } from "react-native";
import { act, render, screen } from "@testing-library/react-native";

import { KeyboardLift } from "../src/components/keyboard";

type Listener = (event: unknown) => void;

it("pads by what the keyboard covers of the window, less the inset", () => {
  const listeners: Record<string, Listener> = {};
  jest.spyOn(Keyboard, "addListener").mockImplementation(((
    name: string,
    listener: Listener,
  ) => {
    listeners[name] = listener;
    return { remove: jest.fn() };
  }) as never);
  jest.spyOn(Keyboard, "scheduleLayoutAnimation").mockImplementation(() => {});
  // iOS reports a view under a native header at the top of the screen, so the
  // window's own height is what the keyboard is compared with.
  jest
    .spyOn(Dimensions, "get")
    .mockReturnValue({ width: 440, height: 956, scale: 3, fontScale: 1 });

  render(
    <KeyboardLift inset={34}>
      <Text>composer</Text>
    </KeyboardLift>,
  );
  const pad = () =>
    screen.UNSAFE_getAllByType(View)[0]!.props.style.paddingBottom as number;
  const keyboardAt = (screenY: number) =>
    act(() => {
      listeners.keyboardWillChangeFrame!({ endCoordinates: { screenY } });
    });

  keyboardAt(600);
  expect(pad()).toBe(956 - 600 - 34);
  // Put away: the keyboard's top is below the screen.
  keyboardAt(956);
  expect(pad()).toBe(0);
});
