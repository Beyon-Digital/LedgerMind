// Internal link check over the built site. Every href and src that points
// inside the site must resolve to a file in dist/, and every #fragment must
// match an id on the page it points at. External links are not requested.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const dist = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../dist");
const SITE_ORIGIN = "https://ledgerminds.site";

if (!existsSync(dist)) {
  console.error("check-links: dist/ not found. Run the build first.");
  process.exit(2);
}

function htmlFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const full = path.join(dir, name);
    if (statSync(full).isDirectory()) return htmlFiles(full);
    return name.endsWith(".html") ? [full] : [];
  });
}

function resolveTarget(pathname) {
  const clean = decodeURIComponent(pathname);
  const direct = path.join(dist, clean);
  if (clean.endsWith("/")) return path.join(direct, "index.html");
  if (existsSync(direct) && statSync(direct).isDirectory()) return path.join(direct, "index.html");
  return direct;
}

const idCache = new Map();
function idsOf(file) {
  if (!idCache.has(file)) {
    const html = readFileSync(file, "utf8");
    idCache.set(file, new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((match) => match[1])));
  }
  return idCache.get(file);
}

const problems = [];
let checked = 0;
const files = htmlFiles(dist);

for (const file of files) {
  const html = readFileSync(file, "utf8");
  const pageUrl = new URL(
    "/" +
      path
        .relative(dist, file)
        .split(path.sep)
        .join("/")
        .replace(/index\.html$/, ""),
    SITE_ORIGIN,
  );
  const refs = [...html.matchAll(/\s(?:href|src)="([^"]*)"/g)].map((match) => match[1]);
  // Open Graph and canonical addresses are absolute; check those that point at this site too.
  const metas = [...html.matchAll(/<meta property="og:(?:image|url)" content="([^"]*)"/g)].map(
    (match) => match[1],
  );

  for (const ref of [...refs, ...metas]) {
    if (ref === "" || /^(mailto:|tel:|data:)/.test(ref)) continue;
    const url = new URL(ref.replaceAll("&amp;", "&"), pageUrl);
    if (url.origin !== SITE_ORIGIN) continue;
    checked += 1;
    const target = resolveTarget(url.pathname);
    const from = path.relative(dist, file);
    if (!existsSync(target)) {
      problems.push(`${from}: ${ref} -> missing ${path.relative(dist, target)}`);
      continue;
    }
    if (url.hash && target.endsWith(".html") && !idsOf(target).has(url.hash.slice(1))) {
      problems.push(`${from}: ${ref} -> no element with id "${url.hash.slice(1)}"`);
    }
  }
}

if (problems.length > 0) {
  console.error(`check-links: ${problems.length} broken internal link(s):`);
  for (const problem of problems) console.error(`  ${problem}`);
  process.exit(1);
}
console.log(`check-links: ${checked} internal links across ${files.length} pages, none broken.`);
