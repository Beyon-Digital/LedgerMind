// Screen, mouse and keyboard through the Vercel AI SDK computer-use tool: its
// `computer_20251124` schema validates every action, and a small OS driver
// carries it out. Coordinates arrive in the pixels of the screenshot the model
// saw and are scaled to screen points here.

import { anthropic } from "@ai-sdk/anthropic";
import { asSchema } from "ai";
import { execFile } from "node:child_process";
import { mkdir, readFile, rm } from "node:fs/promises";
import { join } from "node:path";

export const SHOT_WIDTH = 1280;
const INPUT_ACTIONS = new Set([
  "key",
  "hold_key",
  "type",
  "mouse_move",
  "left_mouse_down",
  "left_mouse_up",
  "left_click",
  "left_click_drag",
  "right_click",
  "middle_click",
  "double_click",
  "triple_click",
  "scroll",
]);

export const sendsInput = (action: string): boolean => INPUT_ACTIONS.has(action);

export interface Point {
  x: number;
  y: number;
}

export interface Capture {
  png: Buffer;
  width: number;
  height: number;
}

export interface Target {
  app: string;
  title: string;
}

export const describeTarget = (target: Target): string =>
  [target.app || "an unknown window", target.title].filter(Boolean).join(": ");

/** Apps the screen tool never sends input to, with what to do instead. Web
 * browsers are here so that look-only sites cannot be clicked through the
 * screen, and terminals so that every command is shown in full. */
const REFUSED: [RegExp, string][] = [
  [/ledgermind/i, "Input is refused on LedgerMind itself."],
  [
    /^(safari|google chrome|chrome|chromium|firefox|microsoft edge|brave|arc|opera|vivaldi|orion|zen)\b/i,
    "Use the browser tools for web pages.",
  ],
  [
    /^(terminal|iterm2?|warp|alacritty|kitty|wezterm|hyper|ghostty|tabby)\b/i,
    "Use the command tool, so the person sees exactly what runs.",
  ],
  [
    /^(system settings|system preferences|securityagent|keychain access|passwords|1password|bitwarden)\b/i,
    "Passwords and security settings are for the person to change.",
  ],
];

export function refusedTarget(target: Target): string | null {
  return REFUSED.find(([pattern]) => pattern.test(target.app))?.[1] ?? null;
}

export interface ScreenDriver {
  /** The main display in screen points. */
  size(): Promise<{ width: number; height: number }>;
  /** The main display (or a region in points), `width` pixels wide. */
  capture(
    width: number,
    region?: { x: number; y: number; width: number; height: number },
  ): Promise<Buffer>;
  /** The window under `at`, or the one keystrokes would reach when null. */
  target(at: Point | null): Promise<Target>;
  cursor(): Promise<Point>;
  mouse(
    kind: "move" | "down" | "up" | "drag",
    at: Point,
    button: "left" | "right" | "middle",
    clicks?: number,
  ): Promise<void>;
  type(text: string): Promise<void>;
  key(combo: string): Promise<void>;
  scroll(at: Point, dx: number, dy: number): Promise<void>;
}

export interface ComputerInput {
  action: string;
  coordinate?: [number, number];
  start_coordinate?: [number, number];
  region?: [number, number, number, number];
  text?: string;
  duration?: number;
  scroll_amount?: number;
  scroll_direction?: "up" | "down" | "left" | "right";
}

export interface ComputerOutput {
  result: Record<string, unknown>;
  image?: Buffer;
}

export async function shotSize(driver: ScreenDriver) {
  const points = await driver.size();
  const width = Math.min(SHOT_WIDTH, Math.round(points.width));
  const scale = points.width / width;
  return { width, height: Math.round(points.height / scale), scale };
}

const POINTED = new Set([
  "mouse_move",
  "left_mouse_down",
  "left_mouse_up",
  "left_click",
  "left_click_drag",
  "right_click",
  "middle_click",
  "double_click",
  "triple_click",
  "scroll",
]);

type Shot = { width: number; height: number; scale: number };

/** Screenshot pixels to screen points, refusing a point outside the picture. */
function toScreen(coordinate: [number, number], shot: Shot, label = "coordinate"): Point {
  const [x, y] = coordinate;
  if (x < 0 || y < 0 || x > shot.width || y > shot.height)
    throw new Error(`The ${label} is outside the ${shot.width}×${shot.height} screenshot.`);
  return { x: Math.round(x * shot.scale), y: Math.round(y * shot.scale) };
}

/** Where an input action would land: the windows under its points, or the one
 * in front for the keyboard. */
