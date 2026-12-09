import assert from "node:assert/strict";
import test from "node:test";
import { localSchedule, scheduleArgs } from "../src/executor.ts";
import { capResult, MAX_RESULT_CHARS } from "../src/result.ts";

test("a result under the limit goes back unchanged", () => {
  const small = { exit_code: 0, stdout: "x".repeat(1_000) };
  assert.equal(capResult(small), small);
  assert.equal(capResult(undefined), undefined);
  assert.equal(capResult(null), null);
});

test("a result over the limit becomes its start, with a plain note", () => {
  const huge = {
    entries: Array.from({ length: 20_000 }, (_, i) => ({ name: `file-${i}.txt`, bytes: i })),
  };
  const capped = capResult(huge) as {
    truncated: boolean;
    original_chars: number;
    note: string;
    partial: string;
  };
  assert.equal(capped.truncated, true);
  assert.equal(capped.original_chars, JSON.stringify(huge).length);
  assert.ok(capped.original_chars > MAX_RESULT_CHARS);
  assert.match(capped.note, /too large/);
  assert.ok(capped.partial.startsWith('{"entries":[{"name":"file-0.txt"'));
  assert.ok(
    JSON.stringify(capped).length < MAX_RESULT_CHARS / 1.2,
    "what is sent is far below the limit",
  );
});

test("schedule arguments are checked the way the server checks them", () => {
  const good = {
    name: " Daily ",
    instruction: " Look ",
    hour_utc: 23,
    minute_utc: 59,
    weekdays: [7, 1, 7],
  };
  assert.deepEqual(scheduleArgs(good), {
    name: "Daily",
    instruction: "Look",
    hourUtc: 23,
    minuteUtc: 59,
    weekdays: [1, 7],
  });
  for (const bad of [
    { name: "" },
    { name: "x".repeat(81) },
    { instruction: null },
    { instruction: "x".repeat(4_001) },
    { hour_utc: 24 },
    { hour_utc: -1 },
    { hour_utc: "3" },
    { minute_utc: 60 },
    { minute_utc: 1.5 },
    { weekdays: [] },
    { weekdays: [0] },
    { weekdays: [8] },
    { weekdays: "Mon" },
    { weekdays: [1.5] },
  ]) {
    assert.throws(() => scheduleArgs({ ...good, ...bad }), JSON.stringify(bad));
  }
});

test("a schedule's time is shown in the person's own time zone, shifting the day", () => {
  const before = process.env.TZ;
  try {
    process.env.TZ = "Asia/Kolkata";
    // 23:30 UTC on Monday is 05:00 on Tuesday in India.
    assert.match(localSchedule(23, 30, [1]), /^Tue at 0?5:00/);
    assert.match(localSchedule(0, 0, [1, 2, 3, 4, 5, 6, 7]), /^Every day at 0?5:30/);
    assert.match(localSchedule(0, 0, [5, 1, 5]), /^Mon, Fri at/);
    process.env.TZ = "America/Los_Angeles";
    // 03:30 UTC on Monday is Sunday evening in California.
    assert.match(localSchedule(3, 30, [1]), /^Sun at /);
  } finally {
    if (before === undefined) delete process.env.TZ;
    else process.env.TZ = before;
  }
});
