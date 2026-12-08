import assert from "node:assert/strict";
import test from "node:test";
import { keyScript, runComputer, type ScreenDriver } from "../src/tools/computer.ts";

function fake(app = "TextEdit", title = "notes.txt") {
  const log: string[] = [];
  const driver: ScreenDriver = {
    size: async () => ({ width: 2560, height: 1440 }),
    capture: async (width) => {
      log.push(`capture ${width}`);
      return Buffer.from("png");
    },
    target: async (at) =>
      at && at.x > 2000 ? { app: "Google Chrome", title: "Bank" } : { app, title },
    cursor: async () => ({ x: 100, y: 200 }),
    mouse: async (kind, at, button) => void log.push(`${kind} ${button} ${at.x},${at.y}`),
    type: async (text) => void log.push(`type ${text}`),
    key: async (combo) => void log.push(`key ${combo}`),
    scroll: async (at, dx, dy) => void log.push(`scroll ${at.x},${at.y} ${dx},${dy}`),
  };
  return { driver, log };
}

test("screenshot coordinates are scaled to screen points", async () => {
  const { driver, log } = fake();
  const shot = await runComputer(driver, { action: "screenshot" });
  assert.deepEqual(shot.result, { screenshot: "1280x720" });
  await runComputer(driver, { action: "left_click", coordinate: [100, 50] });
  assert.ok(log.includes("down left 200,100") && log.includes("up left 200,100"), log.join("|"));
  await assert.rejects(
    runComputer(driver, { action: "left_click", coordinate: [4000, 1] }),
    /outside/,
  );
});

test("input is refused on LedgerMind, browsers, terminals and security settings", async () => {
  const actions = [
    { action: "left_click", coordinate: [1, 1] },
    { action: "type", text: "x" },
    { action: "key", text: "Return" },
  ];
  for (const app of [
    "ledgermind-desktop",
    "Safari",
    "Google Chrome",
    "Terminal",
    "iTerm2",
    "System Settings",
  ]) {
    const { driver, log } = fake(app);
    for (const action of actions)
      await assert.rejects(runComputer(driver, action), /refused|Use the|for the person/, app);
    assert.deepEqual(log, []);
    await runComputer(driver, { action: "screenshot" });
  }
});

test("a click is judged by the window under it, and by what was approved", async () => {
  const { driver, log } = fake();
  // The window under this point is a browser, whatever is in front.
  await assert.rejects(
    runComputer(driver, { action: "left_click", coordinate: [1100, 10] }),
    /browser tools/,
  );
  await assert.rejects(
    runComputer(driver, {
      action: "left_click_drag",
      start_coordinate: [1, 1],
      coordinate: [1100, 10],
    }),
    /browser tools/,
  );
  await assert.rejects(
    runComputer(driver, { action: "type", text: "x" }, "TextEdit: other.txt"),
    /different window/,
  );
  await assert.rejects(runComputer(driver, { action: "left_mouse_down" }), /needs a coordinate/);
  assert.deepEqual(log, []);
  await runComputer(driver, { action: "type", text: "x" }, "TextEdit: notes.txt");
  assert.deepEqual(log, ["type x"], "and no picture is taken after input");
});

test("the AI SDK tool schema rejects unknown actions and shapes", async () => {
  const { driver, log } = fake();
  await assert.rejects(runComputer(driver, { action: "format_disk" }), /not valid/);
  await assert.rejects(
    runComputer(driver, { action: "left_click", coordinate: ["1", 2] }),
    /not valid/,
  );
  assert.deepEqual(log, []);
});

test("key names map to fixed scripts and typed text is never spliced in", () => {
  assert.match(keyScript("cmd+Return").script, /key code 36 using \{command down\}/);
  const letter = keyScript("ctrl+S");
  assert.equal(letter.text, "s");
  assert.doesNotMatch(letter.script, /"s"/);
  assert.throws(() => keyScript("hyper+x"), /modifier/);
  assert.throws(() => keyScript('"; do shell script "x'), /not a/);
});
