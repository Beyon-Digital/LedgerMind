import fs from "fs";
import path from "path";

// A page that waits shows the outline of what is coming (components/skeletons).
// A spinner stays inside the control that was pressed.
const INSIDE_A_CONTROL = [
  "components/document-source.tsx",
  "components/sign-in-button.tsx",
];

const files = (folder: string): string[] =>
  fs.readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
    const at = path.join(folder, entry.name);
    return entry.isDirectory() ? files(at) : at.endsWith(".tsx") ? [at] : [];
  });

it("has no spinner on a screen", () => {
  const src = path.join(__dirname, "../src");
  const spinning = files(src)
    .filter((file) =>
      /<(Spinner|ActivityIndicator)\b/.test(fs.readFileSync(file, "utf8")),
    )
    .map((file) => path.relative(src, file).split(path.sep).join("/"));
  expect(spinning.sort()).toEqual(INSIDE_A_CONTROL);
});
