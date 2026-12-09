// What waits for the person: an action to allow, or contacts to bring over.
// Everything shown here can come from a file, a page or a model, so it is only
// ever text. Neither card bounces.

import { useCallback, useEffect, useRef, useState } from "react";
import {
  Confirmation,
  ConfirmationActions,
  ConfirmationDescription,
  ConfirmationTitle,
  Marker,
  MarkerContent,
  MarkerIcon,
} from "@finops/ui/ai-elements";
import {
  Calendar,
  CircleAlert,
  FilePenLine,
  FileText,
  Files,
  Image,
  Info,
  Link,
  Users,
  Wrench,
  type LucideIcon,
} from "@finops/ui/icons";
import { Button } from "@finops/ui/primitives";
import type { ImportOfferView, PendingApproval } from "../../../packages/agent-host/src/host.ts";

/** Approve is disarmed this long, so a click meant for something else, landing
 * as the card appears, cannot approve it. */
export const ARM_MS = 700;

const TOOL_ICONS: Record<string, LucideIcon> = {
  machine_list_files: Files,
  machine_read_file: FileText,
  machine_write_file: FilePenLine,
  machine_run_command: Wrench,
  machine_browser_open: Link,
  machine_browser_snapshot: Link,
  machine_browser_click: Link,
  machine_browser_fill: Link,
  machine_browser_press: Link,
  machine_computer: Image,
  machine_draft_schedule: Calendar,
  machine_preview_import: Users,
};

const CODE =
  "max-h-list shrink-0 overflow-auto rounded-md bg-surface-2 p-3 font-mono text-xs break-all whitespace-pre-wrap";

function useArmed(): boolean {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setArmed(true), ARM_MS);
    return () => clearTimeout(timer);
  }, []);
  return armed;
}

/** Give it `key={card.callId}`: each call starts disarmed and unread. */
export function Approval({
  card,
  onDecide,
}: {
  card: PendingApproval;
  onDecide: (method: "approve" | "deny") => Promise<boolean>;
}): React.JSX.Element {
  const armed = useArmed();
  const [answered, setAnswered] = useState(false);
  const [read, setRead] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const seen = useRef(new Set<Element>());

  // Approve needs every scrolling part to have been scrolled to its end.
  const check = useCallback(() => {
    const root = body.current;
    if (!root) return;
    const regions: Element[] = [root, ...root.querySelectorAll("pre")];
    for (const region of regions) {
      if (region.scrollHeight - region.clientHeight - region.scrollTop <= 2) {
        seen.current.add(region);
      }
    }
    setRead(regions.every((region) => seen.current.has(region)));
  }, []);
  useEffect(() => {
    if (armed) check();
  }, [armed, check]);

  const decide = (method: "approve" | "deny") => {
    setAnswered(true);
    void onDecide(method).then((sent) => setAnswered(sent));
  };

  const Glyph = TOOL_ICONS[card.tool] ?? Wrench;
  const lines = card.code?.split("\n").length ?? card.diff?.length ?? 0;
  return (
    <Confirmation aria-label="Needs your OK" className="min-h-0">
      <div
        ref={body}
        tabIndex={0}
        onScrollCapture={() => {
          if (armed) check();
        }}
        className="flex min-h-0 flex-col gap-3 overflow-y-auto"
      >
        <ConfirmationTitle className="m-0 items-start text-base font-semibold">
          <Glyph aria-hidden="true" className="mt-px size-5 shrink-0" />
          <span className="min-w-0 break-words">{card.title}</span>
        </ConfirmationTitle>
        {/* What will run or be written comes first, whole, with its length. */}
        {lines > 1 ? (
          <ConfirmationDescription className="m-0">{lines} lines</ConfirmationDescription>
        ) : null}
        {card.code !== undefined ? (
          <pre tabIndex={0} className={CODE}>
            {card.code}
          </pre>
        ) : null}
        {card.diff ? (
          <pre tabIndex={0} aria-label="Change to the file" className={CODE}>
            {card.diff.map((line, index) => (
              <div
                key={index}
                className={
                  line.kind === "add"
                    ? "text-success"
                    : line.kind === "remove"
                      ? "text-danger"
                      : undefined
                }
              >
                {line.kind === "add" ? "+ " : line.kind === "remove" ? "- " : "  "}
                {line.text}
              </div>
            ))}
          </pre>
        ) : null}
        {card.facts.length > 0 ? (
          <dl data-slot="facts" className="grid gap-x-3 gap-y-1 text-sm">
            {card.facts.map(([label, value]) => (
              <div key={label} className="contents">
                <dt className="text-text-2">{label}</dt>
                <dd className="break-all">{value}</dd>
              </div>
            ))}
          </dl>
        ) : null}
        {card.image ? (
          <div className="relative shrink-0">
            <img
              className="w-full rounded-md border border-border"
              src={card.image}
              alt="What this action will touch"
            />
            {card.marker ? (
              <span
                aria-hidden="true"
                data-slot="target-marker"
                style={{ left: `${card.marker.x * 100}%`, top: `${card.marker.y * 100}%` }}
              />
            ) : null}
          </div>
        ) : null}
        {card.warning ? (
          <ConfirmationDescription className="m-0 font-medium text-text">
            {card.warning}
          </ConfirmationDescription>
        ) : null}
      </div>
      {armed && !read ? (
        <ConfirmationDescription className="m-0">
          Scroll to the end to continue.
        </ConfirmationDescription>
      ) : null}
      <ConfirmationActions className="flex-nowrap">
        <Button className="flex-1" disabled={answered} onClick={() => decide("deny")}>
          Don’t allow
        </Button>
        <Button
          variant="primary"
          className="flex-1"
          disabled={!armed || !read || answered}
          onClick={() => decide("approve")}
        >
          {card.confirm}
        </Button>
      </ConfirmationActions>
    </Confirmation>
  );
}

