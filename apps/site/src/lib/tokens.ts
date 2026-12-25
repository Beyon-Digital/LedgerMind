import { darkPalette, lightPalette, type SpecPalette } from "@finops/design-tokens";

/** `surface2` -> `--surface-2`, `borderStrong` -> `--border-strong`. */
function cssName(key: string): string {
  return `--${key.replace(/([a-z])([A-Z0-9])/g, "$1-$2").toLowerCase()}`;
}

function declarations(palette: SpecPalette): string {
  return Object.entries(palette)
    .map(([key, value]) => `${cssName(key)}:${value}`)
    .join(";");
}

/**
 * The dark theme, following the system setting. spec.css from
 * @finops/design-tokens carries the light values and a class-switched dark
 * block for the app; the site has no theme switch, so the same dark palette is
 * applied here under `prefers-color-scheme`.
 */
export const darkThemeCss = `@media (prefers-color-scheme: dark){html:root{${declarations(darkPalette)}}}`;

export const themeColor = { light: lightPalette.bg, dark: darkPalette.bg };
export { lightPalette, darkPalette };
