//! What a control needs to be usable by everybody: a name from the field it
//! sits in, a target of at least 44 points, and a layout that makes room when
//! the person has made text large.

import React, { createContext, useContext } from "react";
import {
  StyleSheet,
  View,
  useWindowDimensions,
  type Insets,
  type StyleProp,
  type ViewStyle,
} from "react-native";

/** The least a finger should have to hit (Apple HIG; WCAG 2.5.5). */
export const TARGET = 44;

/** Text this much larger than usual no longer fits beside other text. */
const LARGE = 1.35;

/** The person's text size is large enough that rows stack instead of sitting
 * side by side. */
export function useLargeText(): boolean {
  return useWindowDimensions().fontScale >= LARGE;
}

/** The touch area a control needs outside its own edges to reach 44 points. */
export function slopFor(height: number, width = TARGET): Insets | undefined {
  const reach = (size: number) => Math.max(0, (TARGET - size) / 2);
  const [y, x] = [reach(height), reach(width)];
  return y || x ? { top: y, bottom: y, left: x, right: x } : undefined;
}

const FieldName = createContext<{ label: string; hint?: string } | null>(null);

/** Names the control inside it, so a screen reader says what the label shows. */
export const FieldNameProvider = FieldName.Provider;

/** The name of the field this control is in, when it was given none itself. */
export const useFieldName = () => useContext(FieldName);

/** Words with something at their end: a figure, a status, a button. Large text
 * puts it under the words, where neither takes the other's room. */
export function Beside({
  children,
  end,
  align = "flex-start",
  style,
}: {
  children: React.ReactNode;
  end?: React.ReactNode;
  /** How the two sit against each other when they are side by side. */
  align?: "flex-start" | "center" | "baseline";
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const large = useLargeText();
  return (
    <View
      style={[
        styles.beside,
        large ? styles.under : { flexDirection: "row", alignItems: align },
        style,
      ]}
    >
      <View style={large ? null : styles.words}>{children}</View>
      {end ? (
        <View style={large ? styles.endUnder : styles.end}>{end}</View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  beside: { flex: 1, minWidth: 0, gap: 12 },
  under: { flexDirection: "column", gap: 6 },
  words: { flex: 1, minWidth: 0, gap: 2 },
  end: { alignItems: "flex-end", gap: 4, flexShrink: 1 },
  endUnder: { alignItems: "flex-start", gap: 4 },
});
