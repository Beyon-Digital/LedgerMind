import React from "react";
import { render, screen } from "@testing-library/react-native";
import { StyleSheet } from "react-native";
import type { ReactTestInstance } from "react-test-renderer";
import {
  darkColors,
  lightColors,
  type SemanticColors,
} from "@finops/design-tokens";
import {
  Badge,
  Button,
  Switch,
  Segmented,
  Step,
  ThemeProvider,
  type ThemeMode,
} from "@finops/ui-native";

/** Requirement 9.1: the shared components paint with the specification's
 * palette in both themes. The snapshots hold the colours each one resolves to
 * (terracotta accent, warm neutrals, danger and success only). */

function Specimen(): React.JSX.Element {
  return (
    <>
      <Button onPress={() => {}}>Save</Button>
      <Button variant="secondary" onPress={() => {}}>
        Cancel
      </Button>
      <Button variant="danger" onPress={() => {}}>
        Delete
      </Button>
      <Badge tone="accent">Selected</Badge>
      <Badge tone="neutral">Draft</Badge>
      <Badge tone="success">Paid</Badge>
      <Badge tone="warning">Needs review</Badge>
      <Badge tone="danger">Overdue</Badge>
      <Badge tone="info">Held</Badge>
      <Switch checked accessibilityLabel="On" />
      <Segmented<"a" | "b">
        value="a"
        onChange={() => {}}
        options={[
          { value: "a", label: "Alpha" },
          { value: "b", label: "Beta" },
        ]}
      />
    </>
  );
}

describe.each<ThemeMode>(["light", "dark"])("%s theme", (mode) => {
  it("renders the shared components in the specification's palette", () => {
    const view = render(
      <ThemeProvider initialMode={mode}>
        <Specimen />
      </ThemeProvider>,
    );
    expect(view.toJSON()).toMatchSnapshot();
  });
});

function luminance(hex: string): number {
  const channel = (i: number) => {
    const c = parseInt(hex.slice(1 + i * 2, 3 + i * 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(0) + 0.7152 * channel(1) + 0.0722 * channel(2);
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [
    number,
    number,
  ];
  return (hi + 0.05) / (lo + 0.05);
}

const palettes: Array<[ThemeMode, SemanticColors]> = [
  ["light", lightColors],
  ["dark", darkColors],
];

describe.each(palettes)("%s theme state cues", (mode, colors) => {
  it.each([true, false])(
    "keeps the switch (on=%s) track and thumb at 3:1 or better",
    (on) => {
      render(
        <ThemeProvider initialMode={mode}>
          <Switch checked={on} accessibilityLabel="Specimen" />
        </ThemeProvider>,
      );
      const track = screen.getByTestId("switch-track");
      const style = StyleSheet.flatten(track.props.style);
      const outline = style.borderColor as string;
      const fill = style.backgroundColor as string;
      const thumb = screen.getByTestId("switch-thumb");
      const thumbColor = StyleSheet.flatten(thumb.props.style)
        .backgroundColor as string;
      // The track's edge against the page, and the thumb against the track.
      expect(contrast(outline, colors.bgBase)).toBeGreaterThanOrEqual(3);
      expect(contrast(thumbColor, fill)).toBeGreaterThanOrEqual(3);
      expect(style.borderWidth).toBe(2);
    },
  );

  it("outlines the current step so it differs from a pending one by more than the digit colour", () => {
    render(
      <ThemeProvider initialMode={mode}>
        <Step index={2} title="Review" state="current" />
        <Step index={3} title="File" state="todo" />
      </ThemeProvider>,
    );
    const ringOf = (label: string) => {
      const row = screen.getByLabelText(label);
      return StyleSheet.flatten(
        (row.children[0] as ReactTestInstance).props.style,
      );
    };
    expect(ringOf("Step 2, Review, current").borderColor).toBe(
      colors.accentStrong,
    );
    expect(ringOf("Step 3, File, to do").borderColor).toBe("transparent");
  });
});
