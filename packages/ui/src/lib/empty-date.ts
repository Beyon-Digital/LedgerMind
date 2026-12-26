/** Marks a date box that holds no date. WebKit (Safari and the Mac app) draws
 * today's date in such a box, which reads as if it were filled in; the web app's
 * stylesheet hides it by this mark. */
export function isEmptyDate(type: string | undefined, value: unknown): true | undefined {
  return type === "date" && value === "" ? true : undefined;
}
