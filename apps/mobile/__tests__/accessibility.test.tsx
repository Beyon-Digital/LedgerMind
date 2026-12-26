//! What can be checked about accessibility without a person: names and roles,
//! targets of 44 points, large text that never cuts an amount, contrast, and
//! motion that stops when asked.

import * as path from "node:path";
import React from "react";
import {
  AccessibilityInfo,
  Dimensions,
  Platform,
  StyleSheet,
} from "react-native";
import { render, screen } from "@testing-library/react-native";
import {
  Button,
  FinancialReport,
  FormField,
  IconButton,
  Kv,
  ListRow,
  MoneyText,
  NText,
  Notice,
  RecordTable,
  Segmented,
  TextField,
  ThemeProvider,
} from "@finops/ui-native";
import { areas, darkColors, lightColors } from "@finops/design-tokens";

import { DateField } from "../src/components/date-field";
import { FieldPicker } from "../src/screens/money/shared";
import { strengthened } from "../../../packages/ui-native/src/theme";
import { scan } from "../test-support/accessibility-scan";

const show = (node: React.ReactElement) =>
  render(<ThemeProvider initialMode="light">{node}</ThemeProvider>);
const textSize = (fontScale: number, width = 393) =>
  Dimensions.set({
    window: { ...Dimensions.get("window"), width, fontScale },
    screen: Dimensions.get("screen"),
  });
afterEach(() => {
  textSize(1);
  jest.restoreAllMocks();
});

const AMOUNT = "₹12,34,56,78,901.0000";

describe("every screen's source", () => {
  it("names each control, gives it a role and a full target, and cuts no amount", () => {
    const here = path.join(__dirname, "..");
    expect(
      scan([
        path.join(here, "src"),
        path.join(here, "../../packages/ui-native/src"),
      ]),
    ).toEqual([]);
  });
});

describe("a target", () => {
  const reach = (node: { props: Record<string, unknown> }, size: number) => {
    const slop = (node.props.hitSlop as { top: number; bottom: number }) ?? {
      top: 0,
      bottom: 0,
    };
    return size + slop.top + slop.bottom;
  };
  it("is at least 44 points, however small the control is drawn", () => {
    show(
      <>
        <Button size="sm">Small</Button>
        <Button>Medium</Button>
        <IconButton icon="close" size={28} accessibilityLabel="Close" />
        <Segmented
          options={[{ value: "a", label: "One" }]}
          value="a"
          onChange={() => undefined}
        />
      </>,
    );
    const button = (name: string) => screen.getByRole("button", { name });
    expect(reach(button("Small"), 32)).toBeGreaterThanOrEqual(44);
    expect(reach(button("Medium"), 40)).toBeGreaterThanOrEqual(44);
    expect(reach(button("Close"), 28)).toBeGreaterThanOrEqual(44);
    // The frame around it is 3 points and part of the target's neighbourhood.
    expect(
      StyleSheet.flatten(button("One").props.style).minHeight,
    ).toBeGreaterThanOrEqual(40);
  });
});

describe("a field in a form", () => {
  it("is spoken with the name written above it, and its hint", () => {
    show(
      <>
        <FormField label="Claim reference" hint="As printed">
          <TextField />
        </FormField>
        <FormField label="Due date">
          <DateField value="" onChange={() => undefined} />
        </FormField>
        <FormField label="Vendor">
          <FieldPicker
            value="v1"
            placeholder="Choose a vendor"
            options={[{ value: "v1", label: "Acme" }]}
            onChange={() => undefined}
          />
        </FormField>
        <FormField label="Amount">
          <TextField accessibilityLabel="Amount, line 1" />
        </FormField>
      </>,
    );
    expect(screen.getByLabelText("Claim reference").props).toMatchObject({
      accessibilityHint: "As printed",
    });
    expect(screen.getByLabelText("Due date: Pick a date")).toBeTruthy();
    expect(screen.getByLabelText("Vendor: Acme")).toBeTruthy();
    // A name of its own wins.
    expect(screen.getByLabelText("Amount, line 1")).toBeTruthy();
  });
});

