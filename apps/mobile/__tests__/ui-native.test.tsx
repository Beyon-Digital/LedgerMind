import React from "react";
import { render, screen, fireEvent } from "@testing-library/react-native";
import {
  Button,
  DataCard,
  ListRow,
  MetricCard,
  NText,
  NavItem,
  Segmented,
  ThemeProvider,
  EmptyState,
} from "@finops/ui-native";

const tree = (ui: React.ReactElement) =>
  render(<ThemeProvider>{ui}</ThemeProvider>);

describe("ui-native atoms/molecules", () => {
  it("renders text variants", () => {
    tree(<NText variant="heading">Hello</NText>);
    expect(screen.getByText("Hello")).toBeTruthy();
  });

  it("fires Button onPress", () => {
    const onPress = jest.fn();
    tree(<Button onPress={onPress}>Save</Button>);
    fireEvent.press(screen.getByText("Save"));
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("shows a spinner instead of label while loading", () => {
    tree(
      <Button loading onPress={() => {}}>
        Save
      </Button>,
    );
    expect(screen.queryByText("Save")).toBeNull();
    expect(screen.getByRole("button")).toBeTruthy();
  });

  it("renders a MetricCard label + value", () => {
    tree(
      <MetricCard label="Net cash" value="1200.5000" footer="Balance sheet" />,
    );
    expect(screen.getByText("Net cash")).toBeTruthy();
    expect(screen.getByText("1200.5000")).toBeTruthy();
  });

  it("renders ListRow title/subtitle/status", () => {
    tree(
      <ListRow
        title="Operating cash"
        subtitle="1000 · ASSET"
        status={{ label: "Active", tone: "success" }}
        amount="500.0000"
      />,
    );
    expect(screen.getByText("Operating cash")).toBeTruthy();
    expect(screen.getByText("1000 · ASSET")).toBeTruthy();
    expect(screen.getByText("Active")).toBeTruthy();
    expect(screen.getByText("500.0000")).toBeTruthy();
  });

  it("switches Segmented selection on press", () => {
    const onChange = jest.fn();
    tree(
      <Segmented<"a" | "b">
        value="a"
        onChange={onChange}
        options={[
          { value: "a", label: "Alpha" },
          { value: "b", label: "Beta" },
        ]}
      />,
    );
    fireEvent.press(screen.getByText("Beta"));
    expect(onChange).toHaveBeenCalledWith("b");
  });

  it("renders NavItem active state", () => {
    tree(
      <NavItem
        item={{ id: "overview", label: "Overview", icon: "home" }}
        active
      />,
    );
    const row = screen.getByText("Overview");
    expect(row).toBeTruthy();
  });

  it("DataCard shows the empty state when children are absent", () => {
    tree(
      <DataCard
        title="Documents"
        empty={{ title: "Vault empty", body: "Upload a file." }}
      >
        {[]}
      </DataCard>,
    );
    expect(screen.getByText("Vault empty")).toBeTruthy();
  });

  it("DataCard shows error + retry", () => {
    const onRetry = jest.fn();
    tree(
      <DataCard title="T" error={{ message: "Boom" }} onRetry={onRetry}>
        {[]}
      </DataCard>,
    );
    expect(screen.getByText("Boom")).toBeTruthy();
    fireEvent.press(screen.getByText("Try again"));
    expect(onRetry).toHaveBeenCalled();
  });

  it("EmptyState renders title + body", () => {
    tree(<EmptyState title="Nothing yet" body="Come back later." />);
    expect(screen.getByText("Nothing yet")).toBeTruthy();
    expect(screen.getByText("Come back later.")).toBeTruthy();
  });
});
