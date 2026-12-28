//! Stand-ins for `@expo/ui` under Jest: the same words, roles and callbacks in
//! plain React Native, so a screen test sees what a person would.

import React from "react";
import {
  Pressable,
  ScrollView,
  Switch as RNSwitch,
  Text as RNText,
  TextInput as RNTextInput,
  View,
} from "react-native";

// A stand-in takes whatever the real component takes.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Props = Record<string, any>;

const Pass = ({ children }: Props) => <View>{children}</View>;

export const Host = Pass;
export const Group = Pass;
export const HStack = Pass;
export const VStack = Pass;
export const NavigationStack = Pass;
export const Image = () => null;
export const Toolbar = Object.assign((props: Props) => Pass(props), {
  Content: Pass,
});
export const ToolbarItem = Pass;
export const Column = Pass;
export const Row = Pass;
export const RNHostView = Pass;
export const Spacer = () => <View />;
export const Icon = () => <View />;
export const ScrollViewNative = Pass;
export { ScrollViewNative as ScrollView };

export const Text = ({ children, testID }: Props) => (
  <RNText testID={testID}>{children}</RNText>
);

/** The title and the search field a list asks for with modifiers. */
export const List = ({ children, testID, modifiers = [] }: Props) => {
  const title = modifiers.find((m: Props) => m.title)?.title;
  const search = modifiers.find((m: Props) => m.prompt);
  return (
    <ScrollView testID={testID}>
      {title ? <RNText accessibilityRole="header">{title}</RNText> : null}
      {search ? (
        <RNTextInput
          accessibilityLabel={search.prompt}
          onChangeText={search.onChange}
        />
      ) : null}
      {children}
    </ScrollView>
  );
};

const words = (node: React.ReactNode, testID?: string) =>
  typeof node === "string" ? <RNText testID={testID}>{node}</RNText> : node;

export const ListItem = ({
  children,
  onPress,
  supportingText,
  trailing,
  leading,
  testID,
}: Props) => (
  <Pressable
    accessibilityRole={onPress ? "button" : undefined}
    onPress={onPress}
    testID={testID}
  >
    {leading}
    {words(children)}
    {words(supportingText)}
    {trailing}
  </Pressable>
);

export const FieldGroup = Object.assign(Pass, {
  Section: ({ title, children }: Props) => (
    <View>
      {title ? <RNText accessibilityRole="header">{title}</RNText> : null}
      {children}
    </View>
  ),
});

export const Button = ({
  label,
  children,
  onPress,
  disabled,
  testID,
}: Props) => (
  <Pressable
    accessibilityRole="button"
    accessibilityLabel={label}
    accessibilityState={{ disabled: !!disabled }}
    disabled={disabled}
    onPress={onPress}
    testID={testID}
  >
    {label ? <RNText>{label}</RNText> : children}
  </Pressable>
);

export const Switch = ({ label, value, onValueChange, disabled }: Props) => (
  <View>
    {label ? <RNText>{label}</RNText> : null}
    <RNSwitch
      accessibilityLabel={label}
      value={value}
      onValueChange={onValueChange}
      disabled={disabled}
    />
  </View>
);

/** Read by `Picker` for its label and value; draws nothing itself. */
const PickerItem: React.FC<Props> = () => null;
export const Picker = Object.assign(
  ({ children, selectedValue, onValueChange, enabled = true }: Props) => (
    <View>
      {React.Children.map(children, (child: React.ReactElement<Props>) => (
        <Pressable
          key={child.props.value}
          accessibilityRole="button"
          accessibilityState={{
            selected: child.props.value === selectedValue,
            disabled: !enabled,
          }}
          disabled={!enabled}
          onPress={() => onValueChange(child.props.value)}
        >
          <RNText>{child.props.label}</RNText>
        </Pressable>
      ))}
    </View>
  ),
  { Item: PickerItem },
);

/** The accessibility escape stands for dragging the sheet away. */
export const BottomSheet = ({
  isPresented,
  children,
  onIsPresentedChange,
}: Props) =>
  isPresented ? (
    <View onAccessibilityEscape={() => onIsPresentedChange?.(false)}>
      {children}
    </View>
  ) : null;

export const useNativeState = <T,>(initial: T) =>
  React.useRef({ value: initial }).current;

export const TextInput = ({
  defaultValue,
  onChangeText,
  placeholder,
}: Props) => (
  <RNTextInput
    defaultValue={defaultValue}
    onChangeText={onChangeText}
    placeholder={placeholder}
  />
);

export const SegmentedControl = ({
  values,
  selectedIndex,
  onChange,
}: Props) => (
  <View>
    {values.map((label: string, index: number) => (
      <Pressable
        key={label}
        accessibilityRole="tab"
        accessibilityState={{ selected: index === selectedIndex }}
        onPress={() =>
          onChange({ nativeEvent: { selectedSegmentIndex: index } })
        }
      >
        <RNText>{label}</RNText>
      </Pressable>
    ))}
  </View>
);

export const monospacedDigit = () => ({});
export const fixedSize = () => ({});
export const scrollContentBackground = () => ({});
export const refreshable = () => ({});
export const tint = () => ({});
export const navigationTitle = (title: string) => ({ title });
export const searchable = (_text: unknown, options: Props) => options;
export const accessibilityAddTraits = () => ({});
export const contentShape = () => ({});
export const disabled = () => ({});
export const font = () => ({});
export const foregroundStyle = () => ({});
export const listRowBackground = () => ({});
export const navigationBarTitleDisplayMode = () => ({});
export const presentationBackground = () => ({});
export const presentationDetents = () => ({});
export const presentationDragIndicator = () => ({});
export const shapes = { rectangle: () => ({}) };
