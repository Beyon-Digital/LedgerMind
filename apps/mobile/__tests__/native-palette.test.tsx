import React from "react";
import { render } from "@testing-library/react-native";
import {
  Badge,
  Button,
  NSwitch,
  Segmented,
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
      <NSwitch value onValueChange={() => {}} />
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
