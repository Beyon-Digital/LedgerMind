import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { desktopBuildEnvironment, editionBuild, editions, resetBundleOutput, resolveTarget, takeEdition, targets, updateAddress, verifyInputs } from './desktop-build.mjs';
import { collectArtifacts, isPreview, releaseVersion, updateManifest, verifyArtifacts, verifyRemoteRelease } from './desktop-artifacts.mjs';

const source = 'a'.repeat(40);
const version = '0.2.0';
function fixture(t) {
  const dir = mkdtempSync(join(tmpdir(), 'ledgermind-desktop-test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test('desktop release tags reject shell syntax, branches, malformed versions and MSI overflow', () => {
  assert.equal(releaseVersion('desktop-v0.2.0'), '0.2.0');
  for (const tag of ['v0.2.0', 'main', 'desktop-v1.2', 'desktop-v01.2.3', 'desktop-v1.2.3\n',
    'desktop-v1.2.3;echo test', 'desktop-v256.0.0', 'desktop-v1.256.0', 'desktop-v1.2.65536']) {
    assert.throws(() => releaseVersion(tag), undefined, tag);
  }
});

test('target selection obeys explicit target and rejects unsupported or ambiguous targets', () => {
  assert.equal(resolveTarget(['--target', targets['macos-aarch64']], undefined, targets['linux-x86_64']), targets['macos-aarch64']);
  assert.equal(resolveTarget([], targets['windows-x86_64'], targets['linux-x86_64']), targets['windows-x86_64']);
  assert.throws(() => resolveTarget(['--target'], undefined, targets['linux-x86_64']));
  assert.throws(() => resolveTarget(['--target', targets['linux-x86_64'], '--target', targets['macos-x86_64']], undefined, ''));
  assert.throws(() => resolveTarget([], undefined, 'aarch64-unknown-linux-gnu'));
});

test('empty optional Apple secrets cannot trigger certificate import or notarization in PR builds', () => {
  const source = Object.freeze({
    APPLE_CERTIFICATE: '', APPLE_CERTIFICATE_PASSWORD: '',
    APPLE_SIGNING_IDENTITY: '-', APPLE_ID: '', APPLE_PASSWORD: '', APPLE_TEAM_ID: '',
    CARGO_BUILD_TARGET: targets['macos-aarch64'],
  });
  const environment = desktopBuildEnvironment(source);
  assert.deepEqual(environment, { APPLE_SIGNING_IDENTITY: '-', CARGO_BUILD_TARGET: targets['macos-aarch64'] });
  assert.equal(source.APPLE_CERTIFICATE, '', 'The parent environment must remain untouched');
});

test('release signing passes supplied credential bytes and identity through unchanged', () => {
  const source = {
    APPLE_CERTIFICATE: 'fixture-pkcs12-bytes', APPLE_CERTIFICATE_PASSWORD: ' fixture password ',
    APPLE_SIGNING_IDENTITY: 'Developer ID Application: Fixture',
    APPLE_ID: 'fixture@example.invalid', APPLE_PASSWORD: 'fixture-app-password', APPLE_TEAM_ID: 'FIXTURE',
  };
  assert.deepEqual(desktopBuildEnvironment(source), source);
});

test('a missing, empty, or wrong-target sidecar cannot pass the build shim', (t) => {
  const dir = fixture(t);
  mkdirSync(join(dir, 'web'));
  mkdirSync(join(dir, 'binaries'));
  writeFileSync(join(dir, 'web', 'index.html'), '<html>App</html>');
  assert.throws(() => verifyInputs(dir, targets['linux-x86_64']), /Missing desktop build input/);
  const path = join(dir, 'binaries', `ledgermind-local-${targets['linux-x86_64']}`);
  writeFileSync(path, '');
  assert.throws(() => verifyInputs(dir, targets['linux-x86_64']), /Missing desktop build input/);
  writeFileSync(path, 'runtime');
  assert.throws(() => verifyInputs(dir, targets['linux-x86_64']), /ledgermind-agent-node/);
  mkdirSync(join(dir, 'agent-host'));
  for (const input of [
    join(dir, 'binaries', `ledgermind-agent-node-${targets['linux-x86_64']}`),
    join(dir, 'binaries', `agent-browser-${targets['linux-x86_64']}`),
    join(dir, 'agent-host', 'agent-host.mjs'),
  ]) writeFileSync(input, 'agent');
  assert.equal(verifyInputs(dir, targets['linux-x86_64']).sidecar, path);
  assert.throws(() => verifyInputs(dir, targets['windows-x86_64']), /Missing desktop build input/);
});

test('a restored cache cannot mix old installers into a fresh build', (t) => {
  const dir = fixture(t);
  const release = join(dir, 'target', targets['linux-x86_64'], 'release');
  mkdirSync(join(release, 'bundle', 'deb'), { recursive: true });
  mkdirSync(join(release, 'deps'));
  writeFileSync(join(release, 'bundle', 'deb', 'old.deb'), 'old installer');
  writeFileSync(join(release, 'deps', 'compiled.rlib'), 'cached dependency');
  resetBundleOutput(dir, targets['linux-x86_64']);
  assert.equal(existsSync(join(release, 'bundle')), false);
  assert.equal(readFileSync(join(release, 'deps', 'compiled.rlib'), 'utf8'), 'cached dependency');
  assert.throws(() => resetBundleOutput(dir, '../../elsewhere'), /Unsupported bundle target/);
});

function installers(t, made = ['official'], signed = false) {
  const dir = fixture(t);
  const out = join(dir, 'release');
  for (const edition of made) for (const [platform, entries] of Object.entries({
    'linux-x86_64': [['deb', '.deb'], ['rpm', '.rpm'], ['appimage', '.AppImage']],
    'windows-x86_64': [['msi', '.msi'], ['nsis', '.exe']],
    'macos-aarch64': [['dmg', '.dmg']],
    'macos-x86_64': [['dmg', '.dmg']],
  })) {
    const bundleDir = join(dir, `${platform}-${edition}`);
    const name = edition === 'official' ? 'LedgerMind' : 'LedgerMind Community';
    for (const [format, suffix] of entries) {
      mkdirSync(join(bundleDir, format), { recursive: true });
      writeFileSync(join(bundleDir, format, `${name}${suffix}`), `${platform} ${format} ${edition} installer fixture`);
      if (signed && edition === 'official' && format !== 'dmg') {
        writeFileSync(join(bundleDir, format, `${name}${suffix}.sig`), `signature of ${platform} ${format}\n`);
      }
    }
    if (signed && edition === 'official' && platform.startsWith('macos-')) {
      mkdirSync(join(bundleDir, 'macos'));
      writeFileSync(join(bundleDir, 'macos', `${name}.app.tar.gz`), `${platform} app`);
      writeFileSync(join(bundleDir, 'macos', `${name}.app.tar.gz.sig`), `signature of ${platform} app\n`);
    }
    collectArtifacts({ bundleDir, outputDir: out, platform, source, version, edition });
  }
  return out;
}

test('a complete four-platform installer set is tied to source and SHA256SUMS', (t) => {
  const dir = installers(t);
  assert.equal(verifyArtifacts({ dir, source, version }).length, 4);
  assert.equal(readFileSync(join(dir, 'SHA256SUMS'), 'utf8').trim().split('\n').length, 7);
});

test('a failed matrix leg or missing installer blocks publication', (t) => {
  const dir = installers(t);
  rmSync(join(dir, 'macos-x86_64.json'));
  assert.throws(() => verifyArtifacts({ dir, source, version }), /ENOENT/);
});

test('changed bytes cannot pass release verification', (t) => {
  const dir = installers(t);
  writeFileSync(join(dir, 'linux-x86_64-LedgerMind.deb'), 'tampered');
  assert.throws(() => verifyArtifacts({ dir, source, version }), /checksum or size mismatch/);
});

test('installers built from another commit or version cannot be published', (t) => {
  const dir = installers(t);
  assert.throws(() => verifyArtifacts({ dir, source: 'b'.repeat(40), version }), /source\/version mismatch/);
  assert.throws(() => verifyArtifacts({ dir, source, version: '0.3.0' }), /source\/version mismatch/);
});

test('manifest paths cannot escape the downloaded artifact directory', (t) => {
  const dir = installers(t);
  const path = join(dir, 'linux-x86_64.json');
  const manifest = JSON.parse(readFileSync(path, 'utf8'));
  manifest.artifacts[0].file = '../linux-x86_64-secret.deb';
  writeFileSync(path, JSON.stringify(manifest));
  assert.throws(() => verifyArtifacts({ dir, source, version }), /Invalid installer filename/);
});

test('stale duplicate installers are rejected during collection', (t) => {
  const dir = fixture(t);
  mkdirSync(join(dir, 'dmg'));
  writeFileSync(join(dir, 'dmg', 'LedgerMind-old.dmg'), 'old');
  writeFileSync(join(dir, 'dmg', 'LedgerMind-new.dmg'), 'new');
  assert.throws(() => collectArtifacts({ bundleDir: dir, outputDir: join(dir, 'out'), platform: 'macos-aarch64', source, version }), /Expected one/);
});

test('unmanifested assets cannot be attached to a release', (t) => {
  const dir = installers(t);
  writeFileSync(join(dir, 'old-installer.exe'), 'unverified');
  assert.throws(() => verifyArtifacts({ dir, source, version }), /Unverified release file/);
});

function remoteDraft(t) {
  const dir = installers(t, editions);
  verifyArtifacts({ dir, source, version, expected: editions });
  const assets = readdirSync(dir).map((name) => {
    const bytes = readFileSync(join(dir, name));
    return { name, state: 'uploaded', size: bytes.length, digest: `sha256:${createHash('sha256').update(bytes).digest('hex')}` };
  });
  return { dir, source, tag: `desktop-v${version}`, release: { draft: true, prerelease: true, tag_name: `desktop-v${version}` }, assets };
}

test('publication verifies all remote draft bytes, including manifests and checksums', (t) => {
  // Fourteen installers, a manifest for each platform and edition, and the two lists.
  assert.equal(verifyRemoteRelease(remoteDraft(t)), 24);
});

test('retrying a draft cannot publish extra or duplicate remote assets', (t) => {
  const draft = remoteDraft(t);
  draft.assets.push({ ...draft.assets[0], name: 'stale-installer.exe' });
  assert.throws(() => verifyRemoteRelease(draft), /missing or unexpected asset/);
  draft.assets.pop();
  draft.assets[1] = { ...draft.assets[0] };
  assert.throws(() => verifyRemoteRelease(draft), /Missing or duplicate remote asset/);
});

test('incomplete uploads, missing digests and changed remote bytes block publication', (t) => {
  const draft = remoteDraft(t);
  const original = { ...draft.assets[0] };
  for (const change of [{ state: 'starter' }, { size: original.size + 1 }, { digest: null }, { digest: `sha256:${'0'.repeat(64)}` }]) {
    draft.assets[0] = { ...original, ...change };
    assert.throws(() => verifyRemoteRelease(draft), /incomplete or has different bytes/);
  }
});

test('a released or retagged draft cannot pass the final publisher gate', (t) => {
  const draft = remoteDraft(t);
  draft.release.draft = false;
  assert.throws(() => verifyRemoteRelease(draft), /must remain a draft/);
  draft.release = { draft: true, prerelease: true, tag_name: 'desktop-v9.0.0' };
  assert.throws(() => verifyRemoteRelease(draft), /must remain a draft/);
});

test('PostgreSQL fetch rejects unpinned versions and unsupported targets before downloading', () => {
  for (const [version, target, expected] of [
    ['18.6.0', targets['linux-x86_64'], /unsupported POSTGRESQL_VERSION/],
    ['=19.0.0', targets['linux-x86_64'], /unsupported POSTGRESQL_VERSION/],
    ['=18.6.0', 'aarch64-unknown-linux-gnu', /no pinned sha256/],
  ]) {
    const script = fileURLToPath(new URL('./fetch-pg-archive.sh', import.meta.url)).replaceAll('\\', '/');
    const result = spawnSync('bash', [script], {
      env: { ...process.env, POSTGRESQL_VERSION: version, CARGO_BUILD_TARGET: target },
      encoding: 'utf8', timeout: 5000,
    });
    assert.equal(result.status, 1, result.stderr);
    assert.match(result.stderr, expected);
  }
});

test('the shell forwards every request the Copilot window sends, and nothing the host does not know', () => {
  const root = fileURLToPath(new URL('..', import.meta.url));
  const shell = readFileSync(join(root, 'apps/desktop/src-tauri/src/agent.rs'), 'utf8');
  const allowed = [...shell.match(/const FROM_WINDOW: &\[&str\] = &\[([^\]]*)\]/)[1].matchAll(/"(\w+)"/g)].map((m) => m[1]);
  const ui = join(root, 'apps/desktop/agent-ui');
  const sent = new Set();
  for (const file of readdirSync(ui).filter((f) => /\.tsx$/.test(f) && !/\.test\./.test(f))) {
    for (const m of readFileSync(join(ui, file), 'utf8').matchAll(/\brequest\("(\w+)"/g)) sent.add(m[1]);
  }
  assert.ok(sent.size > 10, 'the window sends its requests through request("name")');
  assert.deepEqual([...sent].filter((name) => !allowed.includes(name)).sort(), [], 'sent by the window but refused by the shell');
  const host = readFileSync(join(root, 'packages/agent-host/src/protocol.ts'), 'utf8');
  assert.deepEqual(allowed.filter((name) => !new RegExp(`\\b${name}:`).test(host)).sort(), [], 'allowed by the shell but unknown to the host');
});

test('a release carries both editions, under names that cannot be mixed up', (t) => {
  const dir = installers(t, editions);
  assert.equal(verifyArtifacts({ dir, source, version, expected: editions }).length, 8);
  const files = readdirSync(dir);
  assert.ok(files.includes('linux-x86_64-LedgerMind.deb'));
  assert.ok(files.includes('linux-x86_64-LedgerMind-Community.deb'), 'GitHub would turn a space into a dot');
  rmSync(join(dir, 'windows-x86_64-community.json'));
  assert.throws(() => verifyArtifacts({ dir, source, version, expected: editions }), /ENOENT/);
});

test('a build that made one edition cannot pass as the other', (t) => {
  const dir = installers(t, editions);
  const manifest = readFileSync(join(dir, 'macos-aarch64.json'), 'utf8');
  writeFileSync(join(dir, 'macos-aarch64-community.json'), manifest);
  assert.throws(() => verifyArtifacts({ dir, source, version, expected: editions }), /mismatch for macos-aarch64/);
});

test('the open source app is built with none of our services', () => {
  const ours = {
    LEDGERMIND_AUTH_ISSUER_URL: 'https://a.example', LEDGERMIND_AUTH_CLIENT_ID: 'c', LEDGERMIND_AUTH_AUDIENCE: 'x',
    TAURI_SIGNING_PRIVATE_KEY: 'fixture', TAURI_SIGNING_PRIVATE_KEY_PASSWORD: 'fixture', DESKTOP_UPDATE_PUBLIC_KEY: 'fixture',
  };
  const environment = Object.freeze({ ...ours, PATH: '/bin', GITHUB_REPOSITORY: 'owner/name' });
  const community = editionBuild('community', environment);
  assert.deepEqual(community.env, { PATH: '/bin', GITHUB_REPOSITORY: 'owner/name' });
  assert.deepEqual(community.configs, ['src-tauri/community.conf.json']);
  const official = editionBuild('official', environment);
  assert.deepEqual(official.env, environment);
  const config = JSON.parse(official.configs[0]);
  assert.equal(config.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(config.plugins.updater.endpoints, [updateAddress('owner/name')]);
});

test('updates need both halves of the key, and are off without either', () => {
  assert.deepEqual(editionBuild('official', {}).configs, []);
  assert.throws(() => editionBuild('official', { DESKTOP_UPDATE_PUBLIC_KEY: 'fixture' }), /incomplete/);
  assert.throws(() => editionBuild('official', { TAURI_SIGNING_PRIVATE_KEY: 'fixture' }), /incomplete/);
});

test('the edition is chosen by name and never reaches Tauri', () => {
  assert.deepEqual(takeEdition(['--debug']), { edition: 'official', rest: ['--debug'] });
  assert.deepEqual(takeEdition(['--edition', 'community', '--debug']), { edition: 'community', rest: ['--debug'] });
  assert.throws(() => takeEdition(['--edition', 'other']), /Unknown edition/);
  assert.throws(() => takeEdition(['--edition']), /Unknown edition/);
});

test('the open source edition is another app, with no link of ours', () => {
  const read = (name) => JSON.parse(readFileSync(new URL(`../apps/desktop/src-tauri/${name}`, import.meta.url), 'utf8'));
  const [official, community] = [read('tauri.conf.json'), read('community.conf.json')];
  assert.notEqual(community.identifier, official.identifier);
  assert.notEqual(community.productName, official.productName);
  assert.equal(community.plugins['deep-link'], null);
  assert.deepEqual(official.plugins['deep-link'].desktop.schemes, ['ledgermind']);
  assert.match(official.plugins.updater.pubkey, /^REPLACE_/, 'the key comes from the release build, not the repository');
  assert.equal(official.bundle.macOS.entitlements, './Entitlements.plist');
});

test('installed apps learn of a signed release, by kind of installer', (t) => {
  const dir = installers(t, editions, true);
  const manifests = verifyArtifacts({ dir, source, version, expected: editions });
  const updates = updateManifest({ manifests, tag: 'desktop-v0.2.0', repository: 'owner/name', date: '2026-12-25T00:00:00Z' });
  assert.equal(updates.version, '0.2.0');
  assert.deepEqual(Object.keys(updates.platforms).sort(), [
    'darwin-aarch64', 'darwin-x86_64', 'linux-x86_64-appimage', 'linux-x86_64-deb', 'linux-x86_64-rpm',
    'windows-x86_64-msi', 'windows-x86_64-nsis',
  ]);
  assert.deepEqual(updates.platforms['darwin-aarch64'], {
    signature: 'signature of macos-aarch64 app',
    url: 'https://github.com/owner/name/releases/download/desktop-v0.2.0/macos-aarch64-LedgerMind.app.tar.gz',
  });
  assert.equal(readFileSync(join(dir, 'SHA256SUMS'), 'utf8').trim().split('\n').length, 16);
  writeFileSync(join(dir, 'macos-aarch64-LedgerMind.app.tar.gz'), 'tampered');
  assert.throws(() => verifyArtifacts({ dir, source, version, expected: editions }), /Update checksum/);
});

test('an unsigned release tells nobody to update, and a partly signed one is refused', (t) => {
  const unsigned = verifyArtifacts({ dir: installers(t), source, version });
  const ask = (manifests) => updateManifest({ manifests, tag: 'desktop-v0.2.0', repository: 'owner/name', date: '' });
  assert.equal(ask(unsigned), null);
  const signed = verifyArtifacts({ dir: installers(t, ['official'], true), source, version });
  assert.throws(() => ask([...signed.slice(0, 3), unsigned[3]]), /No signed update for macos-x86_64/);
});

test('versions before 1.0 are published as previews, and only those', (t) => {
  assert.equal(isPreview('desktop-v0.9.9'), true);
  assert.equal(isPreview('desktop-v1.0.0'), false);
  const draft = remoteDraft(t);
  draft.release.prerelease = false;
  assert.throws(() => verifyRemoteRelease(draft), /marked as a preview/);
});
