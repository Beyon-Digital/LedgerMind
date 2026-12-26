import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Pagination, PaginationLoadMore } from "./pagination";

describe("Pagination", () => {
  it("is a named navigation with Previous and Next, worked by click and keyboard", async () => {
    const user = userEvent.setup();
    const onPrevious = vi.fn();
    const onNext = vi.fn();
    render(<Pagination hasPrevious hasNext onPrevious={onPrevious} onNext={onNext} />);
    const nav = screen.getByRole("navigation", { name: "Pagination" });
    expect(nav).toHaveAttribute("data-slot", "pagination");
    const previous = within(nav).getByRole("button", { name: "Previous" });
    const next = within(nav).getByRole("button", { name: "Next" });
    await user.click(next);
    expect(onNext).toHaveBeenCalledTimes(1);
    await user.tab({ shift: true });
    expect(previous).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onPrevious).toHaveBeenCalledTimes(1);
    await user.tab();
    expect(next).toHaveFocus();
    await user.keyboard(" ");
    expect(onNext).toHaveBeenCalledTimes(2);
  });

  it("marks a direction with nowhere to go unavailable, keeps it focusable, and ignores it", async () => {
    const user = userEvent.setup();
    const onPrevious = vi.fn();
    const onNext = vi.fn();
    render(<Pagination hasPrevious={false} hasNext onPrevious={onPrevious} onNext={onNext} />);
    const previous = screen.getByRole("button", { name: "Previous" });
    const next = screen.getByRole("button", { name: "Next" });
    expect(previous).toHaveAttribute("aria-disabled", "true");
    expect(next).not.toHaveAttribute("aria-disabled");
    await user.click(previous);
    previous.focus();
    expect(previous).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onPrevious).not.toHaveBeenCalled();
  });

  it("keeps focus on Next when the last page arrives", async () => {
    const user = userEvent.setup();
    const onNext = vi.fn();
    const { rerender } = render(
      <Pagination hasPrevious hasNext onPrevious={() => {}} onNext={onNext} />,
    );
    const next = screen.getByRole("button", { name: "Next" });
    await user.click(next);
    rerender(<Pagination hasPrevious hasNext={false} onPrevious={() => {}} onNext={onNext} />);
    expect(next).toHaveFocus();
    expect(next).toHaveAttribute("aria-disabled", "true");
    await user.keyboard("{Enter}");
    expect(onNext).toHaveBeenCalledTimes(1);
  });

  it("is busy and answers neither way while a page is fetched", async () => {
    const user = userEvent.setup();
    const onPrevious = vi.fn();
    const onNext = vi.fn();
    render(<Pagination hasPrevious hasNext pending onPrevious={onPrevious} onNext={onNext} />);
    expect(screen.getByRole("navigation")).toHaveAttribute("aria-busy", "true");
    await user.click(screen.getByRole("button", { name: "Previous" }));
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(onPrevious).not.toHaveBeenCalled();
    expect(onNext).not.toHaveBeenCalled();
  });

  it("takes its own name, button labels and a range between the buttons", () => {
    render(
      <Pagination
        aria-label="Invoice pages"
        hasPrevious
        hasNext
        onPrevious={() => {}}
        onNext={() => {}}
        previousLabel="Newer"
        nextLabel="Older"
      >
        51 to 100
      </Pagination>,
    );
    const nav = screen.getByRole("navigation", { name: "Invoice pages" });
    expect(within(nav).getByRole("button", { name: "Newer" })).toBeInTheDocument();
    expect(within(nav).getByRole("button", { name: "Older" })).toBeInTheDocument();
    expect(within(nav).getByText("51 to 100").className).toContain("tabular-nums");
  });
});

describe("PaginationLoadMore", () => {
  it("adds rows on click and from the keyboard", async () => {
    const user = userEvent.setup();
    const onLoadMore = vi.fn();
    render(<PaginationLoadMore hasMore onLoadMore={onLoadMore} />);
    const button = screen.getByRole("button", { name: "Load more" });
    await user.click(button);
    expect(onLoadMore).toHaveBeenCalledTimes(1);
    await user.keyboard("{Enter}");
    expect(onLoadMore).toHaveBeenCalledTimes(2);
  });

  it("is busy, keeps its label and ignores presses while rows are fetched", async () => {
    const user = userEvent.setup();
    const onLoadMore = vi.fn();
    render(<PaginationLoadMore hasMore pending onLoadMore={onLoadMore} label="Load more bills" />);
    const button = screen.getByRole("button", { name: "Load more bills" });
    expect(button).toHaveAttribute("aria-busy", "true");
    await user.click(button);
    expect(onLoadMore).not.toHaveBeenCalled();
  });

  it("renders nothing when there is no more", () => {
    const { container } = render(<PaginationLoadMore hasMore={false} onLoadMore={() => {}} />);
    expect(container).toBeEmptyDOMElement();
  });
});
