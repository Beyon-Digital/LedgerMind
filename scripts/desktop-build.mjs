#!/usr/bin/env node
// Cross-platform npm build shim. A missing sidecar or failed Tauri process is
// a failed build, including under Windows npm's cmd.exe shell.
import { execFileSync, spawnSync } from 'node:child_process';
import { rmSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const targets = Object.freeze({
  'linux-x86_64': 'x86_64-unknown-linux-gnu',
  'windows-x86_64': 'x86_64-pc-windows-msvc',
  'macos-aarch64': 'aarch64-apple-darwin',
  'macos-x86_64': 'x86_64-apple-darwin',
});

/** The official app, and the open source one: the same code under its own name
 * and identifier, with none of our services set up. */
export const editions = Object.freeze(['official', 'community']);

/** Values only the official app may be built with. */
const OFFICIAL_ONLY = [
  'LEDGERMIND_AUTH_ISSUER_URL', 'LEDGERMIND_AUTH_CLIENT_ID', 'LEDGERMIND_AUTH_AUDIENCE',
  'TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD', 'DESKTOP_UPDATE_PUBLIC_KEY',
];

/** Where installed apps look for a newer version: a file on a release of its own
 * that every desktop release replaces. */
export const updateAddress = (repository) =>
  `https://github.com/${repository}/releases/download/desktop-updates/latest.json`;

/** Take `--edition` out of the arguments; the rest is Tauri's. */
export function takeEdition(args) {
  const rest = [];
  let edition = 'official';
  for (let index = 0; index < args.length; index += 1) {
    if (args[index] === '--edition') edition = args[++index];
    else rest.push(args[index]);
  }
  if (!editions.includes(edition)) throw new Error(`Unknown edition: ${edition}`);
  return { edition, rest };
}

/** What an edition is built with. The official app updates itself only when both
 * halves of the update key are there: one alone would make a broken promise. */
export function editionBuild(edition, environment) {
  const env = { ...environment };
  if (edition === 'community') {
    for (const name of OFFICIAL_ONLY) delete env[name];
    return { env, configs: ['src-tauri/community.conf.json'], updates: false };
  }
  const key = (env.DESKTOP_UPDATE_PUBLIC_KEY || '').trim();
  const updates = Boolean(key && env.TAURI_SIGNING_PRIVATE_KEY);
  if (!updates && (key || env.TAURI_SIGNING_PRIVATE_KEY)) {
    throw new Error('The update key is incomplete: both the public and the private half are needed.');
  }
  if (!updates) return { env, configs: [], updates };
  if (!/^[\w.-]+\/[\w.-]+$/.test(env.GITHUB_REPOSITORY || '')) {
    throw new Error('GITHUB_REPOSITORY must name the repository that publishes updates.');
  }
  return {
    env,
    configs: [JSON.stringify({
      bundle: { createUpdaterArtifacts: true },
      plugins: { updater: { pubkey: key, endpoints: [updateAddress(env.GITHUB_REPOSITORY)] } },
    })],
    updates,
  };
}

export function resolveTarget(args, environmentTarget, host) {
  const explicit = [];
  for (let index = 0; index < args.length; index += 1) {
    if (args[index] === '--target') explicit.push(args[++index]);
    else if (args[index].startsWith('--target=')) explicit.push(args[index].slice(9));
  }
  if (explicit.length > 1 || (explicit.length === 1 && !explicit[0])) {
    throw new Error('Pass exactly one value for --target.');
  }
  const target = explicit[0] || environmentTarget || host;
  if (!Object.values(targets).includes(target)) {
    throw new Error(`No pinned desktop runtime is available for target ${target}.`);
  }
  return target;
}

export function verifyInputs(tauriDir, target) {
  const extension = target.includes('windows') ? '.exe' : '';
  const sidecar = join(tauriDir, 'binaries', `ledgermind-local-${target}${extension}`);
  const index = join(tauriDir, 'web', 'index.html');
  const agent = [
    join(tauriDir, 'binaries', `ledgermind-agent-node-${target}${extension}`),
    join(tauriDir, 'binaries', `agent-browser-${target}${extension}`),
    join(tauriDir, 'agent-host', 'agent-host.mjs'),
  ];
  for (const path of [sidecar, index, ...agent]) {
    let stats;
    try { stats = statSync(path); } catch { /* descriptive error below */ }
    if (!stats?.isFile() || stats.size === 0) {
      throw new Error(`Missing desktop build input: ${path}. Run npm -w @finops/desktop run prepare-runtime first.`);
    }
  }
  return { sidecar, webDir: join(tauriDir, 'web') };
}

export function resetBundleOutput(tauriDir, target, debug = false) {
  if (!Object.values(targets).includes(target)) throw new Error(`Unsupported bundle target: ${target}`);
  // Dependency caches may contain older installers. Keep Cargo compilation
  // artifacts while ensuring collection can only see this build's installers.
  rmSync(join(tauriDir, 'target', target, debug ? 'debug' : 'release', 'bundle'), {
    recursive: true, force: true,
  });
}

/** GitHub exports unavailable optional secrets as empty strings. Tauri
 * treats a present APPLE_CERTIFICATE as a request to import a PKCS#12 file,
 * even when its value is empty. Keep explicit ad-hoc signing and all supplied
 * credential bytes, but omit unavailable options from the child process. */
export function desktopBuildEnvironment(environment) {
  const result = { ...environment };
  for (const name of [
    'APPLE_CERTIFICATE', 'APPLE_CERTIFICATE_PASSWORD', 'APPLE_SIGNING_IDENTITY',
    'APPLE_ID', 'APPLE_PASSWORD', 'APPLE_TEAM_ID', ...OFFICIAL_ONLY,
  ]) {
    if (result[name] === '') delete result[name];
  }
  return result;
}

export function build() {
  const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
  const desktop = join(root, 'apps', 'desktop');
  const { edition, rest: args } = takeEdition(process.argv.slice(2));
  const { env, configs } = editionBuild(edition, desktopBuildEnvironment(process.env));
  const host = execFileSync('rustc', ['--print', 'host-tuple'], {
    cwd: desktop, encoding: 'utf8',
  }).trim();
  const target = resolveTarget(args, process.env.CARGO_BUILD_TARGET, host);
  verifyInputs(join(desktop, 'src-tauri'), target);
  resetBundleOutput(join(desktop, 'src-tauri'), target, args.includes('--debug'));
  if (!args.some((arg) => arg === '--target' || arg.startsWith('--target='))) {
    args.push('--target', target);
  }
  for (const config of configs) args.push('--config', config);
  const require = createRequire(join(desktop, 'package.json'));
  const cli = require.resolve('@tauri-apps/cli/tauri.js');
  const result = spawnSync(process.execPath, [cli, 'build', ...args, '--', '--locked'], {
    cwd: desktop,
    stdio: 'inherit',
    env: {
      ...env,
      CARGO_INCREMENTAL: '0',
      CARGO_TARGET_DIR: join(desktop, 'src-tauri', 'target'),
    },
  });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { build(); } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
