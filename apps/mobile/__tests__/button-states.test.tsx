import React from "react";
import { StyleSheet } from "react-native";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Button, ThemeProvider } from "@finops/ui-native";

const mount = (props: Partial<React.ComponentProps<typeof Button>> = {}) =>
  render(
    <ThemeProvider>
      <Button onPress={props.onPress ?? (() => {})} {...props}>
        Approve
      </Button>
    </ThemeProvider>,
  );

describe("Button states", () => {
  it("shows a drawn check instead of the label once it has succeeded", () => {
    mount({ succeeded: true });
    expect(
      screen.getByTestId("success-mark", { includeHiddenElements: true }),
    ).toBeTruthy();
    expect(screen.queryByText("Approve")).toBeNull();
    // The name stays for assistive technology, and says it is done.
    expect(screen.getByLabelText("Approve, done")).toBeTruthy();
  });

  it("ignores presses while the check shows, then returns to the label", () => {
    const onPress = jest.fn();
    const view = mount({ succeeded: true, onPress });
    fireEvent.press(screen.getByRole("button"));
    expect(onPress).not.toHaveBeenCalled();
    view.rerender(
      <ThemeProvider>
        <Button onPress={onPress}>Approve</Button>
      </ThemeProvider>,
    );
    expect(screen.getByText("Approve")).toBeTruthy();
    expect(
      screen.queryByTestId("success-mark", { includeHiddenElements: true }),
    ).toBeNull();
    fireEvent.press(screen.getByText("Approve"));
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("holds the resting width while loading, and says it is busy", () => {
    const view = mount();
    fireEvent(screen.getByRole("button"), "layout", {
      nativeEvent: { layout: { x: 0, y: 0, width: 132, height: 40 } },
    });
    view.rerender(
      <ThemeProvider>
        <Button onPress={() => {}} loading>
          Approve
        </Button>
      </ThemeProvider>,
    );
    const button = screen.getByRole("button");
    expect(StyleSheet.flatten(button.props.style).minWidth).toBe(132);
    expect(button.props.accessibilityState).toMatchObject({ busy: true });
    expect(screen.queryByText("Approve")).toBeNull();
  });

  it("gives the danger button a pressed colour that differs from its rest colour", () => {
    render(
      <ThemeProvider>
        <Button variant="danger" onPress={() => {}}>
          Reject
        </Button>
      </ThemeProvider>,
    );
    const rest = StyleSheet.flatten(
      screen.getByRole("button").props.style,
    ).backgroundColor;
    fireEvent(screen.getByRole("button"), "pressIn");
    const pressed = StyleSheet.flatten(
      screen.getByRole("button").props.style,
    ).backgroundColor;
    expect(pressed).not.toBe(rest);
  });
});
