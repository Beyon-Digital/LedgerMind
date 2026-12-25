//! The customer's page must never load the workspace app or its data. This
//! follows every import from its entry and names what it may reach.

import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = resolve(__dirname, "..");

function imports(file: string): string[] {
  const text = readFileSync(file, "utf8");
  return [...text.matchAll(/(?:from|import)\s*\(?\s*"([^"]+)"/g)].map((found) => found[1]!);
}

function locate(from: string, name: string): string | null {
  const base = resolve(dirname(from), name);
  for (const candidate of [base, `${base}.ts`, `${base}.tsx`, `${base}/index.ts`]) {
    if (existsSync(candidate) && statSync(candidate).isFile()) return candidate;
  }
  return null;
}

/** Every file reached from `entry`, and every package. */
function reach(entry: string): { files: string[]; packages: string[] } {
  const files = new Set<string>();
  const packages = new Set<string>();
  const queue = [entry];
  for (let file = queue.pop(); file; file = queue.pop()) {
    if (files.has(file)) continue;
    files.add(file);
    if (file.endsWith(".css")) continue;
    for (const name of imports(file)) {
      if (!name.startsWith(".")) packages.add(name);
      else {
        const found = locate(file, name);
        expect(found, `${name} from ${file}`).not.toBeNull();
        queue.push(found!);
      }
    }
  }
  return {
    files: [...files].map((file) => relative(SRC, file)).sort(),
    packages: [...packages].sort(),
  };
}

describe("the customer's page", () => {
  const { files, packages } = reach(resolve(SRC, "public-document/main.tsx"));

  it("reaches only its own files, dates and the server's address", () => {
    const outside = files.filter((file) => !file.startsWith("public-document/"));
    expect(outside).toEqual(["lib/dates.ts", "lib/runtime-config.ts", "tailwind.css"]);
  });

  it("uses no workspace package", () => {
    expect(packages).toEqual([
      "@finops/api-client",
      "@fontsource-variable/inter",
      "react",
      "react-dom/client",
      "toqr",
    ]);
  });

  it("takes only the public calls from the shared client", () => {
    for (const file of files.filter((name) => /\.tsx?$/.test(name))) {
      const text = readFileSync(resolve(SRC, file), "utf8");
      const taken = [
        ...text.matchAll(/import\s*(type\s*)?\{([^}]*)\}\s*from "@finops\/api-client"/g),
      ];
      for (const [, typesOnly, names] of taken) {
        const values = names!
          .split(",")
          .map((name) => name.trim())
          .filter((name) => name && !name.startsWith("type "));
        if (!typesOnly) expect(values, file).toEqual(["publicDocumentApi"]);
      }
    }
  });

  it("is chosen before either app is loaded", () => {
    const entry = readFileSync(resolve(SRC, "entry.ts"), "utf8");
    expect(entry).not.toMatch(/^import /m);
    expect(imports(resolve(SRC, "entry.ts")).sort()).toEqual(["./main", "./public-document/main"]);
  });
});
