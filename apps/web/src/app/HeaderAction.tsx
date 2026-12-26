//! One action in the shared header: an icon button. Its label is its accessible
//! name and tooltip; the page's one primary action also shows the words where
//! there is room for them.

import { useRef } from "react";
import { MoreHorizontal, type LucideIcon } from "@finops/ui/icons";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@finops/ui/primitives";

import { Link, navigate } from "../lib/router";
import { useViewport } from "./viewport";

export interface HeaderActionProps {
  icon: LucideIcon;
  label: string;
  /** A destination makes it a link; otherwise give `onClick`. */
  href?: string;
  onClick?: () => void;
  /** The page's one primary action: accent fill, labelled on a wide screen. */
  primary?: boolean;
  disabled?: boolean;
  /** A toggle's state, for actions such as selecting rows. */
  pressed?: boolean;
  /** An action that destroys or writes something off: danger coloured. */
  danger?: boolean;
}

export function HeaderAction({
  icon: Icon,
  label,
  href,
  onClick,
  primary = false,
  disabled,
  pressed,
  danger = false,
}: HeaderActionProps): React.JSX.Element {
  const { compact } = useViewport();
  const labelled = primary && !compact;
  // On the parts, not the button: the page's own rule for links outranks a
  // colour utility on an `a`.
  const tone = primary ? "text-accent-fg" : undefined;
  const content = (
    <>
      <Icon aria-hidden="true" className={tone} />
      <span className={labelled ? tone : "sr-only"}>{label}</span>
    </>
  );
  const shared = {
    variant: primary ? ("primary" as const) : ("ghost" as const),
    size: labelled ? ("compact" as const) : ("icon" as const),
    title: label,
    "aria-pressed": pressed,
    className: danger ? "text-danger" : undefined,
    "data-header-action": "",
  };
  return href && !disabled ? (
    <Button asChild {...shared} onClick={onClick}>
      <Link href={href}>{content}</Link>
    </Button>
  ) : (
    <Button {...shared} onClick={onClick} disabled={disabled}>
      {content}
    </Button>
  );
}

/** A page's secondary actions: icon buttons where there is room, one "More
 * actions" menu on a phone so the title keeps its place. */
export function HeaderOverflow({ actions }: { actions: HeaderActionProps[] }): React.JSX.Element {
  const { compact } = useViewport();
  // A chosen action may open a dialog, which must keep the focus it takes.
  const chosen = useRef(false);
  if (!compact || actions.length < 2) {
    return (
      <>
        {actions.map((action) => (
          <HeaderAction key={action.label} {...action} />
        ))}
      </>
    );
  }
  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon" aria-label="More actions" title="More actions">
          <MoreHorizontal aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        onCloseAutoFocus={(event) => {
          if (chosen.current) event.preventDefault();
          chosen.current = false;
        }}
      >
        {actions.map((action) => (
          <DropdownMenuItem
            key={action.label}
            icon={<action.icon aria-hidden="true" />}
            disabled={action.disabled}
            className={action.danger ? "text-danger" : undefined}
            onSelect={() => {
              chosen.current = true;
              if (action.href) navigate(action.href);
              else action.onClick?.();
            }}
          >
            {action.label}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
