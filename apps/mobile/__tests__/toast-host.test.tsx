import React from "react";
import { AccessibilityInfo } from "react-native";
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import {
  fireGestureHandler,
  getByGestureTestId,
} from "react-native-gesture-handler/jest-utils";
import type { ReactTestInstance } from "react-test-renderer";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { ThemeProvider, ToastHost, toast } from "@finops/ui-native";

const metrics = {
  frame: { x: 0, y: 0, width: 375, height: 812 },
  insets: { top: 0, left: 0, right: 0, bottom: 0 },
};

const mount = () =>
  render(
    <SafeAreaProvider initialMetrics={metrics}>
      <ThemeProvider>
        <ToastHost />
      </ThemeProvider>
    </SafeAreaProvider>,
  );

beforeEach(() => {
  jest.useFakeTimers();
  jest.spyOn(AccessibilityInfo, "announceForAccessibility");
});
afterEach(() => {
  act(() => toast.clear());
  jest.useRealTimers();
  jest.restoreAllMocks();
});

describe("ToastHost", () => {
  it("shows a success message and announces it politely", () => {
    mount();
    act(() => {
      toast.success("Draft saved");
    });
    expect(screen.getByText("Draft saved")).toBeTruthy();
    expect(AccessibilityInfo.announceForAccessibility).toHaveBeenCalledWith(
      "Draft saved",
    );
    let node: ReactTestInstance | null = screen.getByText("Draft saved");
    while (node && !node.props.accessibilityLiveRegion) node = node.parent;
    expect(node?.props.accessibilityLiveRegion).toBe("polite");
  });

  it("goes away on its own", () => {
    mount();
    act(() => {
      toast.info("Run stopped");
    });
    expect(screen.getByText("Run stopped")).toBeTruthy();
    act(() => {
      jest.advanceTimersByTime(4000);
    });
    expect(screen.queryByText("Run stopped")).toBeNull();
  });

  it("replaces the toast on screen when a new one arrives", () => {
    mount();
    act(() => {
      toast.success("First");
    });
    act(() => {
      toast.success("Second");
    });
    expect(screen.queryByText("First")).toBeNull();
    expect(screen.getByText("Second")).toBeTruthy();
  });

  it("runs its one action and then dismisses", () => {
    const onPress = jest.fn();
    mount();
    act(() => {
      toast.success("Approved", { action: { label: "Undo", onPress } });
    });
    fireEvent.press(screen.getByText("Undo"));
    expect(onPress).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Approved")).toBeNull();
  });

  it("dismisses on a swipe, and springs back from a short drag", () => {
    mount();
    act(() => {
      toast.success("Swipe me");
    });
    const pan = () => getByGestureTestId("toast-pan");
    fireGestureHandler(pan(), [
      { translationX: 0 },
      { translationX: 20, velocityX: 0 },
      { translationX: 20, velocityX: 0 },
    ]);
    act(() => {
      jest.advanceTimersByTime(300);
    });
    expect(screen.getByText("Swipe me")).toBeTruthy();
    fireGestureHandler(pan(), [
      { translationX: 0 },
      { translationX: 140, velocityX: 900 },
      { translationX: 140, velocityX: 900 },
    ]);
    act(() => {
      jest.advanceTimersByTime(300);
    });
    expect(screen.queryByText("Swipe me")).toBeNull();
  });
});
