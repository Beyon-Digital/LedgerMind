const preset = require("@finops/config/prettier-preset");

/** @type {import("prettier").Config} */
module.exports = {
  ...preset,
  plugins: ["prettier-plugin-astro"],
  overrides: [{ files: "*.astro", options: { parser: "astro" } }],
};
