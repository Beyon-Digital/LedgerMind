import { render, screen } from "@testing-library/react";
import { describe, it, expect, vi, beforeAll } from "vitest";
import { FinancialChart } from "@/components/shared/FinancialChart";

// recharts uses ResizeObserver and SVG rendering which are not available in jsdom.
// We mock ResizeObserver and stub ResponsiveContainer so charts render predictably.
beforeAll(() => {
  global.ResizeObserver = vi.fn().mockImplementation(() => ({
    observe: vi.fn(),
    unobserve: vi.fn(),
    disconnect: vi.fn(),
  }));
});

vi.mock("recharts", async () => {
  const actual = await vi.importActual<typeof import("recharts")>("recharts");
  return {
    ...actual,
    ResponsiveContainer: ({ children }: { children: React.ReactNode }) => (
      <div data-testid="responsive-container">{children}</div>
    ),
  };
});

const sampleData = [
  { month: "Jan", revenue: 45000, expenses: 32000 },
  { month: "Feb", revenue: 52000, expenses: 34000 },
];

const yKeys = [
  { key: "revenue", color: "#10b981", label: "Revenue" },
  { key: "expenses", color: "#ef4444", label: "Expenses" },
];

describe("FinancialChart", () => {
  it("renders without crashing for bar type", () => {
    const { container } = render(
      <FinancialChart type="bar" data={sampleData} xKey="month" yKeys={yKeys} />,
    );
    expect(container).toBeTruthy();
  });

  it("renders without crashing for line type", () => {
    const { container } = render(
      <FinancialChart type="line" data={sampleData} xKey="month" yKeys={yKeys} />,
    );
    expect(container).toBeTruthy();
  });

  it("renders without crashing for area type", () => {
    const { container } = render(
      <FinancialChart type="area" data={sampleData} xKey="month" yKeys={yKeys} />,
    );
    expect(container).toBeTruthy();
  });

  it("renders the responsive container wrapper", () => {
    render(
      <FinancialChart type="bar" data={sampleData} xKey="month" yKeys={yKeys} />,
    );
    expect(screen.getByTestId("responsive-container")).toBeInTheDocument();
  });
});
