import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import * as Haptics from "expo-haptics";
import {
  Button,
  CompletionHero,
  CopilotApprovalCard,
  CopilotToolCard,
  ThemeProvider,
} from "@finops/ui-native";

afterEach(() => jest.clearAllMocks());

const mark = () =>
  screen.queryByTestId("success-mark", { includeHiddenElements: true });

describe("CompletionHero", () => {
  it("names what finished, offers one next action, and taps once", () => {
    const onPress = jest.fn();
    render(
      <ThemeProvider>
        <CompletionHero
          title="Bill approved"
          detail="On the books. Approval is not payment."
          primaryAction={<Button onPress={onPress}>Go to payments</Button>}
        />
      </ThemeProvider>,
    );
    expect(screen.getByText("Bill approved")).toBeTruthy();
    expect(
      screen.getByText("On the books. Approval is not payment."),
    ).toBeTruthy();
    expect(mark()).toBeTruthy();
    expect(Haptics.notificationAsync).toHaveBeenCalledTimes(1);
    expect(Haptics.notificationAsync).toHaveBeenCalledWith("success");
    fireEvent.press(screen.getByText("Go to payments"));
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("can stay silent when the caller already tapped", () => {
    render(
      <ThemeProvider>
        <CompletionHero title="Done" haptics={false} />
      </ThemeProvider>,
    );
    expect(Haptics.notificationAsync).not.toHaveBeenCalled();
  });
});

describe("CopilotApprovalCard decided state", () => {
  const card = (decided?: "approved" | "rejected") => (
    <ThemeProvider>
      <CopilotApprovalCard title="Proposed write" decided={decided} />
    </ThemeProvider>
  );

  it("waits with its actions and no mark", () => {
    render(card());
    expect(screen.getByText("Approval required")).toBeTruthy();
    expect(screen.getByText("Approve")).toBeTruthy();
    expect(mark()).toBeNull();
  });

  it("morphs to a drawn check and one outcome line when approved", () => {
    render(card("approved"));
    expect(screen.getByText("Approved")).toBeTruthy();
    expect(screen.getByText(/You approved this/)).toBeTruthy();
    expect(screen.queryByText("Reject")).toBeNull();
    expect(mark()).toBeTruthy();
  });

  it("settles to a quiet cross, with no check, when rejected", () => {
    render(card("rejected"));
    expect(screen.getByText("Rejected")).toBeTruthy();
    expect(screen.getByText(/Nothing was changed/)).toBeTruthy();
    expect(mark()).toBeNull();
  });
});

describe("CopilotToolCard", () => {
  it("shows a check only once the tool is done", () => {
    const { rerender } = render(
      <ThemeProvider>
        <CopilotToolCard
          name="list_invoices"
          status={{ label: "Running", tone: "info" }}
        />
      </ThemeProvider>,
    );
    expect(mark()).toBeNull();
    rerender(
      <ThemeProvider>
        <CopilotToolCard
          name="list_invoices"
          status={{ label: "Done", tone: "success" }}
        />
      </ThemeProvider>,
    );
    expect(mark()).toBeTruthy();
    expect(screen.getByText("Done")).toBeTruthy();
  });
});
