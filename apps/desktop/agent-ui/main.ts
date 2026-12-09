// Draws the agent host's state and sends the person's clicks back through the
// shell. All text is set as text, never as HTML: file names, page content and
// model output are untrusted.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Item, Snapshot, StepStatus } from "../../../packages/agent-host/src/host.ts";
import { radius } from "../../../packages/design-tokens/src/radius.ts";
import type { LedgerGlyphName } from "../../../packages/icons/src/ledger-glyphs.ts";
import { decorate, icon, tile, toolTile, type TileKind } from "./icons.ts";

/** Approve is disarmed this long, so a click meant for something else, landing
 * as the card appears, cannot approve it. */
const ARM_MS = 700;

type Child = Node | string | null | undefined | false;

function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<Record<string, string | boolean | (() => void)>> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (typeof value === "function") element.addEventListener(key, value);
    else if (value === true) element.setAttribute(key, "");
    else if (value !== false && value !== undefined) element.setAttribute(key, value);
  }
  element.append(...children.filter((c): c is Node | string => Boolean(c)));
  return element;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

let snapshot: Snapshot | null = null;
let localError: string | null = null;
let shownApproval: string | null = null;
let shownImport: { id: string; armed: boolean } | null = null;
let rendered = new Map<string, { json: string; node: HTMLElement }>();

async function request(method: string, params: Record<string, unknown> = {}): Promise<void> {
  localError = null;
  try {
    await invoke("agent_request", { method, params });
  } catch (error) {
    localError = String(error);
  }
  showError();
}

async function native(command: string, args: Record<string, unknown> = {}): Promise<void> {
  localError = null;
  try {
    await invoke(command, args);
  } catch (error) {
    localError = String(error);
  }
  showError();
}

function showError(): void {
  const text = localError ?? snapshot?.error ?? null;
  $("error").hidden = !text;
  $("error").textContent = text;
}

// ── Task view ───────────────────────────────────────────────────────────────

/** Status is a shape and a word, never a colour alone. */
const STATUS: Record<StepStatus, [word: string, glyph: LedgerGlyphName]> = {
  running: ["Working", "refresh"],
  waiting: ["Waiting for you", "clock"],
  done: ["Done", "success"],
  failed: ["Failed", "error"],
  denied: ["Not done", "ban"],
};

function renderItem(item: Item): HTMLElement {
  if (item.kind === "you") return h("div", { class: "you" }, item.text);
  if (item.kind === "copilot") return h("div", { class: "copilot" }, item.text);
  if (item.kind === "notice") {
    return h("div", { class: item.tone === "danger" ? "notice danger" : "notice" }, item.text);
  }
  const [word, glyph] = STATUS[item.status];
  return h(
    "div",
    { class: "step" },
    tile(toolTile(item.tool)),
    h(
      "div",
      { class: "step-text" },
      h("strong", {}, item.title),
      item.detail && h("div", { class: "detail" }, item.detail),
    ),
    h(
      "span",
      { class: `state ${item.status}`, title: word },
      icon(glyph, 16),
      // A finished step needs no word on screen; it is still read out.
      h("span", { class: item.status === "done" ? "visually-hidden" : "word" }, word),
    ),
    item.output && h("details", {}, h("summary", {}, "Result"), h("pre", {}, item.output)),
    item.image &&
      h(
        "details",
        { open: true },
        h("summary", {}, "Picture"),
        h("img", { class: "shot", src: item.image, alt: `Picture after: ${item.title}` }),
      ),
  );
}

const EXAMPLES: [TileKind, string][] = [
  [["documents", "reports"], "List the files in my picked folder"],
  [["users", "contacts"], "Preview importing the contacts export in my folder"],
  [["calendar", "today"], "Every weekday morning, check my export folder for new files"],
];

function emptyState(state: Snapshot): HTMLElement {
  const prompt = $<HTMLTextAreaElement>("prompt");
  if (state.folders.length === 0) {
    return h(
      "div",
      { class: "empty first" },
      tile(["documents", "reports"], "lg"),
      h(
        "button",
        { type: "button", class: "primary", click: () => void native("agent_pick_folder") },
        "Pick a folder",
      ),
    );
  }
  return h(
    "div",
    { class: "empty" },
    ...EXAMPLES.map(([kind, text]) =>
      h(
        "button",
        {
          type: "button",
          class: "example",
          click: () => {
            prompt.value = text;
            prompt.focus();
          },
        },
        tile(kind),
        h("span", {}, text),
      ),
    ),
  );
}

