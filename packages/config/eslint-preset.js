/**
 * @finops/config — Shared ESLint preset.
 *
 * Single source of truth for lint rules across every Node workspace member.
 * Consume from a workspace package's ESLint config via `extends`/`require`:
 *
 *   // .eslintrc.js
 *   module.exports = {
 *     root: true,
 *     extends: ["@finops/config/eslint-preset"],
 *   };
 *
 * The preset uses ESLint's classic (eslintrc) format so it can be shared by
 * `extends`. It intentionally keeps the rule set lean for the scaffold; later
 * phases can layer framework-specific configs (e.g. Next.js) on top.
 */

/** @type {import("eslint").Linter.Config} */
module.exports = {
  root: false,
  env: {
    browser: true,
    es2022: true,
    node: true,
  },
  parserOptions: {
    ecmaVersion: 2022,
    sourceType: "module",
    ecmaFeatures: {
      jsx: true,
    },
  },
  extends: ["eslint:recommended"],
  ignorePatterns: [
    "node_modules/",
    "dist/",
    ".next/",
    "target/",
    "build/",
    "coverage/",
  ],
  rules: {
    "no-unused-vars": ["warn", { argsIgnorePattern: "^_", varsIgnorePattern: "^_" }],
    "no-console": "off",
    "prefer-const": "error",
    eqeqeq: ["error", "smart"],
  },
};
