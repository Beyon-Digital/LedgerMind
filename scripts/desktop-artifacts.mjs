#!/usr/bin/env node
// Manifested artifacts bind the complete installer set to one source commit.
// No release API calls live here; publishing belongs to the final CI job.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { targets } from './desktop-build.mjs';

const formats = Object.freeze({
  'linux-x86_64': [['deb', '.deb'], ['rpm', '.rpm'], ['appimage', '.AppImage']],
  'windows-x86_64': [['msi', '.msi'], ['nsis', '.exe']],
  'macos-aarch64': [['dmg', '.dmg']],
  'macos-x86_64': [['dmg', '.dmg']],
});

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

export function collectArtifacts({ bundleDir, outputDir, platform, source, version }) {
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
    const file = `${platform}-${candidates[0]}`;
    copyFileSync(input, join(outputDir, file));
    return { file, format: folder, bytes: stats.size, sha256: sha256(input) };
  });
  const manifest = { schema_version: 1, platform, target: targets[platform], source, version, artifacts };
  writeFileSync(join(outputDir, `${platform}.json`), `${JSON.stringify(manifest, null, 2)}\n`);
  return manifest;
}

export function verifyArtifacts({ dir, source, version }) {
  requireSource(source);
  const manifests = [];
  const checksums = [];
  const allowedFiles = new Set(['SHA256SUMS', 'release-manifest.json']);
  for (const [platform, required] of Object.entries(formats)) {
    const manifest = JSON.parse(readFileSync(join(dir, `${platform}.json`), 'utf8'));
    allowedFiles.add(`${platform}.json`);
    if (manifest.schema_version !== 1 || manifest.platform !== platform ||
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
      checksums.push(`${artifact.sha256}  ${artifact.file}`);
      allowedFiles.add(artifact.file);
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
  verifyArtifacts({ dir, source, version: releaseVersion(tag) });
  if (release.draft !== true || release.tag_name !== tag) {
    throw new Error('The verified release must remain a draft with the selected tag.');
  }
  const expected = readdirSync(dir).sort();
  if (!Array.isArray(assets) || assets.length !== expected.length) {
    throw new Error('Remote draft has a missing or unexpected asset.');
  }
  for (const name of expected) {
    const matching = assets.filter((asset) => asset.name === name);
    if (matching.length !== 1) throw new Error(`Missing or duplicate remote asset: ${name}`);
    const [asset] = matching;
    const path = join(dir, name);
    if (asset.state !== 'uploaded' || asset.size !== statSync(path).size ||
        asset.digest !== `sha256:${sha256(path)}`) {
      throw new Error(`Remote asset is incomplete or has different bytes: ${name}`);
    }
  }
  return expected.length;
}

function main() {
  const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
  const [command, arg, target, assetsPath] = process.argv.slice(2);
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
      outputDir: join(root, 'dist', 'desktop', arg), platform: arg, source, version,
    });
    console.log(`Verified installers for ${arg} at ${source}.`);
  } else if (command === 'verify') {
    const manifests = verifyArtifacts({ dir: resolve(arg), source: process.env.RELEASE_SHA, version: releaseVersion(process.env.RELEASE_TAG) });
    console.log(`Verified all ${manifests.length} desktop platforms and installer checksums.`);
  } else if (command === 'verify-remote') {
    const count = verifyRemoteRelease({
      dir: resolve(arg), source: process.env.RELEASE_SHA, tag: process.env.RELEASE_TAG,
      release: JSON.parse(readFileSync(target, 'utf8')),
      assets: JSON.parse(readFileSync(assetsPath, 'utf8')).flat(),
    });
    console.log(`Verified the exact ${count} uploaded draft assets, including remote sizes and SHA-256 digests.`);
  } else {
    throw new Error('Usage: desktop-artifacts.mjs version|configure TAG; collect PLATFORM TARGET; verify DIRECTORY; verify-remote DIRECTORY RELEASE_JSON ASSET_PAGES_JSON');
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { main(); } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