function renderTimeline(state: Snapshot): void {
  const timeline = $("timeline");
  if (state.items.length === 0) {
    rendered = new Map();
    timeline.replaceChildren(emptyState(state));
    return;
  }
  const next = new Map<string, { json: string; node: HTMLElement }>();
  const nodes = state.items.map((item) => {
    const json = JSON.stringify(item);
    const before = rendered.get(item.id);
    const node = before?.json === json ? before.node : renderItem(item);
    next.set(item.id, { json, node });
    return node;
  });
  rendered = next;
  timeline.replaceChildren(...nodes);
}

function renderApproval(state: Snapshot): void {
  const container = $("approval");
  const card = state.approval;
  if (!card) {
    shownApproval = null;
    container.hidden = true;
    container.replaceChildren();
    return;
  }
  // Rebuild only for a new call, so scrolling and the armed state survive.
  if (shownApproval === card.callId) return;
  shownApproval = card.callId;

  const decide = (method: "approve" | "deny") => {
    approve.disabled = true;
    deny.disabled = true;
    void request(method, { callId: card.callId });
  };
  const deny = h("button", { type: "button", click: () => decide("deny") }, "Don’t allow");
  const approve = h(
    "button",
    { type: "button", class: "primary", disabled: true, click: () => decide("approve") },
    card.confirm,
  );

  const picture =
    card.image &&
    h(
      "div",
      { class: "target" },
      h("img", { class: "shot", src: card.image, alt: "What this action will touch" }),
    );
  if (picture && card.marker) {
    const marker = h("span", { class: "marker", "aria-hidden": "true" });
    marker.style.left = `${card.marker.x * 100}%`;
    marker.style.top = `${card.marker.y * 100}%`;
    picture.append(marker);
  }

  // What will run or be written comes first, whole, with its length stated.
  const lines = card.code?.split("\n").length ?? card.diff?.length ?? 0;
  const body = h(
    "div",
    { class: "approval-body", tabindex: "0" },
    h("div", { class: "card-head" }, tile(toolTile(card.tool), "lg"), h("h2", {}, card.title)),
    lines > 1 && h("p", { class: "kicker" }, `${lines} lines`),
    card.code !== undefined && h("pre", { tabindex: "0" }, card.code),
    card.diff &&
      h(
        "pre",
        { class: "diff", tabindex: "0", "aria-label": "Change to the file" },
        ...card.diff.map((line) =>
          h(
            "div",
            { class: line.kind },
            `${line.kind === "add" ? "+ " : line.kind === "remove" ? "- " : "  "}${line.text}`,
          ),
        ),
      ),
    card.facts.length > 0 &&
      h(
        "dl",
        {},
        ...card.facts.flatMap(([label, value]) => [h("dt", {}, label), h("dd", {}, value)]),
      ),
    picture,
    card.warning && h("p", { class: "warning" }, card.warning),
  );
  const unread = h("p", { class: "unread", hidden: true }, "Scroll to the end to continue.");
  container.replaceChildren(body, unread, h("div", { class: "decide" }, deny, approve));
  container.hidden = false;

  // Approve needs every scrolling part to have been scrolled to its end, after
  // the short delay that keeps a stray click from landing on it.
  const regions: Element[] = [body, ...body.querySelectorAll("pre")];
  const seen = new Set<Element>();
  let armed = false;
  const check = () => {
    if (!armed || shownApproval !== card.callId || deny.disabled) return;
    for (const region of regions) {
      if (region.scrollHeight - region.clientHeight - region.scrollTop <= 2) seen.add(region);
    }
    const all = seen.size === regions.length;
    approve.disabled = !all;
    unread.hidden = all;
  };
  for (const region of regions) region.addEventListener("scroll", check);
  setTimeout(() => {
    armed = true;
    check();
  }, ARM_MS);
}

