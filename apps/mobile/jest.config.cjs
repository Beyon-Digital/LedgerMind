const { dirname } = require("node:path");

// Resolve from this workspace: npm may hoist native dependencies to the root
// while retaining mobile's React 19 beside the app. Neither location is fixed.
const packageDirectory = (name) =>
  dirname(require.resolve(`${name}/package.json`, { paths: [__dirname] }));

module.exports = {
  preset: "jest-expo",
  transformIgnorePatterns: [
    "/node_modules/(?!(.pnpm|react-native|@react-native|@react-native-community|expo|@expo|@expo-google-fonts|react-navigation|@react-navigation|@sentry/react-native|native-base|standard-navigation|react-native-svg|react-native-drawer-layout|@tanstack/react-query))",
    "/node_modules/react-native-reanimated/plugin/",
    "/node_modules/@react-native/babel-preset/",
  ],
  moduleNameMapper: {
    "^@finops/ui-native$": "<rootDir>/../../packages/ui-native/src/index.ts",
    "^@finops/api-client$": "<rootDir>/../../packages/api-client/src/index.ts",
    "^@finops/design-tokens$":
      "<rootDir>/../../packages/design-tokens/src/index.ts",
    "^@finops/icons$": "<rootDir>/../../packages/icons/src/index.ts",
    "^react$": packageDirectory("react"),
    "^react/(.*)$": `${packageDirectory("react")}/$1`,
    "^react-native$": packageDirectory("react-native"),
    "^react-native-svg$": packageDirectory("react-native-svg"),
    "^react-test-renderer$": packageDirectory("react-test-renderer"),
  },
};
