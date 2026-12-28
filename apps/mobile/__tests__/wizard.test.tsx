import React from "react";
import { Alert } from "react-native";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { NText } from "@finops/ui-native";

import {
  Choices,
  Wizard,
  WizardReview,
  type WizardProps,
} from "../src/components/wizard";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockBack = jest.fn();
jest.mock("expo-router", () => {
  const { View } = jest.requireActual("react-native");
  return {
    useRouter: () => ({ back: mockBack, canGoBack: () => true }),
    Stack: {
      Screen: ({
        options,
      }: {
        options: {
          headerLeft?: () => React.ReactNode;
          headerRight?: () => React.ReactNode;
        };
      }) => (
        <View testID="header">
          {options.headerLeft?.()}
          {options.headerRight?.()}
        </View>
      ),
    },
  };
});

afterEach(stopQueries);

const steps: WizardProps["steps"] = [
  { key: "who", title: "Who is it from?", content: <NText>vendor</NText> },
  {
    key: "note",
    title: "Anything to add?",
    content: <NText>note</NText>,
    optional: true,
  },
  { key: "check", title: "All correct?", content: <NText>summary</NText> },
];
const mount = (props: Partial<WizardProps> = {}) =>
  mountScreen(
    <Wizard
      title="New bill"
      steps={steps}
      finish={{ label: "Save bill", onPress: jest.fn() }}
      {...props}
    />,
  );
const at = (n: number) =>
  expect(screen.getByRole("progressbar").props.accessibilityValue.text).toBe(
    `Step ${n} of 3`,
  );

it("asks one question at a time and finishes at the last", async () => {
  const save = jest.fn();
  mount({ finish: { label: "Save bill", onPress: save } });
  at(1);
  expect(screen.queryByText("note")).toBeNull();
  // Nothing to go back to: the platform's own Back leaves.
  expect(screen.queryByLabelText("Back")).toBeNull();

  fireEvent.press(screen.getByText("Continue"));
  expect(await screen.findByText("Anything to add?")).toBeTruthy();
  fireEvent.press(screen.getByText("Skip"));
  at(3);
  fireEvent.press(screen.getByText("Save bill"));
  expect(save).toHaveBeenCalledTimes(1);

  fireEvent.press(screen.getByLabelText("Back"));
  at(2);
});

it("cannot go on until the step is answered", () => {
  mount({ steps: [{ ...steps[0]!, ready: false }, ...steps.slice(1)] });
  fireEvent.press(screen.getByText("Continue"));
  at(1);
});

it("stays, and says why, when the step cannot be left", async () => {
  const onNext = jest.fn().mockRejectedValueOnce(new Error("no"));
  mount({ onNext, error: "The date is outside the period." });
  fireEvent.press(screen.getByText("Continue"));
  await waitFor(() => expect(onNext).toHaveBeenCalledWith("who"));
  at(1);
  expect(screen.getByText("The date is outside the period.")).toBeTruthy();
  fireEvent.press(await screen.findByText("Continue"));
  await waitFor(() => at(2));
});

it("holds everything while something is being sent", () => {
  const save = jest.fn();
  mount({
    step: "check",
    pending: true,
    finish: { label: "Save bill", onPress: save },
  });
  fireEvent.press(screen.getByLabelText("Back"));
  at(3);
  expect(save).not.toHaveBeenCalled();
});

it("goes to the first step when the one shown has gone", () => {
  mount({ step: "missing" });
  at(1);
});

/** A screen that decides the step, as one with a review does. */
function Reviewed({ steps: own }: { steps: WizardProps["steps"] }) {
  const [step, setStep] = React.useState("check");
  return (
    <>
      <NText onPress={() => setStep("who")}>change who</NText>
      <Wizard
        title="New bill"
        steps={own}
        step={step}
        onStep={setStep}
        finish={{ label: "Save bill", onPress: jest.fn() }}
      />
    </>
  );
}

it("goes straight back to the review after one answer is changed", () => {
  mountScreen(<Reviewed steps={steps} />);
  fireEvent.press(screen.getByText("change who"));
  at(1);
  fireEvent.press(screen.getByText("Done"));
  at(3);
  // Back from the review is one step, and then on is one step too.
  fireEvent.press(screen.getByLabelText("Back"));
  at(2);
  expect(screen.getByText("Continue")).toBeTruthy();
});

it("stops on the way at a step the change left unanswered", () => {
  mountScreen(
    <Reviewed steps={[steps[0]!, { ...steps[1]!, ready: false }, steps[2]!]} />,
  );
  fireEvent.press(screen.getByText("change who"));
  fireEvent.press(screen.getByText("Done"));
  at(2);
});

it("closes from a later step, after asking", () => {
  const asks = jest.spyOn(Alert, "alert").mockImplementation(() => {});
  mount({ step: "note" });
  fireEvent.press(screen.getByLabelText("Close"));
  expect(mockBack).not.toHaveBeenCalled();
  asks.mock.calls[0]![2]!.find((b) => b.text === "Leave")!.onPress!();
  expect(mockBack).toHaveBeenCalledTimes(1);
});

it("shows every answer and goes back to the one pressed", () => {
  const edit = jest.fn();
  mountScreen(
    <WizardReview
      onEdit={edit}
      groups={[
        {
          step: "who",
          title: "Vendor",
          rows: [
            { label: "Name", value: "Zed Traders" },
            { label: "GSTIN", value: "" },
          ],
        },
        { step: "note", title: "Note", rows: [{ label: "Note", value: null }] },
      ]}
    />,
  );
  expect(screen.queryByText("GSTIN")).toBeNull();
  expect(screen.getByText("Not filled in")).toBeTruthy();
  fireEvent.press(screen.getByLabelText(/^Vendor\. Name: Zed Traders\./));
  expect(edit).toHaveBeenCalledWith("who");
});

it("marks the chosen answer", () => {
  const change = jest.fn();
  mountScreen(
    <Choices
      value="a"
      onChange={change}
      options={[
        { value: "a", label: "Goods" },
        { value: "b", label: "Services" },
      ]}
    />,
  );
  expect(
    screen.getByRole("button", { name: "Goods" }).props.accessibilityState
      .selected,
  ).toBe(true);
  fireEvent.press(screen.getByText("Services"));
  expect(change).toHaveBeenCalledWith("b");
});