export async function inputTargets(
  driver: ScreenDriver,
  input: ComputerInput,
  shot: Shot,
): Promise<Target[]> {
  if (!POINTED.has(input.action)) return [await driver.target(null)];
  if (!input.coordinate) throw new Error("This action needs a coordinate.");
  const points = [input.coordinate];
  if (input.action === "left_click_drag") {
    if (!input.start_coordinate) throw new Error("This action needs a start_coordinate.");
    points.unshift(input.start_coordinate);
  }
  const targets: Target[] = [];
  for (const point of points) targets.push(await driver.target(toScreen(point, shot)));
  return targets;
}

/** The targets in words, as the card shows them and the action re-checks. */
export const describeTargets = (targets: Target[]): string =>
  [...new Set(targets.map(describeTarget))].join(" → ");

async function perform(
  driver: ScreenDriver,
  input: ComputerInput,
  approved: string | null,
): Promise<ComputerOutput> {
  const shot = await shotSize(driver);
  const { width, height, scale } = shot;
  const point = (coordinate: [number, number] | undefined, label = "coordinate"): Point => {
    if (!coordinate) throw new Error(`This action needs a ${label}.`);
    return toScreen(coordinate, shot, label);
  };
  const screenshot = async (): Promise<ComputerOutput> => ({
    result: { screenshot: `${width}x${height}` },
    image: await driver.capture(width),
  });

  if (sendsInput(input.action)) {
    const targets = await inputTargets(driver, input, shot);
    for (const target of targets) {
      const refused = refusedTarget(target);
      if (refused) throw new Error(refused);
    }
    if (approved !== null && describeTargets(targets) !== approved) {
      throw new Error("A different window is there now. Nothing was done.");
    }
  }

  switch (input.action) {
    case "screenshot":
      return screenshot();
    case "zoom": {
      if (!input.region) throw new Error("Zoom needs a region.");
      const [x0, y0, x1, y1] = input.region;
      const from = point([x0, y0], "region");
      const to = point([x1, y1], "region");
      if (to.x <= from.x || to.y <= from.y) throw new Error("The region is empty.");
      const region = { x: from.x, y: from.y, width: to.x - from.x, height: to.y - from.y };
      return {
        result: { zoomed: input.region },
        image: await driver.capture(Math.min(width, region.width * 2), region),
      };
    }
    case "cursor_position": {
      const at = await driver.cursor();
      return { result: { x: Math.round(at.x / scale), y: Math.round(at.y / scale) } };
    }
    case "wait":
      await new Promise((done) =>
        setTimeout(done, Math.min(Math.max(input.duration ?? 1, 0), 10) * 1000),
      );
      return { result: { waited: true } };
    case "mouse_move":
      await driver.mouse("move", point(input.coordinate), "left");
      break;
    case "left_click":
    case "right_click":
    case "middle_click":
    case "double_click":
    case "triple_click": {
      const at = point(input.coordinate);
      const button =
        input.action === "right_click"
          ? "right"
          : input.action === "middle_click"
            ? "middle"
            : "left";
      const clicks = input.action === "double_click" ? 2 : input.action === "triple_click" ? 3 : 1;
      await driver.mouse("move", at, button);
      for (let click = 1; click <= clicks; click++) {
        await driver.mouse("down", at, button, click);
        await driver.mouse("up", at, button, click);
      }
      break;
    }
    case "left_click_drag": {
      const from = point(input.start_coordinate, "start_coordinate");
      const to = point(input.coordinate);
      await driver.mouse("down", from, "left");
      await driver.mouse("drag", to, "left");
      await driver.mouse("up", to, "left");
      break;
    }
    case "left_mouse_down":
    case "left_mouse_up": {
      const at = point(input.coordinate);
      await driver.mouse(input.action === "left_mouse_down" ? "down" : "up", at, "left");
      break;
    }
    case "type":
      if (!input.text) throw new Error("Typing needs text.");
      await driver.type(input.text);
      break;
    case "key":
      if (!input.text) throw new Error("A key press needs the key.");
      await driver.key(input.text);
      break;
    case "scroll": {
      const amount = Math.min(Math.max(Math.round(input.scroll_amount ?? 3), 1), 50);
      const direction = input.scroll_direction ?? "down";
      const dx = direction === "left" ? amount : direction === "right" ? -amount : 0;
      const dy = direction === "up" ? amount : direction === "down" ? -amount : 0;
      await driver.scroll(point(input.coordinate), dx, dy);
      break;
    }
    default:
      throw new Error(`"${input.action}" is not supported on this computer.`);
  }
  // No picture here: seeing the screen is a separate, separately granted action.
  await new Promise((done) => setTimeout(done, 400));
  return { result: { done: input.action } };
}

