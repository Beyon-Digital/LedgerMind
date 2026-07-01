/**
 * @finops/config — Shared Prettier preset.
 *
 * Single source of truth for formatting options across every Node workspace
 * member. Consume from a workspace package's Prettier config via `import`/
 * `require`:
 *
 *   // prettier.config.js
 *   module.exports = require("@finops/config/prettier-preset");
 *
 * or, extending it:
 *
 *   const preset = require("@finops/config/prettier-preset");
 *   module.exports = { ...preset, printWidth: 100 };
 */

/** @type {import("prettier").Config} */
module.exports = {
  semi: true,
  singleQuote: false,
  trailingComma: "all",
  printWidth: 100,
  tabWidth: 2,
  useTabs: false,
  bracketSpacing: true,
  arrowParens: "always",
  endOfLine: "lf",
};
