//! The phone's side drawer: the workspace, search, what the bottom tabs do not
//! cover, recent chats and settings. One short list, no section chrome.

import { ChevronsUpDown, Plus, Search, Settings } from "lucide-react";
import { Avatar, Icon } from "@finops/ui";
import { Button, Skeleton } from "@finops/ui/primitives";
import type { IconName } from "@finops/icons";

import { Link } from "../lib/router";

export interface DrawerLink {
  label: string;
  href: string;
  icon: IconName;
  current: boolean;
}

export interface DrawerChat {
  id: string;
  title: string;
  current: boolean;
}

/** Recent chats shown here; the rest are one tap away. */
const CHATS_SHOWN = 5;

/** A drawer row: 44px, so it is comfortable to tap. Labels are full strength and
 * icons quieter; the open page is marked by its fill and weight as well as the
 * accent on its icon. */
function rowClass(current: boolean): string {
  return [
    "flex h-11 w-full shrink-0 items-center gap-3 rounded-md border-0 px-3 text-left text-sm",
    "text-text",
    current ? "bg-surface-2 font-medium" : "bg-transparent",
  ].join(" ");
}

export function DrawerMenu({
  workspaceLabel,
  links,
  chats,
  chatsLoading,
  chatsFailed,
  onRetryChats,
  onSwitchWorkspace,
  onSearch,
  onNewChat,
  onSettings,
  onNavigate,
}: {
  workspaceLabel: string;
  links: DrawerLink[];
  chats: DrawerChat[];
  chatsLoading: boolean;
  chatsFailed: boolean;
  onRetryChats: () => void;
  onSwitchWorkspace: () => void;
  onSearch: () => void;
  onNewChat: () => void;
  onSettings: () => void;
  /** A link was followed: the drawer closes. */
  onNavigate: () => void;
}): React.JSX.Element {
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-3">
        <div className="flex flex-col gap-1">
          <button
            type="button"
            data-slot="drawer-row"
            aria-label="Switch workspace"
            className={rowClass(false)}
            onClick={onSwitchWorkspace}
          >
            <Avatar initials={workspaceLabel.slice(0, 2).toUpperCase()} size="sm" />
            <span className="min-w-0 flex-1 truncate font-medium text-text">{workspaceLabel}</span>
            <ChevronsUpDown aria-hidden="true" className="size-4 stroke-icon text-text-2" />
          </button>
          <button
            type="button"
            data-slot="drawer-row"
            className={rowClass(false)}
            onClick={onSearch}
          >
            <Search aria-hidden="true" className="size-5 stroke-icon text-text-2" />
            <span>Search</span>
          </button>
        </div>

        <nav aria-label="Primary" className="flex flex-col gap-1 border-t border-border pt-3">
          {links.map((link) => (
            <Link
              key={link.href}
              href={link.href}
              onClick={onNavigate}
              data-slot="drawer-row"
              aria-current={link.current ? "page" : undefined}
              className={rowClass(link.current)}
            >
              <Icon
                name={link.icon}
                size={20}
                className={link.current ? "text-accent" : "text-text-2"}
              />
              <span>{link.label}</span>
            </Link>
          ))}
        </nav>

        <section
          aria-labelledby="drawer-chats"
          className="flex flex-col gap-1 border-t border-border pt-3"
        >
          <div className="flex items-center justify-between pl-3">
            <h2 id="drawer-chats" className="text-xs font-medium text-text-3">
              Recent chats
            </h2>
            <Button variant="ghost" size="icon" aria-label="New chat" onClick={onNewChat}>
              <Plus aria-hidden="true" />
            </Button>
          </div>
          {chatsLoading ? (
            <div role="status" aria-label="Loading chats" className="px-3">
              <Skeleton className="h-5" />
            </div>
          ) : chatsFailed ? (
            <button
              type="button"
              data-slot="drawer-row"
              className={rowClass(false)}
              onClick={onRetryChats}
            >
              Chats could not load. Try again
            </button>
          ) : (
            chats.slice(0, CHATS_SHOWN).map((chat) => (
              <Link
                key={chat.id}
                href={`/app/ask?conversation=${encodeURIComponent(chat.id)}`}
                onClick={onNavigate}
                data-slot="drawer-row"
                aria-current={chat.current ? "page" : undefined}
                className={rowClass(chat.current)}
              >
                <span className="min-w-0 truncate">{chat.title}</span>
              </Link>
            ))
          )}
          <Link
            href="/app/ask/history"
            onClick={onNavigate}
            data-slot="drawer-row"
            className={rowClass(false)}
          >
            All chats
          </Link>
        </section>
      </div>

      <div className="shrink-0 border-t border-border p-3 pb-safe">
        <button
          type="button"
          data-slot="drawer-row"
          className={rowClass(false)}
          onClick={onSettings}
        >
          <Settings aria-hidden="true" className="size-5 stroke-icon text-text-2" />
          <span>Settings & account</span>
        </button>
      </div>
    </div>
  );
}
