import React from "react";
import { AccessibilityInfo, StyleSheet, Text } from "react-native";
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { PressableScale, ThemeProvider } from "@finops/ui-native";

afterEach(() => jest.restoreAllMocks());

const flat = (testID: string) =>
  StyleSheet.flatten(screen.getByTestId(testID).props.style) as Record<
    string,
    unknown
  >;

const mount = (scale?: "control" | "row") =>
  render(
    <ThemeProvider>
      <PressableScale
        testID="tile"
        scale={scale}
        onPress={() => {}}
        style={{ opacity: 1 }}
      >
        <Text>Tile</Text>
      </PressableScale>
    </ThemeProvider>,
  );

describe("PressableScale", () => {
  it("dips a control to 0.96 and settles back to 1", () => {
    mount();
    fireEvent(screen.getByTestId("tile"), "pressIn");
    expect(flat("tile").transform).toEqual([{ scale: 0.96 }]);
    fireEvent(screen.getByTestId("tile"), "pressOut");
    expect(flat("tile").transform).toEqual([{ scale: 1 }]);
  });

  it("dips a wide row only to 0.99", () => {
    mount("row");
    fireEvent(screen.getByTestId("tile"), "pressIn");
    expect(flat("tile").transform).toEqual([{ scale: 0.99 }]);
  });

  it("only changes opacity, and never scales, once the system asks for reduced motion", () => {
    let change: (value: boolean) => void = () => {};
    jest
      .spyOn(AccessibilityInfo, "addEventListener")
      .mockImplementation((name, listener) => {
        // The theme listens too, for stronger contrast.
        if ((name as string) === "reduceMotionChanged")
          change = listener as unknown as (value: boolean) => void;
        return { remove: () => {} } as never;
      });
    mount();
    act(() => change(true));
    fireEvent(screen.getByTestId("tile"), "pressIn");
    expect(flat("tile").transform).toBeUndefined();
    expect(flat("tile").opacity).toBeLessThan(1);
    fireEvent(screen.getByTestId("tile"), "pressOut");
    expect(flat("tile").opacity).toBe(1);
    // Turning it off again brings the dip back.
    act(() => change(false));
    fireEvent(screen.getByTestId("tile"), "pressIn");
    expect(flat("tile").transform).toEqual([{ scale: 0.96 }]);
  });

  it("still calls onPress", () => {
    const onPress = jest.fn();
    render(
      <ThemeProvider>
        <PressableScale onPress={onPress}>
          <Text>Go</Text>
        </PressableScale>
      </ThemeProvider>,
    );
    fireEvent.press(screen.getByText("Go"));
    expect(onPress).toHaveBeenCalledTimes(1);
  });
});