const ACTION_WORDS: Record<string, string> = {
  create: "New",
  update: "Will update",
  duplicate: "Already there",
  invalid: "Needs fixing",
};

function renderImport(state: Snapshot): void {
  const container = $("import");
  const offer = state.importOffer;
  if (!offer) {
    container.hidden = true;
    container.replaceChildren();
    return;
  }
  const importable = (offer.counts.create ?? 0) + (offer.counts.update ?? 0);
  if (shownImport?.id !== offer.id) {
    const mine = { id: offer.id, armed: false };
    shownImport = mine;
    setTimeout(() => {
      mine.armed = true;
      if (snapshot && shownImport === mine) renderImport(snapshot);
    }, ARM_MS);
  }
  const name = offer.file.split(/[/\\]/).pop() ?? offer.file;
  const parts: Child[] = [
    h("div", { class: "card-head" }, tile(["users", "contacts"]), h("h2", {}, name)),
    h(
      "dl",
      { class: "figures" },
      ...Object.entries(ACTION_WORDS).map(([action, word]) =>
        h("div", {}, h("dt", {}, word), h("dd", {}, String(offer.counts[action] ?? 0))),
      ),
    ),
    h(
      "ul",
      {},
      ...offer.rows
        .slice(0, 50)
        .map((row) =>
          h(
            "li",
            {},
            h(
              "span",
              {},
              row.name || "(no name)",
              row.note ? h("div", { class: "hint" }, row.note) : null,
            ),
            h("span", { class: "state" }, ACTION_WORDS[row.action] ?? row.action),
          ),
        ),
    ),
    offer.ignored.length > 0 &&
      h("p", { class: "hint" }, `Not brought over: ${offer.ignored.join(", ")}`),
    offer.skipped.length > 0 &&
      h("p", { class: "hint" }, `Left out: ${offer.skipped.slice(0, 5).join(" ")}`),
    offer.message &&
      h(
        "p",
        { class: offer.state === "failed" ? "notice danger" : "notice", role: "status" },
        offer.message,
      ),
    h(
      "div",
      { class: "row" },
      h(
        "button",
        { type: "button", class: "quiet", click: () => void request("dismissImport") },
        "Close",
      ),
      offer.state !== "done" &&
        h(
          "button",
          {
            type: "button",
            class: "primary",
            disabled: offer.state === "importing" || importable === 0 || !shownImport.armed,
            click: () => void request("commitImport", { id: offer.id }),
          },
          offer.state === "importing"
            ? "Importing"
            : `Import ${importable} ${importable === 1 ? "contact" : "contacts"}`,
        ),
    ),
  ];
  container.replaceChildren(...parts.filter((part): part is Node => Boolean(part)));
  container.hidden = false;
}

// ── Access view ─────────────────────────────────────────────────────────────

function list(id: string, values: string[], remove: (value: string) => void, empty: string): void {
  $(id).replaceChildren(
    ...(values.length === 0
      ? [h("li", { class: "hint" }, empty)]
      : values.map((value) =>
          h(
            "li",
            {},
            h("span", {}, value),
            h(
              "button",
              {
                type: "button",
                class: "icon-button",
                "aria-label": `Remove ${value}`,
                title: "Remove",
                click: () => remove(value),
              },
              icon("close", 16),
            ),
          ),
        )),
  );
}

function renderAccess(state: Snapshot): void {
  list("folders", state.folders, (path) => void request("removeFolder", { path }), "None yet");
  list("sites", state.sites, (site) => void request("removeSite", { site }), "None yet");
  list(
    "viewonly",
    state.viewOnly,
    (site) => void request("removeViewOnly", { site }),
    "None added",
  );
  $("viewonly-hint").textContent =
    `Never clicks or types. ${state.defaultViewOnlyCount} tax and bank sites included`;
  $("schedules").replaceChildren(
    ...(state.schedules.length === 0
      ? [h("li", { class: "hint" }, "None yet")]
      : state.schedules.map((schedule) => {
          const active = schedule.state === "ACTIVE";
          return h(
            "li",
            {},
            h(
              "span",
              {},
              h("strong", {}, schedule.name),
              h("div", { class: "hint" }, `${schedule.when} · ${active ? "On" : "Paused"}`),
              h("div", { class: "hint" }, schedule.instruction),
            ),
            h(
              "span",
              { class: "actions" },
              h(
                "button",
                {
                  type: "button",
                  click: () => void request("setSchedule", { id: schedule.id, active: !active }),
                },
                active ? "Pause" : "Resume",
              ),
              h(
                "button",
                {
                  type: "button",
                  class: "quiet",
                  click: () => void request("deleteSchedule", { id: schedule.id }),
                },
                "Delete",
              ),
            ),
          );
        })),
  );
  $<HTMLInputElement>("mcp").checked = state.mcpAccess;
}

