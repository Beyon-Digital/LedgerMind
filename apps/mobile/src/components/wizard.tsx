//! A form asked one question at a time. Each step has a title that asks, the
//! few fields that answer it, and one button that goes on. The button and what
//! went wrong stay above the keyboard; Back goes one step back and Close leaves.
//! An answer changed from the last step goes straight back to it.
//!
//! Every form that makes something with more than about five fields uses it.
//! A change to one or two fields stays a sheet (`command-sheet.tsx`).

import React, { useEffect, useRef, useState } from "react";
import { Alert, BackHandler, ScrollView, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Animated, { FadeInLeft, FadeInRight } from "react-native-reanimated";
import { motion, radius } from "@finops/design-tokens";
import {
  Button,
  Choice,
  NIcon,
  NText,
  Notice,
  PressableScale,
  Progress,
  haptic,
  useTheme,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { ScreenShell, type HeaderAction } from "./shell";

export interface WizardStep {
  /** Unique in the wizard. */
  key: string;
  /** The question, in a few words: "Who is it from?" */
  title: string;
  content: React.ReactNode;
  /** The step can be left. Default true. */
  ready?: boolean;
  /** Nothing here has to be answered: offers Skip beside the button. */
  optional?: boolean;
  /** The button's words. Default "Continue", or `finish.label` at the end. */
  next?: string;
}

export interface WizardProps {
  /** What is being made, for the bar: "New bill". */
  title: string;
  steps: readonly WizardStep[];
  finish: { label: string; onPress: () => void };
  /** Something is being sent: the button waits and nothing can be left. */
  pending?: boolean;
  /** What went wrong, in words. */
  error?: string | null;
  /** The change may have been recorded: the error is a caution, not a refusal. */
  errorTone?: "danger" | "warning";
  /** Runs before a step is left forwards. False, or a throw, stays on it. */
  onNext?: (from: string) => boolean | void | Promise<boolean | void>;
  /** The step to show, when the screen decides it (to go to a mistake). */
  step?: string;
  onStep?: (key: string) => void;
  /** Leaves the wizard, from Back on its first step or from Close; it asks
   * first when something would be lost. Default: the platform's Back, and a
   * question before Close. */
  onExit?: () => void;
  headerActions?: HeaderAction[];
}

export function Wizard({
  title,
  steps,
  finish,
  pending = false,
  error,
  errorTone = "danger",
  onNext,
  step,
  onStep,
  onExit,
  headerActions,
}: WizardProps): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const [own, setOwn] = useState(steps[0]!.key);
  const [leaving, setLeaving] = useState(false);
  const found = steps.findIndex(({ key }) => key === (step ?? own));
  // A step can go away while it is shown (an answer before it changed).
  const at = found < 0 ? 0 : found;
  const current = steps[at]!;
  const last = at === steps.length - 1;
  const from = useRef(at);
  const back = at < from.current;
  // The screen, not a Back, went from the last step to this one: one answer is
  // being changed (or put right), and then it is the last step again.
  const stepped = useRef(false);
  const [changing, setChanging] = useState(false);
  useEffect(() => {
    const before = from.current;
    from.current = at;
    if (before === at) return;
    if (last || stepped.current) setChanging(false);
    else if (before === steps.length - 1) setChanging(true);
    stepped.current = false;
  }, [at, last, steps.length]);

  const busy = pending || leaving;
  const go = (to: number) => {
    const key = steps[to]?.key;
    if (key === undefined) return;
    haptic.selection();
    stepped.current = true;
    setOwn(key);
    onStep?.(key);
  };
  const forward = async () => {
    if (busy) return;
    if (last) return finish.onPress();
    if (onNext) {
      setLeaving(true);
      try {
        if ((await onNext(current.key)) === false) return;
      } catch {
        // The screen says what went wrong, through `error`.
        return;
      } finally {
        setLeaving(false);
      }
    }
    if (!changing) return go(at + 1);
    // An answer can bring a step that was not there, which is still to answer.
    const open = steps.findIndex(
      ({ ready }, index) => index > at && ready === false,
    );
    go(open < 0 ? steps.length - 1 : open);
  };
  const close = () => {
    if (busy) return;
    if (onExit) return onExit();
    Alert.alert("Leave without saving?", undefined, [
      { text: "Keep editing", style: "cancel" },
      {
        text: "Leave",
        style: "destructive",
        onPress: () => router.back(),
      },
    ]);
  };

  const goBack =
    at > 0 ? () => (busy ? undefined : go(at - 1)) : onExit ? onExit : null;
  const latest = useRef(goBack);
  latest.current = goBack;
  const handles = goBack !== null;
  useEffect(() => {
    if (!handles) return;
    // Android's own Back takes the same step.
    const press = BackHandler.addEventListener("hardwareBackPress", () => {
      latest.current?.();
      return true;
    });
    return () => press.remove();
  }, [handles]);

  const under = Math.max(insets.bottom, 12);
  const enter = (back ? FadeInLeft : FadeInRight).duration(
    motion.duration.navigation,
  );
  return (
    <ScreenShell
      title={title}
      scroll={false}
      bleed
      onBack={goBack ?? undefined}
      // The keyboard covers the safe area, not the button's own space.
      bottomInset={under - 10}
      headerActions={[
        ...(headerActions ?? []),
        ...(at > 0
          ? [{ icon: "close" as const, label: "Close", onPress: close }]
          : []),
      ]}
    >
      {steps.length > 1 ? (
        <Progress
          value={at + 1}
          max={steps.length}
          valueText={`Step ${at + 1} of ${steps.length}`}
          accessibilityLabel={title}
          style={styles.progress}
        />
      ) : null}
      {/* A new step starts at its top, so it is a new page. */}
      <ScrollView
        key={current.key}
        style={styles.scroll}
        contentContainerStyle={styles.content}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="interactive"
        showsVerticalScrollIndicator={false}
      >
        <Animated.View entering={enter} style={styles.step}>
          <NText
            variant="title"
            accessibilityRole="header"
            color={colors.textPrimary}
          >
            {current.title}
          </NText>
          {current.content}
        </Animated.View>
      </ScrollView>
      <View
        style={[
          styles.footer,
          {
            backgroundColor: colors.bgBase,
            paddingBottom: under,
          },
        ]}
      >
        {error ? <Notice tone={errorTone}>{error}</Notice> : null}
        <View style={styles.actions}>
          {current.optional && !last && !changing ? (
            <Button
              variant="ghost"
              size="lg"
              disabled={busy}
              onPress={() => void forward()}
            >
              Skip
            </Button>
          ) : null}
          <View style={styles.main}>
            <Button
              block
              size="lg"
              loading={busy}
              disabled={busy || current.ready === false}
              onPress={() => void forward()}
            >
              {current.next ??
                (last ? finish.label : changing ? "Done" : "Continue")}
            </Button>
          </View>
        </View>
      </View>
    </ScreenShell>
  );
}

/** A handful of answers, one of which is right. For more than about seven, use
 * `SearchPicker`: the list opens in a sheet with its search field. */
export function Choices<T extends string>({
  options,
  value,
  onChange,
  disabled,
}: {
  options: readonly {
    value: T;
    label: string;
    detail?: string;
    icon?: IconName;
  }[];
  value: T | null;
  onChange: (value: T) => void;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <View style={styles.choices}>
      {options.map((option) => (
        <Choice
          key={option.value}
          icon={option.icon}
          title={option.label}
          subtitle={option.detail}
          selected={option.value === value}
          disabled={disabled}
          onPress={() => {
            haptic.selection();
            onChange(option.value);
          }}
        />
      ))}
    </View>
  );
}

export interface ReviewGroup {
  /** The step these answers came from: pressing the group goes back to it. */
  step: string;
  title: string;
  /** Empty answers are left out. */
  rows: readonly { label: string; value: string | null | undefined }[];
}

/** The last step: every answer in one place, and a way back to each. */
export function WizardReview({
  groups,
  onEdit,
  disabled,
}: {
  groups: readonly ReviewGroup[];
  onEdit: (step: string) => void;
  disabled?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.review}>
      {groups.map(({ step, title, rows }) => {
        const said = rows.filter(({ value }) => value);
        return (
          <PressableScale
            key={step}
            scale="row"
            accessibilityRole="button"
            accessibilityLabel={[
              `${title}.`,
              ...said.map(({ label, value }) => `${label}: ${value}.`),
              "Change",
            ].join(" ")}
            disabled={disabled}
            onPress={() => onEdit(step)}
            style={[
              styles.group,
              {
                backgroundColor: colors.surfacePrimary,
                borderColor: colors.borderDefault,
              },
            ]}
          >
            <View style={styles.groupHead}>
              <NText variant="label" color={colors.textSecondary}>
                {title}
              </NText>
              <NIcon name="chevron" size={16} color={colors.accentDefault} />
            </View>
            {said.length === 0 ? (
              <NText variant="body" color={colors.textTertiary}>
                Not filled in
              </NText>
            ) : (
              said.map(({ label, value }, row) => (
                <View key={row} style={styles.line}>
                  <NText
                    variant="small"
                    color={colors.textTertiary}
                    style={styles.lineLabel}
                  >
                    {label}
                  </NText>
                  <NText
                    variant="strong"
                    color={colors.textPrimary}
                    style={styles.lineValue}
                  >
                    {value}
                  </NText>
                </View>
              ))
            )}
          </PressableScale>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  progress: { height: 4, marginHorizontal: 20, marginBottom: 4 },
  scroll: { flex: 1 },
  content: { paddingHorizontal: 20, paddingTop: 20, paddingBottom: 24 },
  step: { gap: 20 },
  footer: { paddingHorizontal: 20, paddingTop: 10, gap: 10 },
  actions: { flexDirection: "row", alignItems: "center", gap: 8 },
  main: { flex: 1 },
  choices: { gap: 10 },
  review: { gap: 12 },
  group: { borderRadius: radius.card, borderWidth: 1, padding: 16, gap: 8 },
  groupHead: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
  },
  line: { flexDirection: "row", gap: 16, justifyContent: "space-between" },
  lineLabel: { paddingTop: 2, flexShrink: 0, maxWidth: "45%" },
  lineValue: {
    flex: 1,
    textAlign: "right",
    fontVariant: ["tabular-nums"],
  },
});
