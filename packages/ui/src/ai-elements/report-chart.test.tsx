import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { niceTicks, ReportChart, type ReportChartData } from "./report-chart";

const bar = (over: Partial<ReportChartData> = {}): ReportChartData => ({
  kind: "bar",
  labels: ["Jan", "Feb", "Mar"],
  series: [{ name: "Revenue", values: ["1200.0000", "900.5000", "300.0000"] }],
  currency: "INR",
  ...over,
});

const marks = (container: HTMLElement, kind: string) =>
  container.querySelectorAll(`[data-mark="${kind}"]`);

const noNaN = (container: HTMLElement) => {
  expect(container.innerHTML).not.toMatch(/NaN|Infinity/);
};

describe("ReportChart", () => {
  it("draws one bar per value with an accessible name", () => {
    const { container } = render(<ReportChart title="Revenue by month" chart={bar()} />);
    const image = screen.getByRole("img", { name: /Revenue by month/ });
    expect(image.tagName.toLowerCase()).toBe("svg");
    expect(image).toHaveAccessibleName(/Bar chart with 3 points/);
    expect(image).toHaveAccessibleName(/from ₹300\.00 to ₹1,200\.00/);
    expect(marks(container, "bar")).toHaveLength(3);
    noNaN(container);
  });

  it("draws a line per series with a point for each value", () => {
    const { container } = render(
      <ReportChart
        title="Cash"
        chart={bar({
          kind: "line",
          series: [
            { name: "In", values: ["10.0000", "20.0000", "15.0000"] },
            { name: "Out", values: ["5.0000", "8.0000", "9.0000"] },
          ],
        })}
      />,
    );
    expect(
      screen.getByRole("img", { name: /Line chart with 3 points and 2 series/ }),
    ).toBeVisible();
    expect(marks(container, "line")).toHaveLength(2);
    expect(marks(container, "point")).toHaveLength(6);
    noNaN(container);
  });

  it("draws a pie slice per positive value and lists each in a legend", () => {
    const { container } = render(
      <ReportChart
        title="Spend"
        chart={bar({
          kind: "pie",
          labels: ["Rent", "Travel", "Refund", "Food"],
          series: [{ name: "Spend", values: ["500.0000", "250.0000", "-20.0000", "250.0000"] }],
        })}
      />,
    );
    expect(marks(container, "slice")).toHaveLength(3);
    expect(screen.getByRole("img", { name: /Pie chart with 3 slices/ })).toBeVisible();
    const legend = container.querySelectorAll("li");
    expect(legend).toHaveLength(3);
    expect(legend[0]).toHaveTextContent("Rent");
    expect(legend[0]).toHaveTextContent("50%");
    noNaN(container);
  });

  it("draws one whole circle for a single slice", () => {
    const { container } = render(
      <ReportChart
        title="One"
        chart={bar({ kind: "pie", labels: ["All"], series: [{ name: "S", values: ["9.0000"] }] })}
      />,
    );
    expect(marks(container, "slice")).toHaveLength(1);
    expect(container.querySelector("circle[data-mark='slice']")).not.toBeNull();
    noNaN(container);
  });

  it("folds slices beyond eight into Other", () => {
    const labels = Array.from({ length: 12 }, (_, i) => `L${i}`);
    const { container } = render(
      <ReportChart
        title="Many"
        chart={bar({
          kind: "pie",
          labels,
          series: [{ name: "S", values: labels.map((_, i) => `${i + 1}.0000`) }],
        })}
      />,
    );
    expect(marks(container, "slice")).toHaveLength(8);
    expect(screen.getByText("Other")).toBeVisible();
  });

  it("says there is no data instead of drawing an empty chart", () => {
    const { container } = render(
      <ReportChart
        title="Nothing"
        chart={bar({ labels: [], series: [{ name: "R", values: [] }] })}
      />,
    );
    expect(screen.getByRole("img", { name: /no data/ })).toHaveTextContent("No data");
    expect(container.querySelector("svg")).toBeNull();
    const zeroPie = render(
      <ReportChart
        title="Zero pie"
        chart={bar({
          kind: "pie",
          series: [{ name: "S", values: ["0.0000", "0.0000", "0.0000"] }],
        })}
      />,
    );
    expect(zeroPie.container.querySelector("svg")).toBeNull();
  });

  it("draws a single point without NaN", () => {
    for (const kind of ["bar", "line"] as const) {
      const { container } = render(
        <ReportChart
          title="One point"
          chart={bar({ kind, labels: ["Jan"], series: [{ name: "R", values: ["42.0000"] }] })}
        />,
      );
      expect(marks(container, kind === "bar" ? "bar" : "point")).toHaveLength(1);
      noNaN(container);
    }
  });

  it("draws all-zero values on a flat axis without NaN", () => {
    const { container } = render(
      <ReportChart
        title="Zeros"
        chart={bar({ series: [{ name: "R", values: ["0.0000", "0.0000", "0.0000"] }] })}
      />,
    );
    expect(marks(container, "bar")).toHaveLength(3);
    noNaN(container);
    expect(niceTicks(0, 0).every(Number.isFinite)).toBe(true);
  });

  it("puts negative bars below the zero line", () => {
    const { container } = render(
      <ReportChart
        title="Net"
        chart={bar({ series: [{ name: "Net", values: ["100.0000", "-50.0000", "0.0000"] }] })}
      />,
    );
    const rects = Array.from(marks(container, "bar")).map((r) => ({
      y: Number(r.getAttribute("y")),
      h: Number(r.getAttribute("height")),
    }));
    const [up, down, flat] = rects as [
      (typeof rects)[number],
      (typeof rects)[number],
      (typeof rects)[number],
    ];
    expect(up.y + up.h).toBeCloseTo(down.y, 5);
    expect(down.h).toBeGreaterThan(0);
    expect(flat.h).toBe(0);
    expect(screen.getByRole("img")).toHaveAccessibleName(/from -₹50\.00 to ₹100\.00/);
    noNaN(container);
  });

  it("formats with the currency's grouping, and plainly without one", () => {
    render(
      <ReportChart
        title="Big"
        chart={bar({ series: [{ name: "R", values: ["1234567.5000", "1.0000", "2.0000"] }] })}
      />,
    );
    const table = screen.getByRole("table", { hidden: true });
    expect(within(table).getByText("₹12,34,567.50")).toBeInTheDocument();
  });

  it("formats without a currency symbol when there is none", () => {
    render(
      <ReportChart
        title="Counts"
        chart={bar({
          currency: null,
          series: [{ name: "N", values: ["1200.0000", "3.0000", "0.0000"] }],
        })}
      />,
    );
    const table = screen.getByRole("table", { hidden: true });
    expect(within(table).getByText("1,200")).toBeInTheDocument();
    expect(table.textContent).not.toMatch(/₹|\$/);
  });

  it("shows a legend only when there is more than one series", () => {
    const one = render(<ReportChart title="A" chart={bar()} />);
    expect(one.container.querySelector("[data-slot='report-chart-legend']")).toBeNull();
    one.unmount();
    const { container } = render(
      <ReportChart
        title="B"
        chart={bar({
          series: [
            { name: "Revenue", values: ["1.0000", "2.0000", "3.0000"] },
            { name: "Cost", values: ["1.0000", "1.0000", "1.0000"] },
          ],
        })}
      />,
    );
    const legend = container.querySelector("[data-slot='report-chart-legend']") as HTMLElement;
    expect(legend).toHaveTextContent("Revenue");
    expect(legend).toHaveTextContent("Cost");
  });

  it("draws at most four series", () => {
    const series = Array.from({ length: 6 }, (_, i) => ({
      name: `S${i}`,
      values: ["1.0000", "2.0000", "3.0000"],
    }));
    const { container } = render(<ReportChart title="Six" chart={bar({ series })} />);
    expect(marks(container, "bar")).toHaveLength(12);
    expect(container.querySelectorAll("[data-slot='report-chart-legend'] li")).toHaveLength(4);
  });

  it("keeps the data in a visually hidden table", () => {
    render(<ReportChart title="Revenue by month" chart={bar()} />);
    const table = screen.getByRole("table", { hidden: true });
    expect(table).toHaveClass("sr-only");
    expect(within(table).getAllByRole("row", { hidden: true })).toHaveLength(4);
  });
});