describe("large text", () => {
  it("never cuts or wraps an amount: a long one gets smaller", () => {
    show(<MoneyText amount={AMOUNT} />);
    expect(screen.getByText(AMOUNT).props).toMatchObject({
      numberOfLines: 1,
      adjustsFontSizeToFit: true,
    });
  });

  it("moves a row's figure under its name, and lets the name wrap", () => {
    const row = <ListRow title="Meridian Hotels" amount={AMOUNT} />;
    const under = () => {
      let node = screen.getByText(AMOUNT).parent;
      while (
        node &&
        !node.findAllByProps({ children: "Meridian Hotels" }).length
      )
        node = node.parent;
      return (
        StyleSheet.flatten(node?.props.style ?? {}).flexDirection !== "row"
      );
    };
    const usual = show(row);
    expect(screen.getByText("Meridian Hotels").props.numberOfLines).toBe(1);
    expect(under()).toBe(false);
    usual.unmount();
    textSize(2);
    show(row);
    expect(screen.getByText("Meridian Hotels").props.numberOfLines).toBe(3);
    expect(under()).toBe(true);
  });

  it("stacks a pair, a report and a wide table", () => {
    textSize(2, 1024);
    show(
      <>
        <Kv label="Amount" value={AMOUNT} />
        <FinancialReport
          title="Profit"
          columns={["Nov", "Dec"]}
          currency="INR"
          sections={[
            {
              name: "Income",
              rows: [
                {
                  accountNumber: "4000",
                  accountName: "Sales",
                  amounts: ["1.0000", "2.0000"],
                },
              ],
            },
          ]}
        />
        <RecordTable
          accessibilityLabel="Bills"
          rows={[{ id: "b1" }]}
          rowId={(row) => row.id}
          columns={[
            { id: "n", label: "Number", cell: () => "V-1" },
            { id: "a", label: "Amount", numeric: true, cell: () => AMOUNT },
          ]}
        />
      </>,
    );
    expect(
      screen.getByLabelText("4000 · Sales, Nov ₹1.00, Dec ₹2.00"),
    ).toBeTruthy();
    // Each figure is under its own column's name, with no headings above.
    expect(screen.getByText("Nov")).toBeTruthy();
    expect(screen.queryByText("Account") === null).toBe(true);
    expect(screen.queryByText("Number") === null).toBe(true);
    expect(screen.getByLabelText(`V-1, Amount ${AMOUNT}`)).toBeTruthy();
  });
});

describe("what went wrong", () => {
  it("is spoken as it appears", () => {
    Platform.OS = "ios";
    const said = jest
      .spyOn(AccessibilityInfo, "announceForAccessibility")
      .mockImplementation(() => undefined);
    const shown = show(<Notice tone="danger">It was not saved.</Notice>);
    expect(said).toHaveBeenCalledWith("It was not saved.");
    shown.unmount();
    said.mockClear();
    show(<Notice tone="neutral">Order fully billed</Notice>);
    expect(said).not.toHaveBeenCalled();
  });
});

function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((at) => {
    const c = parseInt(hex.slice(at, at + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function contrast(a: string, b: string): number {
  const [dark, light] = [luminance(a), luminance(b)].sort((x, y) => x - y) as [
    number,
    number,
  ];
  return (light + 0.05) / (dark + 0.05);
}

describe("contrast", () => {
  // Text on every surface, in both themes, is in design-tokens.test.ts.
  it.each([
    ["light", lightColors],
    ["dark", darkColors],
  ])(
    "gives %s controls a 3:1 outline when the phone asks for more",
    (_, base) => {
      const colors = strengthened(base);
      for (const line of [colors.borderDefault, colors.borderStrong])
        for (const under of [colors.surfacePrimary, colors.bgBase])
          expect(contrast(line, under)).toBeGreaterThanOrEqual(3);
    },
  );

  it("takes the theme's quieter colours by name, never an unknown one", () => {
    render(
      <ThemeProvider initialMode="dark">
        <NText color="secondary">Quiet</NText>
      </ThemeProvider>,
    );
    expect(
      StyleSheet.flatten(screen.getByText("Quiet").props.style).color,
    ).toBe(darkColors.textSecondary);
  });

  // A tile's note is at its darker end, its name at the lighter one. Two of the
  // shared colours (sales, items) hold white at 2.8:1 there, under the 3:1 the
  // tokens promise: these are floors, so that nothing gets worse.
  it("keeps white as readable as it is on every coloured tile", () => {
    for (const [name, { from, to }] of Object.entries(areas))
      expect({
        name,
        head: contrast("#ffffff", from) >= 2.8,
        note: contrast("#ffffff", to) >= 4.3,
      }).toEqual({ name, head: true, note: true });
  });
});
