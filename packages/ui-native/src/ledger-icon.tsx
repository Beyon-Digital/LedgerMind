//! LedgerMind's own icons on the phone: two tones of one colour, and the tile
//! that puts one in white on its area's colour.

import React, { useId, useState } from "react";
import { StyleSheet, View, type ColorValue } from "react-native";
import Svg, { Defs, LinearGradient, Rect, Stop } from "react-native-svg";
import { areas, type AreaName } from "@finops/design-tokens";
import type { IconName, LedgerGlyphName } from "@finops/icons";

import { NIcon } from "./atoms";

/** One of our icons, by an app icon name or one only the drawings have. */
export function LedgerIcon({
  name,
  size = 22,
  color,
}: {
  name: IconName | LedgerGlyphName;
  size?: number;
  color?: ColorValue;
}): React.JSX.Element {
  return (
    <NIcon
      name={name as IconName}
      size={size}
      color={color === undefined ? undefined : String(color)}
    />
  );
}

/** A gradient that fills its parent; the parent clips it to its shape. */
export function AreaFill({ area }: { area: AreaName }): React.JSX.Element {
  const id = useId().replace(/:/g, "");
  const { from, to } = areas[area];
  // Percentages are taken once: a tile that grows later, as its words arrive,
  // would leave white words on nothing.
  const [size, setSize] = useState<{ width: number; height: number }>();
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      pointerEvents="none"
      onLayout={({ nativeEvent: { layout } }) =>
        setSize((was) =>
          was?.width === layout.width && was.height === layout.height
            ? was
            : { width: layout.width, height: layout.height },
        )
      }
      style={StyleSheet.absoluteFill}
    >
      <Svg
        // Drawn anew at each size: iOS keeps the first drawing otherwise.
        key={size ? `${size.width}x${size.height}` : "first"}
        width={size?.width ?? "100%"}
        height={size?.height ?? "100%"}
      >
        <Defs>
          <LinearGradient id={id} x1="0" y1="0" x2="1" y2="1">
            <Stop offset="0" stopColor={from} />
            <Stop offset="1" stopColor={to} />
          </LinearGradient>
        </Defs>
        <Rect width="100%" height="100%" fill={`url(#${id})`} />
      </Svg>
    </View>
  );
}

/** A white icon on its area's colour. Decorative: its label names it. */
export function AreaTile({
  name,
  area,
  size = 64,
}: {
  name: IconName;
  area: AreaName;
  size?: number;
}): React.JSX.Element {
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[
        styles.tile,
        { width: size, height: size, borderRadius: size * 0.32 },
      ]}
    >
      <AreaFill area={area} />
      <LedgerIcon name={name} size={size * 0.56} color="#ffffff" />
    </View>
  );
}

const styles = StyleSheet.create({
  tile: { alignItems: "center", justifyContent: "center", overflow: "hidden" },
});
