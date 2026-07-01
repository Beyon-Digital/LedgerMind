/**
 * @finops/web — ESLint config.
 *
 * Consumes the shared baseline from @finops/config so lint rules are not
 * redefined locally (Requirements 2.6, 10.4). `require.resolve` is used so
 * ESLint's shareable-config name normalization does not mangle the scoped
 * subpath. A TypeScript parser/plugin is layered on top, mirroring the
 * @finops/ui package convention.
 */

/** @type {import("eslint").Linter.Config} */
module.exports = {
  root: true,
  extends: [
    require.resolve("@finops/config/eslint-preset"),
    "plugin:@typescript-eslint/recommended",
  ],
  parser: "@typescript-eslint/parser",
  parserOptions: {
    ecmaVersion: 2022,
    sourceType: "module",
    ecmaFeatures: { jsx: true },
  },
  plugins: ["@typescript-eslint"],
  ignorePatterns: [".next/", "next-env.d.ts"],
};
