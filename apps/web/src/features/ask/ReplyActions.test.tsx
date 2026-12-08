import { useState } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { FeedbackRating, MessageFeedback } from "../../lib/copilot-api";
import { Thread, type ReplyActionsConfig } from "./Thread";
import type { ThreadEntry } from "./thread-model";

type Answer = Extract<ThreadEntry, { kind: "assistant" }>;

const answer = (over: Partial<Answer> = {}): ThreadEntry => ({
  kind: "assistant",
  id: "m-2",
  text: "Two invoices are **overdue**.",
  state: "complete",
  steps: [],
  sources: [],
  messageId: "m-2",
  runId: "run-1",
  ...over,
});

let writeText: ReturnType<typeof vi.fn>;

/** `userEvent.setup()` installs its own clipboard; this replaces it with a spy. */
function setupUser() {
  const user = userEvent.setup();
  writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  return user;
}

/** Holds the ratings the way the panel does: the saved rating comes back down as a prop. */
function Harness({
  entries,
  onRate,
  onRetry,
  busy = false,
  initial = {},
}: {
  entries: ThreadEntry[];
  onRate?: (id: string, rating: FeedbackRating | null, comment?: string) => Promise<void>;
  onRetry?: (runId: string) => void;
  busy?: boolean;
  initial?: Record<string, MessageFeedback>;
}) {
  const [feedback, setFeedback] = useState(initial);
  const actions: ReplyActionsConfig = {
    title: "Overdue invoices",
    conversationId: "c-1",
    feedback,
    onRetry,
    ...(onRate
      ? {
          onRate: async (id, rating, comment) => {
            await onRate(id, rating, comment);
            setFeedback((previous) => {
              const next = { ...previous };
              if (rating) next[id] = { rating, comment: comment ?? null };
              else delete next[id];
              return next;
            });
          },
        }
      : {}),
  };
  return <Thread busy={busy} entries={entries} actions={actions} />;
}

beforeEach(() => {
  Object.defineProperty(navigator, "share", { configurable: true, value: undefined });
});
afterEach(cleanup);

