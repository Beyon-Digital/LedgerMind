import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";

import { SignInButton } from "../src/components/sign-in-button";

const mount = (props: Partial<React.ComponentProps<typeof SignInButton>>) => {
  const onPress = jest.fn();
  render(
    <ThemeProvider>
      <SignInButton label="Continue with SSO" onPress={onPress} {...props} />
    </ThemeProvider>,
  );
  return onPress;
};

it("starts sign-in", () => {
  const onPress = mount({});
  fireEvent.press(screen.getByRole("button", { name: "Continue with SSO" }));
  expect(onPress).toHaveBeenCalledTimes(1);
});

it("cannot be pressed again while sign-in is opening", () => {
  const onPress = mount({ loading: true });
  const button = screen.getByRole("button", { name: "Continue with SSO" });
  expect(button.props.accessibilityState).toMatchObject({
    busy: true,
    disabled: true,
  });
  fireEvent.press(button);
  expect(onPress).not.toHaveBeenCalled();
});
