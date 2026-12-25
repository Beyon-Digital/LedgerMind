#!/usr/bin/env node
// Manifested artifacts bind the complete installer set to one source commit.
// No release API calls live here; publishing belongs to the final CI job.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { editions, targets } from './desktop-build.mjs';

const formats = Object.freeze({
  'linux-x86_64': [['deb', '.deb'], ['rpm', '.rpm'], ['appimage', '.AppImage']],
  'windows-x86_64': [['msi', '.msi'], ['nsis', '.exe']],
  'macos-aarch64': [['dmg', '.dmg']],
  'macos-x86_64': [['dmg', '.dmg']],
});

/** What an installed app of each kind asks for (tauri-plugin-updater). */
const updateTargets = Object.freeze({
  'linux-x86_64': 'linux-x86_64', 'windows-x86_64': 'windows-x86_64',
  'macos-aarch64': 'darwin-aarch64', 'macos-x86_64': 'darwin-x86_64',
});

/** The official app keeps the plain names it always had. */
const manifestName = (platform, edition) =>
  `${platform}${edition === 'official' ? '' : `-${edition}`}.json`;

/** GitHub turns spaces in an asset's name into dots; names are fixed before that. */
const assetName = (platform, name) => `${platform}-${name.replace(/\s+/g, '-')}`;

/** Versions before 1.0 are previews. */
export const isPreview = (tag) => releaseVersion(tag).startsWith('0.');

export function releaseVersion(tag) {
  const match = /^desktop-v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.exec(tag);
  if (!match || match[0] !== tag) throw new Error('Use a release tag in the form desktop-vX.Y.Z.');
  if (Number(match[1]) > 255 || Number(match[2]) > 255 || Number(match[3]) > 65535) {
    throw new Error('The release version exceeds the Windows MSI limits (255.255.65535).');
  }
  return tag.slice('desktop-v'.length);
}