describe("the row of actions under an answer", () => {
  it("is drawn under finished answers only, not under the person, the system, a stream or a failure", () => {
    render(
      <Harness
        entries={[
          { kind: "system", id: "s-1", text: "Started automatically" },
          { kind: "user", id: "u-1", text: "Who owes me?", files: [], referenced: "" },
          answer({ id: "a-streaming", state: "streaming", messageId: undefined }),
          answer({ id: "a-failed", state: "failed", text: "It failed." }),
          answer({ id: "a-stopped", state: "stopped", text: "Stopped." }),
          answer({ id: "a-empty", text: "" }),
          answer(),
        ]}
        onRate={vi.fn()}
      />,
    );
    expect(screen.getAllByRole("group", { name: "Reply actions" })).toHaveLength(1);
    const row = screen.getByRole("group", { name: "Reply actions" });
    expect(row.closest("article")).toHaveAccessibleName("Assistant message, complete");
    for (const name of ["Copy reply", "Good reply", "Bad reply", "Share reply"])
      expect(screen.getByRole("button", { name })).toHaveAttribute("title", name);
  });

  it("copies the answer as the markdown it was written in, and says Copied on the icon", async () => {
    const user = setupUser();
    render(<Harness entries={[answer()]} />);
    await user.click(screen.getByRole("button", { name: "Copy reply" }));
    expect(writeText).toHaveBeenCalledWith("Two invoices are **overdue**.");
    expect(await screen.findByRole("button", { name: "Copied" })).toBeVisible();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("fails to copy quietly", async () => {
    const user = setupUser();
    writeText.mockRejectedValue(new Error("denied"));
    render(<Harness entries={[answer()]} />);
    await user.click(screen.getByRole("button", { name: "Copy reply" }));
    await waitFor(() => expect(writeText).toHaveBeenCalled());
    expect(screen.getByRole("button", { name: "Copy reply" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Copied" })).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("offers no rating buttons when the host has no way to save one", () => {
    render(<Harness entries={[answer()]} />);
    expect(screen.queryByRole("button", { name: "Good reply" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Bad reply" })).not.toBeInTheDocument();
  });

  it("keeps rating off until the answer is a stored message", () => {
    render(<Harness entries={[answer({ messageId: undefined })]} onRate={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Good reply" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Bad reply" })).toBeDisabled();
  });
});

describe("rating", () => {
  it("presses a thumbs up at once, before the server answers, and sends no comment", async () => {
    const user = setupUser();
    let save!: () => void;
    const onRate = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          save = resolve;
        }),
    );
    render(<Harness entries={[answer()]} onRate={onRate} />);
    const up = screen.getByRole("button", { name: "Good reply" });
    expect(up).toHaveAttribute("aria-pressed", "false");
    await user.click(up);
    expect(up).toHaveAttribute("aria-pressed", "true");
    expect(onRate).toHaveBeenCalledWith("m-2", "up", undefined);
    save();
    await waitFor(() => expect(up).toHaveAttribute("aria-pressed", "true"));
  });

  it("fills the pressed icon, so the state is not colour alone", async () => {
    const user = setupUser();
    render(<Harness entries={[answer()]} onRate={vi.fn().mockResolvedValue(undefined)} />);
    const up = screen.getByRole("button", { name: "Good reply" });
    expect(up.querySelector("svg")).not.toHaveClass("fill-current");
    await user.click(up);
    await waitFor(() => expect(up.querySelector("svg")).toHaveClass("fill-current"));
  });

  it("starts from the rating the server saved, and clears it on a second press", async () => {
    const user = setupUser();
    const onRate = vi.fn().mockResolvedValue(undefined);
    render(
      <Harness
        entries={[answer()]}
        onRate={onRate}
        initial={{ "m-2": { rating: "up", comment: null } }}
      />,
    );
    const up = screen.getByRole("button", { name: "Good reply" });
    expect(up).toHaveAttribute("aria-pressed", "true");
    await user.click(up);
    expect(onRate).toHaveBeenCalledWith("m-2", null, undefined);
    await waitFor(() => expect(up).toHaveAttribute("aria-pressed", "false"));
  });

  it("asks for a comment on a thumbs down, and sends it with the rating", async () => {
    const user = setupUser();
    const onRate = vi.fn().mockResolvedValue(undefined);
    render(<Harness entries={[answer()]} onRate={onRate} />);
    await user.click(screen.getByRole("button", { name: "Bad reply" }));
    expect(onRate).not.toHaveBeenCalled();
    const field = await screen.findByRole("textbox", { name: "What went wrong?" });
    expect(field).toHaveAttribute("maxlength", "1000");
    await user.type(field, "  The total is wrong ");
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(onRate).toHaveBeenCalledWith("m-2", "down", "The total is wrong");
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Bad reply" })).toHaveAttribute(
        "aria-pressed",
        "true",
      ),
    );
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });

  it("sends a thumbs down with no comment when none is written", async () => {
    const user = setupUser();
    const onRate = vi.fn().mockResolvedValue(undefined);
    render(<Harness entries={[answer()]} onRate={onRate} />);
    await user.click(screen.getByRole("button", { name: "Bad reply" }));
    await user.click(await screen.findByRole("button", { name: "Send" }));
    expect(onRate).toHaveBeenCalledWith("m-2", "down", undefined);
  });

  it("saves nothing if the comment box is closed with Escape", async () => {
    const user = setupUser();
    const onRate = vi.fn().mockResolvedValue(undefined);
    render(<Harness entries={[answer()]} onRate={onRate} />);
    await user.click(screen.getByRole("button", { name: "Bad reply" }));
    await screen.findByRole("textbox", { name: "What went wrong?" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("textbox")).not.toBeInTheDocument());
    expect(onRate).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Bad reply" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
  });

  it("clears a thumbs down on a second press, without asking again", async () => {
    const user = setupUser();
    const onRate = vi.fn().mockResolvedValue(undefined);
    render(
      <Harness
        entries={[answer()]}
        onRate={onRate}
        initial={{ "m-2": { rating: "down", comment: "Wrong" } }}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Bad reply" }));
    expect(onRate).toHaveBeenCalledWith("m-2", null, undefined);
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });

  it("puts the button back and says so when the rating could not be saved", async () => {
    const user = setupUser();
    const onRate = vi.fn().mockRejectedValue(new Error("server"));
    render(<Harness entries={[answer()]} onRate={onRate} />);
    const up = screen.getByRole("button", { name: "Good reply" });
    await user.click(up);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't save your rating.");
    expect(up).toHaveAttribute("aria-pressed", "false");
    // The next press starts clean.
    onRate.mockResolvedValue(undefined);
    await user.click(up);
    await waitFor(() => expect(up).toHaveAttribute("aria-pressed", "true"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("says so when a rating could not be cleared, and keeps it", async () => {
    const user = setupUser();
    const onRate = vi.fn().mockRejectedValue(new Error("server"));
    render(
      <Harness
        entries={[answer()]}
        onRate={onRate}
        initial={{ "m-2": { rating: "up", comment: null } }}
      />,
    );
    const up = screen.getByRole("button", { name: "Good reply" });
    await user.click(up);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't clear your rating.");
    expect(up).toHaveAttribute("aria-pressed", "true");
  });
});

describe("sharing", () => {
  it("hands the answer to the device's share sheet when there is one", async () => {
    const user = setupUser();
    const share = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "share", { configurable: true, value: share });
    render(<Harness entries={[answer()]} />);
    await user.click(screen.getByRole("button", { name: "Share reply" }));
    expect(share).toHaveBeenCalledWith({
      title: "Overdue invoices",
      text: "Two invoices are **overdue**.",
    });
    expect(writeText).not.toHaveBeenCalled();
  });

  it("copies the answer with the conversation's link when there is no share sheet", async () => {
    const user = setupUser();
    render(<Harness entries={[answer()]} />);
    await user.click(screen.getByRole("button", { name: "Share reply" }));
    expect(writeText).toHaveBeenCalledWith(
      `Two invoices are **overdue**.\n\n${window.location.origin}/app/ask?conversation=c-1`,
    );
    expect(await screen.findByRole("button", { name: "Copied" })).toBeVisible();
    // Only the share icon changed; Copy is still Copy.
    expect(screen.getByRole("button", { name: "Copy reply" })).toBeVisible();
  });

  it("copies when the share sheet fails, but not when the person closes it", async () => {
    const user = setupUser();
    const share = vi.fn().mockRejectedValueOnce(new Error("no handler"));
    Object.defineProperty(navigator, "share", { configurable: true, value: share });
    render(<Harness entries={[answer()]} />);
    await user.click(screen.getByRole("button", { name: "Share reply" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledOnce());

    writeText.mockClear();
    share.mockRejectedValueOnce(new DOMException("closed", "AbortError"));
    await user.click(screen.getByRole("button", { name: /Share reply|Copied/ }));
    await waitFor(() => expect(share).toHaveBeenCalledTimes(2));
    expect(writeText).not.toHaveBeenCalled();
  });
});

describe("retry", () => {
  const entries = [
    { kind: "user", id: "u-1", text: "Who owes me?", files: [], referenced: "" } as ThreadEntry,
    answer({ id: "m-2", messageId: "m-2", runId: "run-1" }),
    { kind: "user", id: "u-3", text: "And bills?", files: [], referenced: "" } as ThreadEntry,
    answer({ id: "m-4", messageId: "m-4", runId: "run-2", text: "Three bills." }),
  ];

  it("is offered on the last answer only, and starts that answer's run again", async () => {
    const user = setupUser();
    const onRetry = vi.fn();
    render(<Harness entries={entries} onRetry={onRetry} />);
    expect(screen.getAllByRole("group", { name: "Reply actions" })).toHaveLength(2);
    const retry = screen.getAllByRole("button", { name: "Retry" });
    expect(retry).toHaveLength(1);
    expect(retry[0]!.closest("[data-slot='reply-actions']")!.closest("article")).toHaveTextContent(
      "Three bills.",
    );
    await user.click(retry[0]!);
    expect(onRetry).toHaveBeenCalledWith("run-2");
  });

  it("is not offered while a run is going", () => {
    render(<Harness entries={entries} onRetry={vi.fn()} busy />);
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });

  it.each(["failed", "stopped"] as const)(
    "is the way forward when the last answer %s, and gone once another follows",
    async (state) => {
      const user = setupUser();
      const onRetry = vi.fn();
      const ended = answer({ id: "m-4", state, text: "It ended.", runId: "run-4" });
      const { rerender } = render(
        <Harness entries={[...entries.slice(0, 3), ended]} onRetry={onRetry} />,
      );
      const retry = screen.getByRole("button", { name: "Retry" });
      // An icon button: named for a screen reader and on hover, with no text.
      expect(retry).toHaveAttribute("title", "Retry");
      expect(retry.textContent).toBe("");
      expect(retry.closest("article")).toHaveTextContent("It ended.");
      await user.click(retry);
      expect(onRetry).toHaveBeenCalledWith("run-4");

      rerender(<Harness entries={[ended, answer({ id: "m-5" })]} onRetry={onRetry} />);
      expect(screen.getAllByRole("button", { name: "Retry" })).toHaveLength(1);
      const first = screen.getByText("It ended.").closest("article")!;
      expect(within(first).queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
    },
  );

  it("keeps the latest answer's actions in view and leaves earlier ones to hover", () => {
    render(<Harness entries={entries} />);
    const [earlier, latest] = screen.getAllByRole("group", { name: "Reply actions" });
    expect(latest).toHaveAttribute("data-latest");
    expect(earlier).not.toHaveAttribute("data-latest");
  });

  it("is not offered when the host cannot retry, or the answer has no run", () => {
    const { rerender } = render(<Harness entries={entries} />);
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
    rerender(<Harness entries={[answer({ runId: undefined })]} onRetry={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });
});

describe("credits under an answer", () => {
  it("says what the run used, quietly", () => {
    render(<Harness entries={[answer({ credits: "1.250000" })]} />);
    expect(screen.getByText("1.25 credits")).toBeVisible();
  });

  it("says nothing when the run used none or the server did not say", () => {
    render(
      <Harness
        entries={[
          answer({ id: "a-1", messageId: "a-1", credits: "0.000000" }),
          answer({ id: "a-2", messageId: "a-2" }),
        ]}
      />,
    );
    expect(screen.queryByText(/credit/)).not.toBeInTheDocument();
  });
});