// ── Shell ───────────────────────────────────────────────────────────────────

function render(state: Snapshot): void {
  snapshot = state;
  $("status").textContent = !state.ready
    ? "Starting"
    : state.approval
      ? "Waiting for you"
      : state.working
        ? "Working"
        : "Ready";
  $("stop").hidden = !state.working;
  $("send").hidden = state.working;
  $<HTMLButtonElement>("send").disabled = !state.ready || state.working;
  canStartOver = !state.working && state.items.length > 0;
  showHeader();
  const timeline = $("timeline");
  const atEnd = timeline.scrollHeight - timeline.scrollTop - timeline.clientHeight < 40;
  renderTimeline(state);
  renderImport(state);
  renderApproval(state);
  // A card arriving below shortens the list: keep the latest step in view.
  if (atEnd) timeline.scrollTop = timeline.scrollHeight;
  renderAccess(state);
  showError();
}

let current: "task" | "access" = "task";
let canStartOver = false;

/** Access is a screen under the task: it has Back, and no task actions. */
function showHeader(): void {
  const access = current === "access";
  $("heading").textContent = access ? "Access" : "Copilot";
  $("back").hidden = !access;
  $("open-access").hidden = access;
  $("new-task").hidden = access || !canStartOver;
}

function view(name: "task" | "access"): void {
  current = name;
  $("view-task").hidden = name !== "task";
  $("view-access").hidden = name !== "access";
  showHeader();
}

function onSubmit(id: string, handler: () => void): void {
  $(id).addEventListener("submit", (event) => {
    event.preventDefault();
    handler();
  });
}

decorate(document);
document.documentElement.style.setProperty("--radius-card", `${radius.card}px`);

$("back").addEventListener("click", () => view("task"));
$("open-access").addEventListener("click", () => view("access"));
$("pick-folder").addEventListener("click", () => void native("agent_pick_folder"));
$("new-task").addEventListener("click", () => void request("newTask"));
$("stop").addEventListener("click", () => void request("stop"));
$("mcp").addEventListener(
  "change",
  () => void request("setMcpAccess", { enabled: $<HTMLInputElement>("mcp").checked }),
);

onSubmit("composer", () => {
  const prompt = $<HTMLTextAreaElement>("prompt");
  const text = prompt.value.trim();
  if (!text || !snapshot?.ready || snapshot.working) return;
  prompt.value = "";
  void request("send", { text });
});
$("prompt").addEventListener("keydown", (event) => {
  const key = event as KeyboardEvent;
  if (key.key === "Enter" && !key.shiftKey && !key.isComposing) {
    key.preventDefault();
    $<HTMLFormElement>("composer").requestSubmit();
  }
});
for (const [form, input, method] of [
  ["add-site", "site", "addSite"],
  ["add-viewonly", "viewonly-site", "addViewOnly"],
] as const) {
  onSubmit(form, () => {
    const field = $<HTMLInputElement>(input);
    if (!field.value.trim()) return;
    void request(method, { site: field.value }).then(() => {
      if (!localError) field.value = "";
    });
  });
}
onSubmit("import-form", () => {
  const source = $<HTMLSelectElement>("import-source").value;
  const role = $<HTMLSelectElement>("import-role").value;
  void native("agent_pick_import", { source, role }).then(() => view("task"));
});

void listen<Snapshot>("agent-state", (event) => render(event.payload));
void invoke<Snapshot | null>("agent_state").then((state) => {
  if (state) render(state);
});
