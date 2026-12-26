//! Reads every screen's source for what a screen reader, a finger or a person
//! with large text would miss. Each finding names the file and line.

import * as fs from "node:fs";
import * as path from "node:path";
import * as ts from "typescript";

const PRESSABLE = new Set(["Pressable", "PressableScale", "TouchableOpacity"]);
const FIELD = new Set(["TextField", "TextInput", "SearchField"]);
const PICKER = new Set(["DateField", "DatePicker", "FieldPicker"]);
/** A field that names whatever is inside it. */
const NAMES_ITS_CHILD = new Set(["FormField", "Field"]);
const TARGET = 44;

type Element = ts.JsxOpeningElement | ts.JsxSelfClosingElement;

function sources(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory())
      return entry.name === "node_modules" ? [] : sources(full);
    return /\.tsx$/.test(entry.name) && !/\.test\./.test(entry.name)
      ? [full]
      : [];
  });
}

const isElement = (node: ts.Node): node is Element =>
  ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node);

function props(element: Element): { of: Map<string, string>; spread: boolean } {
  const of = new Map<string, string>();
  let spread = false;
  for (const prop of element.attributes.properties) {
    if (ts.isJsxSpreadAttribute(prop)) spread = true;
    else of.set(prop.name.getText(), prop.initializer?.getText() ?? "true");
  }
  return { of, spread };
}

/** Whether anything inside says something in words. */
function hasWords(element: Element): boolean {
  if (!ts.isJsxOpeningElement(element)) return false;
  let found = false;
  const look = (node: ts.Node) => {
    if (ts.isJsxText(node) && node.text.trim()) found = true;
    if (isElement(node) && /Text$|^Badge$|Row$/.test(node.tagName.getText()))
      found = true;
    if (
      ts.isJsxExpression(node) &&
      /^\{(children|content|heading|label)\b/.test(node.getText())
    )
      found = true;
    if (!found) ts.forEachChild(node, look);
  };
  look(element.parent);
  return found;
}

function insideNamingField(node: ts.Node): boolean {
  for (let up = node.parent; up; up = up.parent)
    if (
      ts.isJsxElement(up) &&
      NAMES_ITS_CHILD.has(up.openingElement.tagName.getText())
    )
      return true;
  return false;
}

function check(element: Element): string[] {
  const tag = element.tagName.getText();
  const { of, spread } = props(element);
  const found: string[] = [];
  const named = of.has("accessibilityLabel") || of.has("label") || spread;
  if (PRESSABLE.has(tag)) {
    if (!of.has("accessibilityRole") && !spread) found.push(`${tag}: no role`);
    if (!named && !hasWords(element)) found.push(`${tag}: no name`);
    const size = /\b(?:minHeight|height): (\d+)\b/.exec(of.get("style") ?? "");
    if (size && Number(size[1]) < TARGET && !of.has("hitSlop"))
      found.push(`${tag}: ${size[1]} points high with no hitSlop`);
  }
  if (tag === "IconButton" && !named) found.push("IconButton: no name");
  if (
    (FIELD.has(tag) || PICKER.has(tag)) &&
    !named &&
    !insideNamingField(element)
  )
    found.push(`${tag}: no name`);
  if (
    /Text$/.test(tag) &&
    of.has("numberOfLines") &&
    !of.has("adjustsFontSizeToFit") &&
    ts.isJsxOpeningElement(element) &&
    element.parent.children.some((child) =>
      /format(Money|Amount)\(/.test(child.getText()),
    )
  )
    found.push(`${tag}: an amount that can be cut`);
  return found;
}

/** Every finding under these folders, as `file:line what`. */
export function scan(folders: readonly string[]): string[] {
  const out: string[] = [];
  for (const file of folders.flatMap(sources)) {
    const text = fs.readFileSync(file, "utf8");
    const source = ts.createSourceFile(
      file,
      text,
      ts.ScriptTarget.Latest,
      true,
      ts.ScriptKind.TSX,
    );
    const visit = (node: ts.Node) => {
      if (isElement(node))
        for (const what of check(node)) {
          const at = source.getLineAndCharacterOfPosition(node.getStart());
          out.push(
            `${path.relative(process.cwd(), file)}:${at.line + 1} ${what}`,
          );
        }
      ts.forEachChild(node, visit);
    };
    visit(source);
    // Something that moves asks first whether the person wants it still.
    // Reanimated's own entrances and exits follow the system by themselves.
    if (
      /\b(withRepeat|withSpring|withTiming|springTo)\(/.test(text) &&
      !/useReducedMotion|reduced\b/.test(text)
    )
      out.push(`${path.relative(process.cwd(), file)} moves without asking`);
  }
  return out;
}
