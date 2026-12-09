//! Keeps a fixed layout above the keyboard.

import React, { useEffect, useRef, useState } from "react";
import {
  Dimensions,
  Keyboard,
  Platform,
  View,
  type KeyboardEvent,
} from "react-native";

/** Pads its bottom by how far the keyboard covers it. For a box that runs to
 * the bottom of the window, as every screen's content does.
 *
 * Not React Native's `KeyboardAvoidingView`, and no measuring on iOS: a view
 * under a native header is reported as starting at the top of the screen, so
 * anything worked out from its position says nothing is covered. */
export function KeyboardLift({
  inset = 0,
  children,
}: {
  /** Bottom padding the content already has, such as the safe area. */
  inset?: number;
  children: React.ReactNode;
}): React.JSX.Element {
  const box = useRef<View>(null);
  const [lift, setLift] = useState(0);
  useEffect(() => {
    const raise = (bottom: number, event: KeyboardEvent) => {
      // Move with the keyboard, on its own curve.
      Keyboard.scheduleLayoutAnimation(event);
      setLift(Math.max(0, bottom - event.endCoordinates.screenY - inset));
    };
    if (Platform.OS === "ios") {
      // Also fires on the way out, with the keyboard below the window.
      const moved = Keyboard.addListener("keyboardWillChangeFrame", (event) =>
        raise(Dimensions.get("window").height, event),
      );
      return () => moved.remove();
    }
    // Android has no "will" events, and edge to edge it never resizes itself.
    const shown = Keyboard.addListener("keyboardDidShow", (event) => {
      box.current?.measureInWindow((_x, y, _width, height) =>
        raise(y + height, event),
      );
    });
    const hidden = Keyboard.addListener("keyboardDidHide", () => setLift(0));
    return () => {
      shown.remove();
      hidden.remove();
    };
  }, [inset]);
  return (
    <View
      ref={box}
      collapsable={false}
      style={{ flex: 1, paddingBottom: lift }}
    >
      {children}
    </View>
  );
}
