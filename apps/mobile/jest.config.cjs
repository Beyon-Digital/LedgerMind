const { dirname } = require("node:path");

// Resolve from this workspace: npm may hoist native dependencies to the root
// while retaining mobile's React 19 beside the app. Neither location is fixed.
const packageDirectory = (name) =>
  dirname(require.resolve(`${name}/package.json`, { paths: [__dirname] }));

module.exports = {
  preset: "jest-expo",
  // The native kit has no runner of its own; its tests sit beside its parts.
  roots: ["<rootDir>", "<rootDir>/../../packages/ui-native/src"],
  setupFiles: [
    "react-native-gesture-handler/jestSetup",
    "<rootDir>/test-support/usual-text.js",
  ],
  transformIgnorePatterns: [
    "/node_modules/(?!(.pnpm|react-native|@react-native|@react-native-community|expo|@expo|@expo-google-fonts|react-navigation|@react-navigation|@sentry/react-native|native-base|standard-navigation|react-native-svg|react-native-drawer-layout|@tanstack/react-query))",
    "/node_modules/react-native-reanimated/plugin/",
    "/node_modules/@react-native/babel-preset/",
  ],
  moduleNameMapper: {
    "/assets/tab-icons/.*\\.png$": "<rootDir>/test-support/image.js",
    "^@finops/ui-native$": "<rootDir>/../../packages/ui-native/src/index.ts",
    "^@finops/api-client$": "<rootDir>/../../packages/api-client/src/index.ts",
    "^@finops/design-tokens$":
      "<rootDir>/../../packages/design-tokens/src/index.ts",
    "^@finops/icons$": "<rootDir>/../../packages/icons/src/index.ts",
    "^react$": packageDirectory("react"),
    "^react/(.*)$": `${packageDirectory("react")}/$1`,
    "^react-native$": packageDirectory("react-native"),
    "^react-native-svg$": packageDirectory("react-native-svg"),
    // The shared package imports these from outside this app's node_modules.
    "^@react-native-community/datetimepicker$":
      "<rootDir>/test-support/datetimepicker.tsx",
    "^@testing-library/react-native$": packageDirectory(
      "@testing-library/react-native",
    ),
    "^react-native-gesture-handler$": packageDirectory(
      "react-native-gesture-handler",
    ),
    "^react-native-safe-area-context$": packageDirectory(
      "react-native-safe-area-context",
    ),
    // Reanimated needs the native worklets runtime and haptics need a device:
    // tests get a settled-at-once stand-in and a recording no-op.
    "^react-native-reanimated$": "<rootDir>/test-support/reanimated-mock.tsx",
    "^expo-haptics$": "<rootDir>/test-support/haptics-mock.ts",
    // Native controls and symbols need a device; tests get plain stand-ins.
    "^@expo/ui(/(swift-ui|swift-ui/modifiers|community/segmented-control))?$":
      "<rootDir>/test-support/expo-ui.tsx",
    "^expo-symbols$": "<rootDir>/test-support/expo-symbols.tsx",
    "^react-test-renderer$": packageDirectory("react-test-renderer"),
  },
};