/** Validate `args` against the AI SDK computer tool and carry the action out. */
export async function runComputer(
  driver: ScreenDriver,
  args: unknown,
  /** The target the person approved, from {@link describeTargets}. */
  approved: string | null = null,
): Promise<ComputerOutput> {
  const { width, height } = await shotSize(driver);
  let output: ComputerOutput | undefined;
  const tool = anthropic.tools.computer_20251124({
    displayWidthPx: width,
    displayHeightPx: height,
    execute: async (input) => {
      output = await perform(driver, input as ComputerInput, approved);
      return output.result;
    },
  });
  const checked = await asSchema(tool.inputSchema).validate!(args);
  if (!checked.success) throw new Error("That screen action is not valid.");
  await tool.execute!(checked.value as never, { toolCallId: "computer", messages: [] } as never);
  if (!output) throw new Error("The screen action did not run.");
  return output;
}

// ── macOS ───────────────────────────────────────────────────────────────────

const run = (file: string, args: string[]) =>
  new Promise<string>((done, reject) => {
    execFile(file, args, { timeout: 20_000, maxBuffer: 1024 * 1024 }, (error, stdout, stderr) => {
      if (error) reject(new Error(stderr.trim() || error.message));
      else done(stdout.trim());
    });
  });

/** Values are passed as arguments, never spliced into the script. */
const jxa = (script: string, ...args: string[]) =>
  run("/usr/bin/osascript", ["-l", "JavaScript", "-e", script, ...args]);
const appleScript = (script: string, ...args: string[]) =>
  run("/usr/bin/osascript", ["-e", script, ...args]);

const MOUSE_SCRIPT = `function run(argv) {
  ObjC.import('CoreGraphics');
  const [type, x, y, button, clicks] = argv.map(Number);
  const event = $.CGEventCreateMouseEvent($(), type, { x, y }, button);
  $.CGEventSetIntegerValueField(event, 1, clicks);
  $.CGEventPost(0, event);
}`;

const SCROLL_SCRIPT = `function run(argv) {
  ObjC.import('CoreGraphics');
  ObjC.bindFunction('CGEventCreateScrollWheelEvent2', ['id', ['id', 'int', 'unsigned int', 'int', 'int', 'int']]);
  const [x, y, dx, dy] = argv.map(Number);
  $.CGEventPost(0, $.CGEventCreateMouseEvent($(), 5, { x, y }, 0));
  $.CGEventPost(0, $.CGEventCreateScrollWheelEvent2($(), 1, 2, dy, dx, 0));
}`;

/** Front-to-back on-screen windows: the first under a point, or the front
 * app's first window. Titles need Screen Recording permission. */
const TARGET_SCRIPT = `function run(argv) {
  ObjC.import('CoreGraphics');
  ObjC.import('AppKit');
  const list = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(1 | 16, 0))) || [];
  const windows = list.filter((w) => w.kCGWindowOwnerName !== 'Window Server' && w.kCGWindowAlpha > 0);
  let found;
  if (argv.length === 2) {
    const x = Number(argv[0]), y = Number(argv[1]);
    found = windows.find((w) => {
      const b = w.kCGWindowBounds;
      return x >= b.X && x < b.X + b.Width && y >= b.Y && y < b.Y + b.Height;
    });
  } else {
    const front = $.NSWorkspace.sharedWorkspace.frontmostApplication;
    found = windows.find((w) => w.kCGWindowOwnerPID === front.processIdentifier && w.kCGWindowLayer === 0)
      || { kCGWindowOwnerName: ObjC.unwrap(front.localizedName) };
  }
  return JSON.stringify({ app: (found && found.kCGWindowOwnerName) || '', title: (found && found.kCGWindowName) || '' });
}`;

const KEY_CODES: Record<string, number> = {
  return: 36,
  enter: 36,
  tab: 48,
  space: 49,
  backspace: 51,
  delete: 51,
  escape: 53,
  esc: 53,
  left: 123,
  right: 124,
  down: 125,
  up: 126,
  home: 115,
  end: 119,
  page_up: 116,
  pageup: 116,
  page_down: 121,
  pagedown: 121,
  f1: 122,
  f2: 120,
  f3: 99,
  f4: 118,
  f5: 96,
  f6: 97,
  f7: 98,
  f8: 100,
  f9: 101,
  f10: 109,
  f11: 103,
  f12: 111,
};
const MODIFIERS: Record<string, string> = {
  cmd: "command down",
  command: "command down",
  super: "command down",
  meta: "command down",
  ctrl: "control down",
  control: "control down",
  alt: "option down",
  option: "option down",
  shift: "shift down",
};

