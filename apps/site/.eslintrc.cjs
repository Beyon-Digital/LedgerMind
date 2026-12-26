/**
 * @finops/site — ESLint config. Shares the workspace baseline from
 * @finops/config and adds the Astro parser for `.astro` files.
 */

/** @type {import("eslint").Linter.Config} */
module.exports = {
  root: true,
  extends: [
    require.resolve("@finops/config/eslint-preset"),
    "plugin:@typescript-eslint/recommended",
    "plugin:astro/recommended",
  ],
  parser: "@typescript-eslint/parser",
  parserOptions: { ecmaVersion: 2022, sourceType: "module" },
  plugins: ["@typescript-eslint"],
  ignorePatterns: ["dist/", ".astro/"],
  overrides: [
    {
      files: ["*.astro"],
      parser: "astro-eslint-parser",
      parserOptions: { parser: "@typescript-eslint/parser", extraFileExtensions: [".astro"] },
    },
    {
      // Astro's generated types are pulled in by reference, as its own template does.
      files: ["*.d.ts"],
      rules: { "@typescript-eslint/triple-slash-reference": "off" },
    },
  ],
};
