import { createPortal } from "react-dom";
import * as React from "react";

import { cn } from "../lib/utils";
import { Text } from "../components/surface";
import { PageHeaderSlotContext } from "./page-header-slot";

export interface PageHeaderProps extends React.HTMLAttributes<HTMLDivElement> {
  title: string;
  subtitle?: string;
  /** Right-side actions (e.g. Export secondary + New entry primary). */
  actions?: React.ReactNode;
}

/**
 * A page's title, one line about it and its actions. Inside the app shell the
 * title and actions move into the shared header (`PageHeaderSlotContext`) and
 * only the line about the page stays with the page.
 */
export function PageHeader({
  title,
  subtitle,
  actions,
  className,
  style,
  ...props
}: PageHeaderProps) {
  const slot = React.useContext(PageHeaderSlotContext);
  const id = React.useId();
  const claim = slot?.claim;
  React.useLayoutEffect(() => claim?.(id), [claim, id]);
  if (slot && slot.owner === id) {
    return (
      <>
        {slot.title
          ? createPortal(<h1 className="lm-appbar-heading">{title}</h1>, slot.title)
          : null}
        {slot.actions && actions ? createPortal(actions, slot.actions) : null}
        {subtitle ? <p className="fu-reset fu-pageheader-about">{subtitle}</p> : null}
      </>
    );
  }
  return (
    <div
      className={cn("fu-reset fu-pageheader", className)}
      style={{
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 16,
        minHeight: 78,
        padding: "12px 8px",
        ...style,
      }}
      {...props}
    >
      <div className="fu-reset fu-pageheader-copy" style={{ minWidth: 0 }}>
        <Text as="h1" variant="title" color="primary" truncate>
          {title}
        </Text>
        {subtitle ? (
          <Text variant="small" color="secondary" truncate style={{ marginTop: 4 }}>
            {subtitle}
          </Text>
        ) : null}
      </div>
      {actions ? (
        <div
          className="fu-reset fu-pageheader-actions"
          style={{ display: "flex", alignItems: "center", gap: 10, flex: "none" }}
        >
          {actions}
        </div>
      ) : null}
    </div>
  );
}
