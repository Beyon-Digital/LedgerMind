//! Every link in the app opens a page that exists.

import { readFileSync, readdirSync } from "node:fs";
import { join, relative } from "node:path";

const SRC = join(__dirname, "../src");

const files = (dir: string): string[] =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory()
      ? files(join(dir, entry.name))
      : /\.tsx?$/.test(entry.name)
        ? [join(dir, entry.name)]
        : [],
  );

/** "/money/bills/[id]" for each page, without its groups. */
const pages = files(join(SRC, "app"))
  .map((file) => `/${relative(join(SRC, "app"), file)}`)
  .filter((file) => !/_layout|\+not-found/.test(file))
  .map((file) =>
    file
      .replace(/\.tsx$/, "")
      .replace(/\/\([^)]*\)/g, "")
      .replace(/\/index$/, ""),
  );
const opens = (path: string) =>
  pages.some((page) =>
    new RegExp(`^${page.replace(/\[[^\]]+\]/g, "[^/]+")}$`).test(path),
  );

const LINK =
  /(?:router\s*\.(?:push|replace|navigate)\(|href=\{?|pathname:|route:)\s*(["'`])(\/[^"'`]*)\1/g;

it("opens a page that exists", () => {
  const links = files(SRC).flatMap((file) =>
    [...readFileSync(file, "utf8").matchAll(LINK)].map((match) => ({
      file: relative(SRC, file),
      path: match[2]!
        .replace(/\$\{[^}]*\}/g, "x")
        .replace(/\/\([^)]*\)/g, "")
        .split("?")[0]!,
    })),
  );
  expect(links.length).toBeGreaterThan(80);
  expect(links.filter(({ path }) => path !== "/" && !opens(path))).toEqual([]);
});