const ACTION_WORDS: Record<string, string> = {
  create: "New",
  update: "Will update",
  duplicate: "Already there",
  invalid: "Needs fixing",
};

/** Give it `key={offer.id}`: each file starts disarmed. */
export function ImportCard({
  offer,
  onImport,
  onClose,
}: {
  offer: ImportOfferView;
  onImport: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const armed = useArmed();
  const importable = (offer.counts.create ?? 0) + (offer.counts.update ?? 0);
  const name = offer.file.split(/[/\\]/).pop() ?? offer.file;
  return (
    <Confirmation aria-label="Contacts to import" className="min-h-0">
      <div className="flex min-h-0 flex-col gap-3 overflow-y-auto">
        <ConfirmationTitle className="m-0 text-base font-semibold">
          <Users aria-hidden="true" className="size-5 shrink-0" />
          <span className="min-w-0 break-all">{name}</span>
        </ConfirmationTitle>
        {/* Counts as figures: the number first, its name under it. */}
        <dl className="grid grid-cols-4 gap-2">
          {Object.entries(ACTION_WORDS).map(([action, word]) => (
            <div key={action} className="flex flex-col-reverse justify-end">
              <dt className="text-xs text-text-2">{word}</dt>
              <dd className="text-2xl font-semibold tabular-nums">{offer.counts[action] ?? 0}</dd>
            </div>
          ))}
        </dl>
        <ul>
          {offer.rows.slice(0, 50).map((row, index) => (
            <li
              key={index}
              className="flex items-center justify-between gap-3 border-t border-border py-2 text-sm"
            >
              <span className="min-w-0 break-words">
                {row.name || "(no name)"}
                {row.note ? <span className="block text-text-2">{row.note}</span> : null}
              </span>
              <span className="shrink-0 text-xs text-text-2">
                {ACTION_WORDS[row.action] ?? row.action}
              </span>
            </li>
          ))}
        </ul>
        {offer.ignored.length > 0 ? (
          <ConfirmationDescription className="m-0">
            Not brought over: {offer.ignored.join(", ")}
          </ConfirmationDescription>
        ) : null}
        {offer.skipped.length > 0 ? (
          <ConfirmationDescription className="m-0">
            Left out: {offer.skipped.slice(0, 5).join(" ")}
          </ConfirmationDescription>
        ) : null}
      </div>
      {offer.message ? (
        <Marker role="status" className={offer.state === "failed" ? "text-danger" : undefined}>
          <MarkerIcon>{offer.state === "failed" ? <CircleAlert /> : <Info />}</MarkerIcon>
          <MarkerContent>{offer.message}</MarkerContent>
        </Marker>
      ) : null}
      <ConfirmationActions className="justify-between">
        <Button variant="ghost" onClick={onClose}>
          Close
        </Button>
        {offer.state !== "done" ? (
          <Button
            variant="primary"
            disabled={offer.state === "importing" || importable === 0 || !armed}
            onClick={onImport}
          >
            {offer.state === "importing"
              ? "Importing"
              : `Import ${importable} ${importable === 1 ? "contact" : "contacts"}`}
          </Button>
        ) : null}
      </ConfirmationActions>
    </Confirmation>
  );
}
