// Learn more: https://docs.expo.dev/guides/monorepos/
const { getDefaultConfig } = require("expo/metro-config");
const path = require("path");

const projectRoot = __dirname;
const workspaceRoot = path.resolve(projectRoot, "../..");

const config = getDefaultConfig(projectRoot);

// Watch the monorepo root so Metro sees packages/* changes.
config.watchFolders = [workspaceRoot];
// Resolve deps from the workspace root first (hoisted install), then the
// app's own node_modules.
config.resolver.nodeModulesPaths = [
  path.resolve(workspaceRoot, "node_modules"),
  path.resolve(projectRoot, "node_modules"),
];
// Constrain resolution to the workspace so stray packages never shadow.
config.resolver.disableHierarchicalLookup = false;

module.exports = config;
