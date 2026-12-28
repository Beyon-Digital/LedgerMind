//! A plain-JavaScript stand-in for react-native-reanimated in jest. The real
//! library needs the native worklets runtime; this one runs every animation to
//! its end value at once, so a test sees the settled style. Layout animations
//! (entering, exiting, layout) are accepted and ignored.

import React from "react";
import { FlatList, Image, ScrollView, Text, View } from "react-native";

type Props = Record<string, unknown>;

export function createAnimatedComponent(
  Component: unknown,
): React.ComponentType<Props> {
  const Wrapped = React.forwardRef<unknown, Props>(function Animated(
    { animatedProps, entering, exiting, layout, ...rest },
    ref,
  ) {
    void entering;
    void exiting;
    void layout;
    const Inner = Component as React.ComponentType<Props>;
    return (
      <Inner
        ref={ref}
        {...rest}
        {...((animatedProps as Props | undefined) ?? {})}
      />
    );
  });
  Wrapped.displayName = "Animated";
  return Wrapped;
}

const Animated = {
  View: createAnimatedComponent(View),
  Text: createAnimatedComponent(Text),
  Image: createAnimatedComponent(Image),
  ScrollView: createAnimatedComponent(ScrollView),
  FlatList: createAnimatedComponent(FlatList),
  createAnimatedComponent,
};
export default Animated;

export function useSharedValue<T>(initial: T): { value: T } {
  const ref = React.useRef<{ value: T } | null>(null);
  if (ref.current === null) ref.current = { value: initial };
  return ref.current;
}
export const useEvent = () => () => undefined;
export const useHandler = () => ({ context: {}, doDependenciesDiffer: false });
export const useAnimatedStyle = <T,>(fn: () => T): T => fn();
export const useAnimatedProps = <T,>(fn: () => T): T => fn();
export const useDerivedValue = <T,>(fn: () => T): { value: T } => ({
  value: fn(),
});

type Callback = ((finished: boolean) => void) | undefined;
export const withSpring = (to: number, _config?: unknown, cb?: Callback) => {
  cb?.(true);
  return to;
};
export const withTiming = (to: number, _config?: unknown, cb?: Callback) => {
  cb?.(true);
  return to;
};
export const withDelay = <T,>(_ms: number, animation: T): T => animation;
export const withRepeat = <T,>(animation: T): T => animation;
export const withSequence = (...animations: number[]): number =>
  animations[animations.length - 1] ?? 0;
export const cancelAnimation = (): void => undefined;
export const runOnJS = <F extends (...args: never[]) => unknown>(fn: F): F =>
  fn;

const identity = <T,>(value: T): T => value;
export const Easing = {
  linear: identity,
  ease: identity,
  quad: identity,
  cubic: identity,
  out: identity,
  in: identity,
  inOut: identity,
  bezier: () => identity,
};

/** `FadeIn.duration(150).delay(30)` and friends: every method returns another
 * builder, and none of them does anything. */
type Builder = { [key: string]: Builder } & (() => Builder);
function builder(): Builder {
  const target = function noop() {} as unknown as Builder;
  return new Proxy(target, {
    get: (_t, prop) => (prop === "then" ? undefined : builder()),
    apply: () => builder(),
  });
}
export const FadeIn = builder();
export const FadeInDown = builder();
export const FadeInLeft = builder();
export const FadeInRight = builder();
export const FadeOut = builder();
export const FadeOutUp = builder();
export const LinearTransition = builder();
export const Layout = builder();
