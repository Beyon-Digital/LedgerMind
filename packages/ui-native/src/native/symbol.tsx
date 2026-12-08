//! The platform's own icons: SF Symbols on iOS, Material Symbols on Android,
//! named by the shared icon names. A name with no platform symbol keeps the
//! shared glyph.

import React from "react";
import type { ColorValue } from "react-native";
import { SymbolView, type SymbolViewProps } from "expo-symbols";
import type { IconName } from "@finops/icons";

import { NIcon } from "../atoms";
import { useTheme } from "../theme";

type PlatformName = Extract<SymbolViewProps["name"], object>;
type Pair = {
  ios: NonNullable<PlatformName["ios"]>;
  android: NonNullable<PlatformName["android"]>;
};

export const SYMBOLS: Partial<Record<IconName, Pair>> = {
  home: { ios: "house", android: "home" },
  inbox: { ios: "tray", android: "inbox" },
  tasks: { ios: "checklist", android: "checklist" },
  plus: { ios: "plus", android: "add" },
  ask: { ios: "bubble.left", android: "chat_bubble" },
  message: { ios: "bubble.left", android: "chat_bubble" },
  sparkles: { ios: "sparkles", android: "auto_awesome" },
  menu: { ios: "line.3.horizontal", android: "menu" },
  search: { ios: "magnifyingglass", android: "search" },
  settings: { ios: "gearshape", android: "settings" },
  bell: { ios: "bell", android: "notifications" },
  back: { ios: "chevron.left", android: "arrow_back" },
  chevron: { ios: "chevron.right", android: "chevron_right" },
  "chevron-down": { ios: "chevron.down", android: "expand_more" },
  close: { ios: "xmark", android: "close" },
  check: { ios: "checkmark", android: "check" },
  more: { ios: "ellipsis", android: "more_horiz" },
  filter: { ios: "line.3.horizontal.decrease", android: "filter_list" },
  calendar: { ios: "calendar", android: "calendar_today" },
  refresh: { ios: "arrow.clockwise", android: "refresh" },
  upload: { ios: "square.and.arrow.up", android: "upload" },
  share: { ios: "square.and.arrow.up", android: "share" },
  copy: { ios: "doc.on.doc", android: "content_copy" },
  "thumb-up": { ios: "hand.thumbsup", android: "thumb_up" },
  "thumb-down": { ios: "hand.thumbsdown", android: "thumb_down" },
  send: { ios: "arrow.up", android: "arrow_upward" },
  link: { ios: "link", android: "link" },
  mail: { ios: "envelope", android: "mail" },
  attachment: { ios: "paperclip", android: "attach_file" },
  warning: { ios: "exclamationmark.triangle", android: "warning" },
  error: { ios: "exclamationmark.circle", android: "error" },
  success: { ios: "checkmark.circle", android: "check_circle" },
  info: { ios: "info.circle", android: "info" },
  clock: { ios: "clock", android: "schedule" },
  shield: { ios: "shield", android: "shield" },
  document: { ios: "doc.text", android: "description" },
  documents: { ios: "doc.on.doc", android: "folder" },
  file: { ios: "doc", android: "draft" },
  receipt: { ios: "scroll", android: "receipt_long" },
  bank: { ios: "building.columns", android: "account_balance" },
  wallet: { ios: "wallet.bifold", android: "account_balance_wallet" },
  book: { ios: "book.closed", android: "menu_book" },
  chart: { ios: "chart.bar", android: "bar_chart" },
  reports: { ios: "chart.bar", android: "bar_chart" },
  trend: { ios: "chart.line.uptrend.xyaxis", android: "trending_up" },
  tax: { ios: "percent", android: "percent" },
  money: { ios: "banknote", android: "payments" },
  "money-in": { ios: "arrow.down.left", android: "south_west" },
  "money-out": { ios: "arrow.up.right", android: "north_east" },
  payments: { ios: "banknote", android: "payments" },
  expenses: { ios: "creditcard", android: "credit_card" },
  customers: { ios: "person.2", android: "group" },
  vendors: { ios: "storefront", android: "storefront" },
  users: { ios: "person.3", android: "groups" },
  inventory: { ios: "archivebox", android: "inventory_2" },
  package: { ios: "shippingbox", android: "package_2" },
  procurement: { ios: "cart", android: "shopping_cart" },
  projects: { ios: "folder", android: "work" },
  assets: { ios: "desktopcomputer", android: "devices" },
  workspace: { ios: "building.2", android: "domain" },
  automation: { ios: "bolt", android: "bolt" },
  audit: { ios: "list.bullet.clipboard", android: "fact_check" },
  accounting: { ios: "books.vertical", android: "library_books" },
  treasury: { ios: "chart.line.uptrend.xyaxis", android: "trending_up" },
  group: { ios: "square.stack.3d.up", android: "stacks" },
  "close-period": { ios: "lock", android: "lock" },
  arrow: { ios: "arrow.left.arrow.right", android: "swap_horiz" },
};

export function Symbol({
  name,
  size = 22,
  color,
}: {
  name: IconName;
  size?: number;
  color?: ColorValue;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tint = color ?? colors.textSecondary;
  const pair = SYMBOLS[name];
  const glyph = <NIcon name={name} size={size} color={String(tint)} />;
  if (!pair) return glyph;
  return (
    <SymbolView name={pair} size={size} tintColor={tint} fallback={glyph} />
  );
}
