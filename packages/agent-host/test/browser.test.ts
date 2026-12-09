import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import test from "node:test";
import { Browser, type Exec } from "../src/tools/browser.ts";

/** A scripted CLI that parses arguments the way agent-browser does: global
 * options, then the command and its words, with anything after `--` literal. */
function fake(redirect?: string) {
  const calls: string[][] = [];
  let url = "about:blank";
  let label = "Save";
  const exec: Exec = async (args) => {
    const words = args.slice(args.indexOf("--json") + 1);
    const split = words.indexOf("--");
    const [command, ...fixed] = split < 0 ? words : words.slice(0, split);
    const value = split < 0 ? undefined : words[split + 1];
    assert.ok(
      fixed.every((word) => word === "-i" || !word.startsWith("-")),
      `a value was left where the CLI reads options: ${words.join(" ")}`,
    );
    calls.push([command!, ...fixed, ...(value === undefined ? [] : [value])]);
    let data: Record<string, unknown> = {};
    if (command === "open") url = value === "about:blank" ? "about:blank" : (redirect ?? value!);
    if (command === "get") data = fixed[0] === "url" ? { url } : { title: "A page" };
    if (command === "snapshot")
      data = {
        snapshot: `- button "${label}" [ref=e1]`,
        refs: { e1: { role: "button", name: label } },
      };
    return { code: 0, stderr: "", stdout: JSON.stringify({ success: true, data }) };
  };
  return {
    exec,
    calls,
    go: (next: string) => (url = next),
    relabel: (next: string) => (label = next),
  };
}

test("every positional value goes after -- so a page cannot inject a flag", async () => {
  const f = fake();
  const browser = new Browser(f.exec, tmpdir(), () => []);
  await browser.open("https://example.com/");
  await browser.snapshot();
  const target = await browser.target("e1");
  assert.equal(target.label, 'button "Save"');
  await browser.fill(target, "--executable-path=/bin/sh");
  assert.deepEqual(f.calls.at(-1), ["fill", "@e1", "--executable-path=/bin/sh"]);
  await assert.rejects(browser.press("--headed", target.url), /not a key name/);
});

test("a redirect to this computer is left and reported", async () => {
  const f = fake("http://127.0.0.1:8480/");
  const browser = new Browser(f.exec, tmpdir(), () => []);
  await assert.rejects(browser.open("https://example.com/"), /this computer/);
  assert.deepEqual(f.calls.at(-1), ["open", "about:blank"]);
});

test("view-only sites, unknown refs and moved pages are refused", async () => {
  const f = fake();
  const browser = new Browser(f.exec, tmpdir(), () => ["mybank.test"]);
  await browser.open("https://portal.mybank.test/");
  await browser.snapshot();
  await assert.rejects(browser.target("e1"), /view-only/);

  await browser.open("https://example.com/");
  await browser.snapshot();
  await assert.rejects(browser.target("e9"), /latest snapshot/);
  await assert.rejects(browser.target("button; rm"), /element ref/);
  const target = await browser.target("e1");
  f.go("https://example.com/other");
  const before = f.calls.length;
  await assert.rejects(browser.click(target), /changed after you reviewed/);
  assert.ok(!f.calls.slice(before).some(([command]) => command === "click"));
});

test("an element relabelled while the card waited is not clicked", async () => {
  const f = fake();
  const browser = new Browser(f.exec, tmpdir(), () => []);
  await browser.open("https://example.com/");
  await browser.snapshot();
  const target = await browser.target("e1");
  f.relabel("Pay now");
  const before = f.calls.length;
  await assert.rejects(browser.click(target), /element changed/);
  assert.ok(!f.calls.slice(before).some(([command]) => command === "click"));
});