/** "cmd+shift+s" → the AppleScript that presses it. Unknown names are refused. */
export function keyScript(combo: string): { script: string; text: string } {
  const parts = combo
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean);
  const last = parts.pop();
  if (!last) throw new Error("That is not a key.");
  const using = parts.map((part) => {
    const modifier = MODIFIERS[part.toLowerCase()];
    if (!modifier) throw new Error(`"${part}" is not a modifier key.`);
    return modifier;
  });
  const suffix = using.length ? ` using {${using.join(", ")}}` : "";
  const code = KEY_CODES[last.toLowerCase()];
  if (code !== undefined) {
    return { script: `tell application "System Events" to key code ${code}${suffix}`, text: "" };
  }
  if ([...last].length !== 1) throw new Error(`"${last}" is not a key this computer knows.`);
  return {
    script: `on run argv\n tell application "System Events" to keystroke (item 1 of argv)${suffix}\nend run`,
    text: last.toLowerCase(),
  };
}

async function requireAccess(kind: "screen" | "input") {
  const script =
    kind === "screen"
      ? `ObjC.import('CoreGraphics'); String($.CGPreflightScreenCaptureAccess())`
      : `ObjC.import('ApplicationServices'); String($.AXIsProcessTrusted())`;
  const granted = await jxa(script).catch(() => "unknown");
  if (granted === "false" || granted === "0") {
    const pane = kind === "screen" ? "Screen Recording" : "Accessibility";
    throw new Error(
      `Allow LedgerMind under System Settings → Privacy & Security → ${pane}, then try again.`,
    );
  }
}

export function macDriver(workDir: string): ScreenDriver {
  const mouseType = {
    left: { down: 1, up: 2, drag: 6 },
    right: { down: 3, up: 4, drag: 7 },
    middle: { down: 25, up: 26, drag: 27 },
  };
  const buttonNumber = { left: 0, right: 1, middle: 2 };
  return {
    async size() {
      const [width, height] = JSON.parse(
        await jxa(
          `ObjC.import('AppKit'); const f = $.NSScreen.screens.objectAtIndex(0).frame; JSON.stringify([f.size.width, f.size.height])`,
        ),
      ) as [number, number];
      return { width, height };
    },
    async capture(width, region) {
      await requireAccess("screen");
      await mkdir(workDir, { recursive: true });
      const file = join(workDir, "screen.png");
      const area = region
        ? ["-R", `${region.x},${region.y},${region.width},${region.height}`]
        : ["-D", "1"];
      try {
        await run("/usr/sbin/screencapture", ["-x", ...area, "-t", "png", file]);
        await run("/usr/bin/sips", ["--resampleWidth", String(width), file]);
        return await readFile(file);
      } finally {
        await rm(file, { force: true });
      }
    },
    async target(at) {
      const argv = at ? [String(at.x), String(at.y)] : [];
      return JSON.parse(await jxa(TARGET_SCRIPT, ...argv)) as Target;
    },
    async cursor() {
      const [x, y] = JSON.parse(
        await jxa(
          `ObjC.import('CoreGraphics'); const p = $.CGEventGetLocation($.CGEventCreate($())); JSON.stringify([p.x, p.y])`,
        ),
      ) as [number, number];
      return { x, y };
    },
    async mouse(kind, at, button, clicks = 1) {
      await requireAccess("input");
      const type = kind === "move" ? 5 : mouseType[button][kind];
      await jxa(
        MOUSE_SCRIPT,
        String(type),
        String(at.x),
        String(at.y),
        String(buttonNumber[button]),
        String(clicks),
      );
    },
    async type(text) {
      await requireAccess("input");
      await appleScript(
        `on run argv\n tell application "System Events" to keystroke (item 1 of argv)\nend run`,
        text,
      );
    },
    async key(combo) {
      await requireAccess("input");
      const { script, text } = keyScript(combo);
      await appleScript(script, ...(text ? [text] : []));
    },
    async scroll(at, dx, dy) {
      await requireAccess("input");
      await jxa(SCROLL_SCRIPT, String(at.x), String(at.y), String(dx), String(dy));
    },
  };
}

/** Screen control is implemented for macOS; elsewhere it says so. */
export function driverFor(platform: NodeJS.Platform, workDir: string): ScreenDriver {
  if (platform === "darwin") return macDriver(workDir);
  const unavailable = async (): Promise<never> => {
    throw new Error(
      "Screen control is not available on this operating system yet. Use the browser, files or terminal.",
    );
  };
  return {
    size: unavailable,
    capture: unavailable,
    target: unavailable,
    cursor: unavailable,
    mouse: unavailable,
    type: unavailable,
    key: unavailable,
    scroll: unavailable,
  };
}