function sha256(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

function requireSource(source) {
  if (!/^[0-9a-f]{40}$/.test(source)) throw new Error('A full source commit SHA is required.');
}

export function collectArtifacts({ bundleDir, outputDir, platform, source, version, edition = 'official' }) {
  if (!editions.includes(edition)) throw new Error(`Unknown edition: ${edition}`);
  requireSource(source);
  if (!formats[platform]) throw new Error(`Unknown desktop platform: ${platform}`);
  mkdirSync(outputDir, { recursive: true });
  const artifacts = formats[platform].map(([folder, suffix]) => {
    const dir = join(bundleDir, folder);
    const candidates = readdirSync(dir).filter((name) => name.endsWith(suffix));
    if (candidates.length !== 1) {
      throw new Error(`Expected one ${platform} ${suffix} installer, found ${candidates.length}.`);
    }
    const input = join(dir, candidates[0]);
    const stats = statSync(input);
    if (!stats.isFile() || stats.size === 0) throw new Error(`Empty installer: ${input}`);
    const file = assetName(platform, candidates[0]);
    copyFileSync(input, join(outputDir, file));
    return { file, format: folder, bytes: stats.size, sha256: sha256(input), input };
  });
  const updates = collectUpdates({ bundleDir, outputDir, platform, artifacts });
  for (const artifact of artifacts) delete artifact.input;
  const manifest = {
    schema_version: 1, platform, edition, target: targets[platform], source, version, artifacts, updates,
  };
  writeFileSync(join(outputDir, manifestName(platform, edition)), `${JSON.stringify(manifest, null, 2)}\n`);
  return manifest;
}

/** The signed files an installed app updates itself from; none when the build had
 * no update key. On macOS that is an archive of the app, elsewhere the installer. */
function collectUpdates({ bundleDir, outputDir, platform, artifacts }) {
  const signature = (path) => {
    const text = existsSync(path) ? readFileSync(path, 'utf8').trim() : '';
    if (existsSync(path) && !text) throw new Error(`Empty update signature: ${path}`);
    return text;
  };
  if (platform.startsWith('macos-')) {
    const dir = join(bundleDir, 'macos');
    const archives = existsSync(dir) ? readdirSync(dir).filter((name) => name.endsWith('.app.tar.gz')) : [];
    if (archives.length === 0) return [];
    if (archives.length !== 1) throw new Error(`Expected one ${platform} update archive, found ${archives.length}.`);
    const input = join(dir, archives[0]);
    const signed = signature(`${input}.sig`);
    if (!signed) throw new Error(`Unsigned update archive: ${input}`);
    const file = assetName(platform, archives[0]);
    copyFileSync(input, join(outputDir, file));
    return [{ target: updateTargets[platform], file, bytes: statSync(input).size, sha256: sha256(input), signature: signed }];
  }
  return artifacts
    .map(({ input, file, format, bytes, sha256: digest }) => ({
      target: `${updateTargets[platform]}-${format}`, file, bytes, sha256: digest, signature: signature(`${input}.sig`),
    }))
    .filter((update) => update.signature);
}

/** What installed apps read (Tauri's static format). Null when nothing is signed;
 * a release that is signed on some systems only is a mistake, not a choice. */
export function updateManifest({ manifests, tag, repository, date }) {
  const official = manifests.filter((manifest) => manifest.edition === 'official');
  if (official.every((manifest) => !manifest.updates?.length)) return null;
  const platforms = {};
  for (const manifest of official) {
    if (!manifest.updates?.length) throw new Error(`No signed update for ${manifest.platform}.`);
    for (const { target, file, signature } of manifest.updates) {
      platforms[target] = {
        signature,
        url: `https://github.com/${repository}/releases/download/${tag}/${encodeURIComponent(file)}`,
      };
    }
  }
  return { version: releaseVersion(tag), notes: '', pub_date: date, platforms };
}

export function verifyArtifacts({ dir, source, version, expected = ['official'] }) {
  requireSource(source);
  const manifests = [];
  const checksums = [];
  const allowedFiles = new Set(['SHA256SUMS', 'release-manifest.json']);
  const wanted = Object.entries(formats).flatMap(([platform, required]) =>
    expected.map((edition) => [platform, required, edition]));
  for (const [platform, required, edition] of wanted) {
    const manifest = JSON.parse(readFileSync(join(dir, manifestName(platform, edition)), 'utf8'));
    allowedFiles.add(manifestName(platform, edition));
    if (manifest.schema_version !== 1 || manifest.platform !== platform || manifest.edition !== edition ||
        manifest.target !== targets[platform] || manifest.source !== source || manifest.version !== version) {
      throw new Error(`Installer source/version mismatch for ${platform}.`);
    }
    if (!Array.isArray(manifest.artifacts) || manifest.artifacts.length !== required.length) {
      throw new Error(`Incomplete installer set for ${platform}.`);
    }
    for (const [format, suffix] of required) {
      const matching = manifest.artifacts.filter((item) => item.format === format);
      if (matching.length !== 1) throw new Error(`Missing or duplicate ${platform} ${format} installer.`);
      const artifact = matching[0];
      if (typeof artifact.file !== 'string' || artifact.file !== basename(artifact.file) ||
          artifact.file.includes('\\') || !artifact.file.startsWith(`${platform}-`) ||
          !artifact.file.endsWith(suffix)) throw new Error(`Invalid installer filename for ${platform}.`);
      const path = join(dir, artifact.file);
      const stats = statSync(path);
      if (!stats.isFile() || stats.size === 0 || stats.size !== artifact.bytes || sha256(path) !== artifact.sha256) {
        throw new Error(`Installer checksum or size mismatch: ${artifact.file}`);
      }
      if (allowedFiles.has(artifact.file)) throw new Error(`Two editions share a file: ${artifact.file}`);
      checksums.push(`${artifact.sha256}  ${artifact.file}`);
      allowedFiles.add(artifact.file);
    }
    for (const update of manifest.updates ?? []) {
      if (edition !== 'official') throw new Error(`Only the official app updates itself: ${update.file}`);
      if (typeof update.file !== 'string' || update.file !== basename(update.file) || !update.signature ||
          update.file.includes('\\') || !update.file.startsWith(`${platform}-`)) {
        throw new Error(`Invalid update for ${platform}.`);
      }
      const path = join(dir, update.file);
      if (statSync(path).size !== update.bytes || sha256(path) !== update.sha256) {
        throw new Error(`Update checksum or size mismatch: ${update.file}`);
      }
      if (!allowedFiles.has(update.file)) checksums.push(`${update.sha256}  ${update.file}`);
      allowedFiles.add(update.file);
    }
    manifests.push(manifest);
  }
  for (const file of readdirSync(dir)) {
    if (!allowedFiles.has(file)) throw new Error(`Unverified release file: ${file}`);
  }
  writeFileSync(join(dir, 'SHA256SUMS'), `${checksums.join('\n')}\n`);
  writeFileSync(join(dir, 'release-manifest.json'), `${JSON.stringify({ source, version, platforms: manifests }, null, 2)}\n`);
  return manifests;
}

export function verifyRemoteRelease({ dir, source, tag, release, assets }) {
  verifyArtifacts({ dir, source, version: releaseVersion(tag), expected: editions });
  if (release.prerelease !== isPreview(tag)) {
    throw new Error('A version before 1.0 must be marked as a preview, and no other.');
  }
  if (release.draft !== true || release.tag_name !== tag) {
    throw new Error('The verified release must remain a draft with the selected tag.');
  }
  const names = readdirSync(dir).sort();
  if (!Array.isArray(assets) || assets.length !== names.length) {
    throw new Error('Remote draft has a missing or unexpected asset.');
  }
  for (const name of names) {
    const matching = assets.filter((asset) => asset.name === name);
    if (matching.length !== 1) throw new Error(`Missing or duplicate remote asset: ${name}`);
    const [asset] = matching;
    const path = join(dir, name);
    if (asset.state !== 'uploaded' || asset.size !== statSync(path).size ||
        asset.digest !== `sha256:${sha256(path)}`) {
      throw new Error(`Remote asset is incomplete or has different bytes: ${name}`);
    }
  }
  return names.length;
}

function main() {
  const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
  const [command, arg, target, last] = process.argv.slice(2);
  const configPath = join(root, 'apps', 'desktop', 'src-tauri', 'tauri.conf.json');
  if (command === 'version') {
    console.log(releaseVersion(arg));
  } else if (command === 'configure') {
    const config = JSON.parse(readFileSync(configPath, 'utf8'));
    config.version = releaseVersion(arg);
    writeFileSync(configPath, `${JSON.stringify(config, null, 2)}\n`);
  } else if (command === 'collect') {
    if (targets[arg] !== target) throw new Error('Platform and Rust target do not match.');
    const source = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' }).trim();
    const { version } = JSON.parse(readFileSync(configPath, 'utf8'));
    collectArtifacts({
      bundleDir: join(root, 'apps', 'desktop', 'src-tauri', 'target', target, 'release', 'bundle'),
      outputDir: join(root, 'dist', 'desktop', arg), platform: arg, source, version, edition: last,
    });
    console.log(`Verified ${last ?? 'official'} installers for ${arg} at ${source}.`);
  } else if (command === 'verify') {
    const manifests = verifyArtifacts({ dir: resolve(arg), source: process.env.RELEASE_SHA, version: releaseVersion(process.env.RELEASE_TAG), expected: editions });
    console.log(`Verified ${manifests.length} installer sets and their checksums.`);
  } else if (command === 'updates') {
    const { platforms: manifests } = JSON.parse(readFileSync(join(resolve(arg), 'release-manifest.json'), 'utf8'));
    const updates = updateManifest({
      manifests, tag: process.env.RELEASE_TAG, repository: process.env.GITHUB_REPOSITORY, date: new Date().toISOString(),
    });
    if (updates) writeFileSync(target, `${JSON.stringify(updates, null, 2)}\n`);
    console.log(updates ? `Updates for ${Object.keys(updates.platforms).join(', ')}.` : 'This release has no signed updates.');
  } else if (command === 'verify-remote') {
    const count = verifyRemoteRelease({
      dir: resolve(arg), source: process.env.RELEASE_SHA, tag: process.env.RELEASE_TAG,
      release: JSON.parse(readFileSync(target, 'utf8')),
      assets: JSON.parse(readFileSync(last, 'utf8')).flat(),
    });
    console.log(`Verified the exact ${count} uploaded draft assets, including remote sizes and SHA-256 digests.`);
  } else {
    throw new Error('Usage: desktop-artifacts.mjs version|configure TAG; collect PLATFORM TARGET [EDITION]; verify DIRECTORY; updates DIRECTORY FILE; verify-remote DIRECTORY RELEASE_JSON ASSET_PAGES_JSON');
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { main(); } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
