import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { StyleSheet } from "react-native";
import { ThemeProvider } from "@finops/ui-native";

import { AuditScreen } from "../src/screens/audit/AuditScreen";

jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/workbench", () => ({
  fmtDateTime: (v: string) => v,
  getCommandReceipt: jest.fn().mockResolvedValue(null),
  listApprovals: jest.fn().mockResolvedValue([]),
  listCommandAudit: jest.fn().mockResolvedValue([]),
  listCommandEffects: jest.fn().mockResolvedValue([]),
  listControlFindings: jest.fn().mockResolvedValue([]),
  listDeadLetters: jest.fn().mockResolvedValue([]),
  listPolicyDecisions: jest.fn().mockResolvedValue([]),
  listWorkItems: jest.fn().mockResolvedValue([]),
  pick: () => "",
  shortId: (v: string) => v,
  statusTone: () => "neutral",
  titleCase: (v: string) => v,
}));

/** Requirement 9.1: the selected filter is told apart by more than colour,
 * since the shared palette's selected fill is the same surface-2 as the rest. */
describe("Audit filter tabs", () => {
  it("marks the selected tab with a tab role, selected state and an outline", () => {
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false, gcTime: 0 } },
    });
    render(
      <QueryClientProvider client={client}>
        <ThemeProvider initialMode="light">
          <AuditScreen />
        </ThemeProvider>
      </QueryClientProvider>,
    );
    const tabs = screen.getAllByRole("tab");
    expect(tabs).toHaveLength(6);
    const outline = (el: (typeof tabs)[number]) =>
      StyleSheet.flatten(el.props.style).borderColor;
    expect(tabs[0]?.props.accessibilityState).toMatchObject({ selected: true });
    expect(tabs[1]?.props.accessibilityState).toMatchObject({
      selected: false,
    });
    expect(outline(tabs[0] as (typeof tabs)[number])).toBe("#9a4526");
    expect(outline(tabs[1] as (typeof tabs)[number])).toBe("transparent");

    fireEvent.press(tabs[1] as (typeof tabs)[number]);
    const after = screen.getAllByRole("tab");
    expect(after[1]?.props.accessibilityState).toMatchObject({
      selected: true,
    });
    expect(outline(after[1] as (typeof tabs)[number])).toBe("#9a4526");
    expect(outline(after[0] as (typeof tabs)[number])).toBe("transparent");
    client.clear();
  });
});
